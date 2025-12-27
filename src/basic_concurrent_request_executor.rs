use crate::PayloadResponse;
use crate::payload_infinite_tester::PayloadRequest;
use reqwest::Client;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio::time::{Duration, sleep};

pub struct BasicConcurrentRequestExecutor<T> {
    pub receiver: mpsc::Receiver<PayloadResponse<T>>,
    pub handles: Vec<tokio::task::JoinHandle<()>>,
}

impl<T> BasicConcurrentRequestExecutor<T>
where
    T: Clone + Send + Sync + 'static,
{
    pub fn new(concurrency: usize, request_receiver: mpsc::Receiver<PayloadRequest<T>>) -> Self {
        let (response_sender, response_receiver) = mpsc::channel(100);
        let mut handles = Vec::new();

        let shared_receiver = Arc::new(tokio::sync::Mutex::new(request_receiver));

        for _thread_id in 0..concurrency {
            let response_sender = response_sender.clone();
            let request_receiver = shared_receiver.clone();

            let handle = tokio::spawn(async move {
                let client = Client::new();

                loop {
                    let request = {
                        let mut receiver = request_receiver.lock().await;
                        match receiver.recv().await {
                            Some(req) => req,
                            None => break, // Channel closed
                        }
                    };

                    let mut retries = 0;
                    let result = loop {
                        let mut req_builder = client.get(&request.url);

                        for (key, value) in &request.headers {
                            req_builder = req_builder.header(key, value);
                        }

                        let result = req_builder.send().await;

                        match &result {
                            Ok(response) if response.status() == 429 => {
                                // Rate limit - retry with backoff
                                if retries < 5 {
                                    let backoff_ms = 2_u64.pow(retries as u32) * 100;
                                    sleep(Duration::from_millis(backoff_ms)).await;
                                    retries += 1;
                                    continue;
                                }
                            }
                            _ => break result,
                        }
                    };

                    let response = PayloadResponse {
                        request,
                        result,
                        retries,
                        response_started_at: None,
                        response_completed_at: None,
                    };

                    if response_sender.send(response).await.is_err() {
                        break; // Response receiver dropped
                    }
                }
            });

            handles.push(handle);
        }

        // Drop the original sender so channel closes when all workers finish
        drop(response_sender);

        Self {
            receiver: response_receiver,
            handles,
        }
    }
}
