use crate::payload_infinite_tester::RequestMessage;

pub mod basic_concurrent_request_executor;
pub mod dampener;
pub mod payload_infinite_tester;
pub mod rate_limited_concurrent_request_executor;
pub mod ui;
// pub mod vantage_api_client;

#[derive(Debug)]
pub struct ResponseMessage<T> {
    pub request: RequestMessage<T>,
    pub result: Result<reqwest::Response, reqwest::Error>,
    pub retries: usize,
    pub response_started_at: Option<std::time::Instant>,
    pub response_completed_at: Option<std::time::Instant>,
}
