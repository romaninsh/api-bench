use crate::payload_infinite_tester::PayloadRequest;

pub mod basic_concurrent_request_executor;
pub mod dampener;
pub mod payload_infinite_tester;
pub mod rate_limited_concurrent_request_executor;
pub mod ui;

#[derive(Debug)]
pub struct PayloadResponse<T> {
    pub request: PayloadRequest<T>,
    pub result: Result<reqwest::Response, reqwest::Error>,
    pub retries: usize,
    pub response_started_at: Option<std::time::Instant>,
    pub response_completed_at: Option<std::time::Instant>,
}
