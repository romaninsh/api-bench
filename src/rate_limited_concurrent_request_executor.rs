use crate::{PayloadResponse, payload_infinite_tester::PayloadRequest};
use reqwest::Client;
use rust_decimal::Decimal;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{RwLock, mpsc};
use tokio::time::{Duration, interval, sleep};

pub struct RateLimitedConcurrentRequestExecutor<T> {
    pub receiver: mpsc::Receiver<PayloadResponse<T>>,
    pub handles: Vec<tokio::task::JoinHandle<()>>,
    shared_state: Arc<RwLock<SharedRateLimitState>>,
}

#[derive(Debug)]
pub struct SharedRateLimitState {
    pub base_rate: Decimal,
    pub dampener_adjustment: Decimal,
    pub use_dampener: bool,
    pub completed_count: usize,
    pub start_time: Instant,
}

impl<T> RateLimitedConcurrentRequestExecutor<T>
where
    T: Clone + Send + Sync + 'static,
{
    pub fn new(
        concurrency: usize,
        request_receiver: mpsc::Receiver<PayloadRequest<T>>,
        rate_limit: Decimal,
        use_dampener: bool,
    ) -> (Self, Arc<RwLock<SharedRateLimitState>>) {
        let (response_sender, response_receiver) = mpsc::channel(100);
        let mut handles = Vec::new();

        let shared_receiver = Arc::new(tokio::sync::Mutex::new(request_receiver));
        let shared_state = Arc::new(RwLock::new(SharedRateLimitState {
            base_rate: rate_limit,
            dampener_adjustment: Decimal::ZERO,
            use_dampener,
            completed_count: 0,
            start_time: Instant::now(),
        }));

        // Start dampener update task if enabled
        if use_dampener {
            let dampener_state = shared_state.clone();
            tokio::spawn(async move {
                let mut interval = interval(Duration::from_secs(1));

                loop {
                    interval.tick().await;
                    let mut state = dampener_state.write().await;
                    let elapsed =
                        Decimal::from_f64_retain(state.start_time.elapsed().as_secs_f64()).unwrap();

                    if elapsed >= Decimal::ONE {
                        let total_expected = state.base_rate * elapsed;
                        let actual_total = Decimal::from(state.completed_count);
                        state.dampener_adjustment = actual_total - total_expected;
                    }
                }
            });
        }

        for _thread_id in 0..concurrency {
            let response_sender = response_sender.clone();
            let request_receiver = shared_receiver.clone();
            let rate_state = shared_state.clone();

            let handle = tokio::spawn(async move {
                let client = Client::new();

                loop {
                    let request = {
                        let mut receiver = request_receiver.lock().await;
                        match receiver.recv().await {
                            Some(req) => req,
                            None => break,
                        }
                    };

                    let request_start = std::time::Instant::now();
                    let mut retries = 0;
                    let (result, response_started_at, response_completed_at) = loop {
                        let mut req_builder = client.get(&request.url);

                        for (key, value) in &request.headers {
                            req_builder = req_builder.header(key, value);
                        }

                        // Track when HTTP request actually starts
                        let http_start = std::time::Instant::now();
                        let result = req_builder.send().await;
                        let http_end = std::time::Instant::now();

                        match &result {
                            Ok(response) if response.status() == 429 => {
                                if retries < 5 {
                                    let backoff_ms = 2_u64.pow(retries as u32) * 100;
                                    sleep(Duration::from_millis(backoff_ms)).await;
                                    retries += 1;
                                    continue;
                                }
                            }
                            Ok(response) if response.status().is_success() => {
                                // Update completed count for dampener
                                let mut state = rate_state.write().await;
                                state.completed_count += 1;
                            }
                            _ => {}
                        }
                        break (result, Some(http_start), Some(http_end));
                    };

                    let response = PayloadResponse {
                        request,
                        result,
                        retries,
                        response_started_at,
                        response_completed_at,
                    };

                    if response_sender.send(response).await.is_err() {
                        break;
                    }

                    // Calculate delay for next request and subtract request duration
                    let delay_ms = {
                        let state = rate_state.read().await;
                        let current_rate = if state.use_dampener {
                            state.base_rate + state.dampener_adjustment
                        } else {
                            state.base_rate
                        };

                        if current_rate > Decimal::ZERO {
                            let delay_per_thread =
                                Decimal::from(1000) / (current_rate / Decimal::from(concurrency));
                            delay_per_thread.to_string().parse::<u64>().unwrap_or(100)
                        } else {
                            100
                        }
                    };

                    let request_duration = request_start.elapsed().as_millis() as u64;
                    let adjusted_delay = delay_ms.saturating_sub(request_duration);
                    if adjusted_delay > 0 {
                        sleep(Duration::from_millis(adjusted_delay)).await;
                    }
                }
            });

            handles.push(handle);
        }

        drop(response_sender);

        (
            Self {
                receiver: response_receiver,
                handles,
                shared_state: shared_state.clone(),
            },
            shared_state,
        )
    }

    pub async fn get_dampener_adjustment(&self) -> Decimal {
        let state = self.shared_state.read().await;
        state.dampener_adjustment
    }
}
