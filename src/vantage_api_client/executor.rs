use super::client::RequestMetadata;

use crate::ResponseMessage;
use crate::basic_concurrent_request_executor::BasicConcurrentRequestExecutor;
use crate::payload_infinite_tester::RequestMessage;
use crate::rate_limited_concurrent_request_executor::{
    RateLimitedConcurrentRequestExecutor, SharedRateLimitState,
};
use bytes::Bytes;
use http::Request;
use rust_decimal::Decimal;
use std::sync::Arc;
use tokio::sync::{RwLock, mpsc};

pub enum ExecutorVariant {
    Basic {
        executor: BasicConcurrentRequestExecutor<RequestMetadata>,
    },
    RateLimited {
        executor: RateLimitedConcurrentRequestExecutor<RequestMetadata>,
        shared_state: Arc<RwLock<SharedRateLimitState>>,
    },
}

pub struct Executor {
    variant: ExecutorVariant,
    request_sender: mpsc::Sender<RequestMessage<RequestMetadata>>,
}

impl Executor {
    /// Create unlimited executor with BasicConcurrentRequestExecutor
    pub fn new_unlimited(threads: usize, capacity: usize) -> Self {
        // Create request channel for sending requests to executor
        let (request_sender, request_receiver) = mpsc::channel(capacity);

        // Create BasicConcurrentRequestExecutor with the receiver
        let executor =
            BasicConcurrentRequestExecutor::<RequestMetadata>::new(threads, request_receiver);

        let variant = ExecutorVariant::Basic { executor };

        Self {
            variant,
            request_sender,
        }
    }

    /// Create rate-limited executor with RateLimitedConcurrentRequestExecutor
    pub fn new_rate_limited(
        threads: usize,
        rate_limit: Decimal,
        use_dampener: bool,
        capacity: usize,
    ) -> Self {
        // Create request channel for sending requests to executor
        let (request_sender, request_receiver) = mpsc::channel(capacity);

        // Create RateLimitedConcurrentRequestExecutor with the receiver
        let (executor, shared_state) = RateLimitedConcurrentRequestExecutor::new(
            threads,
            request_receiver,
            rate_limit,
            use_dampener,
        );

        let variant = ExecutorVariant::RateLimited {
            executor,
            shared_state,
        };

        Self {
            variant,
            request_sender,
        }
    }

    /// Execute a request by sending it to the executor through a channel. Read responses asynchronously from recv_response()
    pub async fn execute_request(
        &self,
        request: Request<Bytes>,
        metadata: RequestMetadata,
    ) -> anyhow::Result<()> {
        let payload_request = RequestMessage { request, metadata };

        self.request_sender
            .send(payload_request)
            .await
            .map_err(|_| anyhow::anyhow!("Failed to send request to executor"))?;

        Ok(())
    }

    /// Receive a response from the executor
    pub async fn recv_response(&mut self) -> Option<ResponseMessage<RequestMetadata>> {
        match &mut self.variant {
            ExecutorVariant::Basic { executor } => executor.receiver.recv().await,
            ExecutorVariant::RateLimited { executor, .. } => executor.receiver.recv().await,
        }
    }

    /// Get retry count (429 responses)
    pub async fn get_retry_count(&self) -> usize {
        match &self.variant {
            ExecutorVariant::Basic { .. } => {
                // BasicConcurrentRequestExecutor doesn't track retry count separately
                // This would need to be tracked in client stats
                0
            }
            ExecutorVariant::RateLimited { shared_state, .. } => {
                let state = shared_state.read().await;
                state.retry_429_count
            }
        }
    }

    /// Get completed request count
    pub async fn get_completed_count(&self) -> usize {
        match &self.variant {
            ExecutorVariant::Basic { .. } => {
                // BasicConcurrentRequestExecutor doesn't track completed count
                // This would need to be tracked in client stats
                0
            }
            ExecutorVariant::RateLimited { shared_state, .. } => {
                let state = shared_state.read().await;
                state.completed_count
            }
        }
    }

    /// Get actual rate (None for unlimited executor)
    pub async fn get_actual_rate(&self) -> Option<Decimal> {
        match &self.variant {
            ExecutorVariant::Basic { .. } => None, // Unlimited has no rate tracking
            ExecutorVariant::RateLimited { shared_state, .. } => {
                let state = shared_state.read().await;
                Some(state.actual_rate)
            }
        }
    }

    /// Get dampener value (None for unlimited executor or no dampener)
    pub async fn get_dampener_value(&self) -> Option<Decimal> {
        match &self.variant {
            ExecutorVariant::Basic { .. } => None, // Unlimited has no dampener
            ExecutorVariant::RateLimited { executor, .. } => {
                Some(executor.get_dampener_value().await)
            }
        }
    }

    /// Shutdown the executor and wait for completion
    pub async fn shutdown(&mut self) -> anyhow::Result<()> {
        // Close the request channel to signal shutdown
        // We can't drop the sender while borrowed, so we'll rely on the handles finishing
        // when their receivers are closed

        match &mut self.variant {
            ExecutorVariant::Basic { executor } => {
                // Wait for all executor handles to complete
                for handle in executor.handles.drain(..) {
                    handle
                        .await
                        .map_err(|e| anyhow::anyhow!("Executor handle failed: {}", e))?;
                }
                Ok(())
            }
            ExecutorVariant::RateLimited { executor, .. } => {
                // Wait for all executor handles to complete
                for handle in executor.handles.drain(..) {
                    handle
                        .await
                        .map_err(|e| anyhow::anyhow!("Executor handle failed: {}", e))?;
                }
                Ok(())
            }
        }
    }

    /// Check if this executor is rate limited
    pub fn is_rate_limited(&self) -> bool {
        match &self.variant {
            ExecutorVariant::Basic { .. } => false,
            ExecutorVariant::RateLimited { .. } => true,
        }
    }
}
