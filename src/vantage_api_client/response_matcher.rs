use bytes::Bytes;
use http::Response;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{Mutex, oneshot};

pub type RequestId = u64;

#[derive(Debug)]
pub struct ResponseMatcher {
    pending_requests: Arc<Mutex<HashMap<RequestId, oneshot::Sender<ResponseMetadata>>>>,
}

#[derive(Debug, Clone)]
pub struct ResponseMetadata {
    pub request_id: RequestId,
    pub response: Option<Response<Bytes>>,
    pub error: Option<String>,
    pub retries: usize,
    pub response_started_at: Option<std::time::Instant>,
    pub response_completed_at: Option<std::time::Instant>,
}

impl ResponseMatcher {
    pub fn new() -> Self {
        Self {
            pending_requests: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn register_request(
        &self,
        request_id: RequestId,
    ) -> oneshot::Receiver<ResponseMetadata> {
        let (sender, receiver) = oneshot::channel();
        let mut pending = self.pending_requests.lock().await;
        pending.insert(request_id, sender);
        receiver
    }

    pub async fn complete_request(&self, response_metadata: ResponseMetadata) {
        let mut pending = self.pending_requests.lock().await;
        if let Some(sender) = pending.remove(&response_metadata.request_id) {
            let _ = sender.send(response_metadata);
        }
    }

    pub async fn cancel_request(&self, request_id: RequestId) {
        let mut pending = self.pending_requests.lock().await;
        pending.remove(&request_id);
    }
}

impl Default for ResponseMatcher {
    fn default() -> Self {
        Self::new()
    }
}
