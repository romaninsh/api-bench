use super::executor::Executor;
use super::request_builder::RequestBuilder;
use super::response_matcher::{RequestId, ResponseMatcher, ResponseMetadata};
use super::stats::Stats;
use reqwest::Client;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::RwLock;

#[derive(Debug, Default, Clone)]
pub struct RequestMetadata {
    pub request_id: RequestId,
    pub created_at: Option<std::time::Instant>,
    pub received_at: Option<std::time::Instant>,
}

pub struct VantageApiClient {
    pub(crate) stats: Arc<RwLock<Stats>>,
    pub(crate) executor: Executor,
    pub(crate) base_url: String,
    pub(crate) http_client: Client,
    pub(crate) shutdown: Arc<RwLock<bool>>,
    pub(crate) total_stats: Arc<Mutex<Stats>>,
    pub(crate) last_snapshot: Arc<Mutex<Option<Stats>>>,
    pub(crate) request_seq: AtomicU64,
    pub(crate) response_matcher: ResponseMatcher,
}

impl VantageApiClient {
    pub fn new(http_client: Client) -> super::builder::VantageApiClientBuilder {
        super::builder::VantageApiClientBuilder::new(http_client)
    }

    pub fn get(self: &Arc<Self>, path: &str) -> RequestBuilder {
        RequestBuilder::new(self.clone(), "GET", path)
    }

    pub async fn execute_request(
        &self,
        request: http::Request<bytes::Bytes>,
    ) -> anyhow::Result<http::Response<bytes::Bytes>> {
        // 1. Atomically get request_seq to get unique value - request_id
        let request_id = self.request_seq.fetch_add(1, Ordering::SeqCst);

        // 2. Create sync channel/trigger which we can wait on
        let response_receiver = self.response_matcher.register_request(request_id).await;

        // 3. Create RequestMetadata with request_id
        let metadata = RequestMetadata {
            request_id,
            created_at: Some(std::time::Instant::now()),
            received_at: None,
        };

        // 4. Execute Executor::execute_request with request and metadata
        self.executor.execute_request(request, metadata).await?;

        // 5. Await on our sync channel or trigger
        let response_metadata = response_receiver
            .await
            .map_err(|_| anyhow::anyhow!("Request {} was cancelled", request_id))?;

        // 6. Collect response from metadata
        if let Some(response) = response_metadata.response {
            Ok(response)
        } else if let Some(error) = response_metadata.error {
            Err(anyhow::anyhow!("Request {} failed: {}", request_id, error))
        } else {
            Err(anyhow::anyhow!(
                "Request {} completed but no response or error",
                request_id
            ))
        }
    }

    pub fn get_stat_delta(&self) -> Stats {
        let current_snapshot = Stats::snapshot(&self.total_stats);
        let mut last_snapshot_guard = self.last_snapshot.lock().unwrap();

        let delta = if let Some(ref prev_snapshot) = *last_snapshot_guard {
            current_snapshot.clone() - prev_snapshot.clone()
        } else {
            current_snapshot.clone()
        };

        *last_snapshot_guard = Some(current_snapshot);
        delta
    }

    pub async fn graceful_shutdown(&self) -> anyhow::Result<()> {
        // Set shutdown flag
        {
            let mut shutdown = self.shutdown.write().await;
            *shutdown = true;
        }

        // Shutdown the executor
        // Note: We can't call shutdown on Arc<Executor> directly since it requires &mut self
        // For now, just return Ok - proper shutdown implementation would need redesign
        Ok(())
    }
}
