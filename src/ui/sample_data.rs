use crate::basic_concurrent_request_executor::BasicConcurrentRequestExecutor;
use crate::payload_infinite_tester::PayloadInfiniteTester;
use crate::rate_limited_concurrent_request_executor::RateLimitedConcurrentRequestExecutor;
use crate::ui::{
    history,
    log::{log_error, log_info},
};
use reqwest::Client;
use rust_decimal::Decimal;
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Default)]
struct RequestMetadata {
    created_at: Option<Instant>,
    received_at: Option<Instant>,
}

impl Clone for RequestMetadata {
    fn clone(&self) -> Self {
        Self {
            created_at: Some(Instant::now()),
            received_at: None,
        }
    }
}

enum ExecutorType {
    Basic(BasicConcurrentRequestExecutor<RequestMetadata>),
    RateLimited(RateLimitedConcurrentRequestExecutor<RequestMetadata>),
}

struct PayloadTesterState {
    executor: Option<ExecutorType>,
    _client: Client,
    server_url: String,
}

impl PayloadTesterState {
    fn new() -> Self {
        Self {
            executor: None,
            _client: Client::new(),
            server_url: "http://127.0.0.1:8080".to_string(),
        }
    }

    async fn initialize(
        &mut self,
        auth_tokens: usize,
        concurrency: usize,
        rate_limit: Decimal,
        spawner_rate: Option<Decimal>,
        use_dampener: bool,
        use_rate_limiter: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let client = Client::new();

        // Health check
        let health_url = format!("{}/health", self.server_url);
        match client.get(&health_url).send().await {
            Ok(response) => {
                if !response.status().is_success() {
                    return Err(format!("Health check failed: {}", response.status()).into());
                }
            }
            Err(e) => {
                log_error(format!("Health check error: {}", e));
                return Err(e.into());
            }
        }

        // Get auth tokens
        let auth_url = format!("{}/auth", self.server_url);
        let mut tokens = Vec::new();

        for i in 1..=auth_tokens {
            match client.post(&auth_url).send().await {
                Ok(response) => {
                    if !response.status().is_success() {
                        let error = format!("Auth {} failed: {}", i, response.status());
                        log_error(&error);
                        return Err(error.into());
                    }

                    match response.json::<Value>().await {
                        Ok(auth_json) => {
                            if let Some(token) = auth_json["token"].as_str() {
                                tokens.push(token.to_string());
                            } else {
                                let error = format!("No token in auth response {}", i);
                                log_error(&error);
                                return Err(error.into());
                            }
                        }
                        Err(e) => {
                            log_error(format!("Auth {} JSON parse error: {}", i, e));
                            return Err(e.into());
                        }
                    }
                }
                Err(e) => {
                    log_error(format!("Auth {} request error: {}", i, e));
                    return Err(e.into());
                }
            }
        }

        // Log initialization parameters
        log_info(format!(
            "Initializing - Auth tokens: {}, Concurrency: {}, Rate limit: {} req/s, Spawner rate: {}, Dampener: {}",
            auth_tokens,
            concurrency,
            rate_limit,
            spawner_rate.map_or("unlimited".to_string(), |r| format!("{} req/s", r)),
            use_dampener
        ));

        // Initialize tester and executor
        let metadata_template = RequestMetadata::default();
        let tester = PayloadInfiniteTester::<RequestMetadata>::new(
            tokens,
            100,
            self.server_url.clone(),
            metadata_template,
            spawner_rate,
        );

        let executor = if use_rate_limiter {
            let (rate_limited_executor, _shared_state) =
                RateLimitedConcurrentRequestExecutor::<RequestMetadata>::new(
                    concurrency,
                    tester.receiver,
                    rate_limit,
                    use_dampener,
                );
            ExecutorType::RateLimited(rate_limited_executor)
        } else {
            let basic_executor = BasicConcurrentRequestExecutor::<RequestMetadata>::new(
                concurrency,
                tester.receiver,
            );
            ExecutorType::Basic(basic_executor)
        };

        self.executor = Some(executor);

        Ok(())
    }

    fn shutdown(&mut self) {
        self.executor = None;
    }
}

static PAYLOAD_TESTER_STATE: tokio::sync::OnceCell<Arc<tokio::sync::Mutex<PayloadTesterState>>> =
    tokio::sync::OnceCell::const_new();

async fn get_payload_tester_state() -> Arc<tokio::sync::Mutex<PayloadTesterState>> {
    PAYLOAD_TESTER_STATE
        .get_or_init(|| async { Arc::new(tokio::sync::Mutex::new(PayloadTesterState::new())) })
        .await
        .clone()
}

pub fn spawn_payload_tester_threads(changed: Arc<std::sync::Mutex<bool>>) {
    tokio::spawn(async move {
        let state = get_payload_tester_state().await;

        loop {
            tokio::time::sleep(tokio::time::Duration::from_millis(100)).await;

            let mut state_guard = state.lock().await;
            if let Some(ref mut executor) = state_guard.executor {
                // Process responses
                let receiver = match executor {
                    ExecutorType::Basic(basic_executor) => &mut basic_executor.receiver,
                    ExecutorType::RateLimited(rate_limited_executor) => {
                        &mut rate_limited_executor.receiver
                    }
                };
                while let Ok(mut response) = receiver.try_recv() {
                    response.request.metadata.received_at = Some(Instant::now());

                    // Calculate latencies
                    let request_latency_ms = if let (Some(created), Some(received)) = (
                        response.request.metadata.created_at,
                        response.request.metadata.received_at,
                    ) {
                        received.duration_since(created).as_millis()
                    } else {
                        0
                    };

                    let response_latency_ms = if let (Some(started), Some(completed)) =
                        (response.response_started_at, response.response_completed_at)
                    {
                        completed.duration_since(started).as_millis()
                    } else {
                        0
                    };

                    match &response.result {
                        Ok(resp) => {
                            if resp.status().is_success() {
                                history().lock().unwrap().spawner_hit();

                                if request_latency_ms > 0 {
                                    history()
                                        .lock()
                                        .unwrap()
                                        .request_latency(Decimal::from(request_latency_ms));
                                }

                                if response_latency_ms > 0 {
                                    history()
                                        .lock()
                                        .unwrap()
                                        .response_latency(Decimal::from(response_latency_ms));
                                }
                            } else {
                                history().lock().unwrap().error_hit();
                                if resp.status() == 429 {
                                    log_error(format!(
                                        "Rate limited (429) - server capacity exceeded, retries: {}",
                                        response.retries
                                    ));
                                } else {
                                    log_error(format!("HTTP error: {}", resp.status()));
                                }
                            }
                        }
                        Err(e) => {
                            history().lock().unwrap().error_hit();
                            log_error(format!("Request error: {}", e));
                        }
                    }

                    // Track retries
                    for _ in 0..response.retries {
                        history().lock().unwrap().retry_hit();
                    }

                    *changed.lock().unwrap() = true;
                }
            }
        }
    });
}

pub async fn reinitialize_payload_tester(
    auth_tokens: usize,
    concurrency: usize,
    rate_limit: Decimal,
    spawner_rate: Decimal,
    use_dampener: bool,
    use_rate_limiter: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let state = get_payload_tester_state().await;
    let mut state_guard = state.lock().await;

    // Shutdown existing
    state_guard.shutdown();

    // Initialize new
    state_guard
        .initialize(
            auth_tokens,
            concurrency,
            rate_limit,
            Some(spawner_rate),
            use_dampener,
            use_rate_limiter,
        )
        .await
}

pub async fn get_dampener_value() -> Decimal {
    let state = get_payload_tester_state().await;
    let state_guard = state.lock().await;

    if let Some(ref executor) = state_guard.executor {
        match executor {
            ExecutorType::RateLimited(rate_limited_executor) => {
                rate_limited_executor.get_dampener_value().await
            }
            ExecutorType::Basic(_) => Decimal::from(1), // No dampener for basic executor
        }
    } else {
        Decimal::from(1) // Default dampener value when no executor
    }
}
