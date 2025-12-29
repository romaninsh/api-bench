use crate::{ResponseMessage, dampener::apply_rate, payload_infinite_tester::RequestMessage};
use reqwest::Client;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{RwLock, mpsc};
use tokio::time::{Duration, sleep};

pub struct RateLimitedConcurrentRequestExecutor<T> {
    pub receiver: mpsc::Receiver<ResponseMessage<T>>,
    pub handles: Vec<tokio::task::JoinHandle<()>>,
    shared_state: Arc<RwLock<SharedRateLimitState>>,
}

#[derive(Debug)]
pub struct SharedRateLimitState {
    pub base_rate: Decimal,
    pub use_dampener: bool,
    pub completed_count: usize,
    pub start_time: Instant,
    pub last_429_time: Option<Instant>,
    pub actual_rate: Decimal,
    pub retry_429_count: usize,
}

impl<T> RateLimitedConcurrentRequestExecutor<T>
where
    T: Clone + Send + Sync + 'static,
{
    pub fn new(
        concurrency: usize,
        request_receiver: mpsc::Receiver<RequestMessage<T>>,
        rate_limit: Decimal,
        use_dampener: bool,
    ) -> (Self, Arc<RwLock<SharedRateLimitState>>) {
        let (response_sender, response_receiver) = mpsc::channel(100);
        let mut handles = Vec::new();

        let shared_receiver = Arc::new(tokio::sync::Mutex::new(request_receiver));
        let shared_state = Arc::new(RwLock::new(SharedRateLimitState {
            base_rate: rate_limit,
            use_dampener,
            completed_count: 0,
            start_time: Instant::now(),
            last_429_time: None,
            actual_rate: Decimal::ZERO,
            retry_429_count: 0,
        }));

        for _thread_id in 0..concurrency {
            let response_sender = response_sender.clone();
            let request_receiver = shared_receiver.clone();
            let rate_state = shared_state.clone();

            let handle = tokio::spawn(async move {
                let client = Client::new();
                let mut before_request = Instant::now();
                let thread_start = Instant::now();
                let mut last_second = 0u64;

                // Get current desired rate per thread
                let mut local_desired_rate = {
                    let state = rate_state.read().await;
                    state.base_rate / Decimal::from(concurrency)
                };

                loop {
                    // Check if we're crossing a second boundary and recalculate dampener
                    let current_second = thread_start.elapsed().as_secs();
                    if current_second != last_second {
                        last_second = current_second;
                        let (use_dampener, base_rate, elapsed, completed_count, last_429_time) = {
                            let state = rate_state.read().await;
                            (
                                state.use_dampener,
                                state.base_rate,
                                state.start_time.elapsed().as_secs_f64(),
                                state.completed_count,
                                state.last_429_time,
                            )
                        };

                        if use_dampener && elapsed >= 1.0 && completed_count > 0 {
                            let total_actual_rate = Decimal::from(completed_count)
                                / Decimal::from_f64_retain(elapsed).unwrap_or(Decimal::ONE);
                            let actual_rate_per_thread =
                                total_actual_rate / Decimal::from(concurrency);
                            let base_rate_per_thread = base_rate / Decimal::from(concurrency);

                            let seconds_since_error = if let Some(last_time) = last_429_time {
                                Decimal::from_f64_retain(last_time.elapsed().as_secs_f64())
                                    .unwrap_or(Decimal::ZERO)
                            } else {
                                Decimal::from(1000)
                            };

                            local_desired_rate = apply_rate(
                                base_rate_per_thread,
                                actual_rate_per_thread,
                                seconds_since_error,
                            );
                        }
                    }

                    let request = {
                        let mut receiver = request_receiver.lock().await;
                        match receiver.recv().await {
                            Some(req) => req,
                            None => break,
                        }
                    };

                    // Convert http::Request to reqwest::Request
                    let method = request.request.method().as_str();
                    let uri = request.request.uri().to_string();
                    let headers = request.request.headers();
                    let body = request.request.body();

                    let mut req_builder = client
                        .request(reqwest::Method::from_bytes(method.as_bytes()).unwrap(), uri);

                    for (name, value) in headers.iter() {
                        req_builder =
                            req_builder.header(name.as_str(), value.to_str().unwrap_or(""));
                    }

                    if !body.is_empty() {
                        req_builder = req_builder.body(body.to_vec());
                    }

                    // Track when HTTP request actually starts
                    let http_start = std::time::Instant::now();
                    let result = req_builder.send().await;
                    let http_end = std::time::Instant::now();

                    match &result {
                        Ok(response) if response.status() == 429 => {
                            // Update 429 timestamp and count
                            let mut state = rate_state.write().await;
                            state.last_429_time = Some(before_request);
                            state.retry_429_count += 1;
                        }
                        Ok(response) if response.status().is_success() => {
                            // Update completed count for dampener
                            let mut state = rate_state.write().await;
                            state.completed_count += 1;
                        }
                        _ => {}
                    }

                    let (result, response_started_at, response_completed_at) =
                        (result, Some(http_start), Some(http_end));

                    let response = ResponseMessage {
                        request,
                        result,
                        retries: 0,
                        response_started_at,
                        response_completed_at,
                    };

                    if response_sender.send(response).await.is_err() {
                        break;
                    }

                    // Apply rate limiting using local_desired_rate
                    if local_desired_rate > Decimal::ZERO {
                        let us_per_request = Decimal::from(1_000_000) / local_desired_rate;
                        if let Some(us) = us_per_request.to_u64() {
                            let next_request_time = before_request + Duration::from_micros(us);
                            let now = std::time::Instant::now();
                            if next_request_time > now {
                                sleep(next_request_time - now).await;
                            }
                            before_request = next_request_time;
                        } else {
                            before_request = std::time::Instant::now();
                        }
                    } else {
                        before_request = std::time::Instant::now();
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

    pub async fn get_dampener_value(&self) -> Decimal {
        let state = self.shared_state.read().await;
        state.actual_rate
    }
}
