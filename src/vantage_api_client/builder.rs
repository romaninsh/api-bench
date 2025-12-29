use crate::vantage_api_client::response_matcher::ResponseMetadata;

use super::client::VantageApiClient;
use super::executor::Executor;
use super::response_matcher::ResponseMatcher;
use super::stats::Stats;
use reqwest::Client;
use rust_decimal::Decimal;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;
use tokio::sync::mpsc;

pub struct VantageApiClientBuilder {
    http_client: Client,
    retries: usize,
    capacity: usize,
    pool_config: Option<PoolConfig>,
    stats_config: Option<StatsConfig>,
}

pub enum PoolConfig {
    Unlimited {
        threads: usize,
    },
    Limited {
        threads: usize,
        rate_limit: Decimal,
        dampener_config: Option<DampenerConfig>,
    },
}

pub struct DampenerConfig {
    pub min_multiplier: usize,
    pub max_multiplier: usize,
}

pub struct StatsConfig {
    pub interval: Duration,
    pub callback: Box<dyn Fn(&Stats) + Send + Sync>,
}

impl VantageApiClientBuilder {
    pub fn new(http_client: Client) -> Self {
        Self {
            http_client,
            retries: 3,
            capacity: 100,
            pool_config: None,
            stats_config: None,
        }
    }

    pub fn with_retries(mut self, retries: usize) -> Self {
        self.retries = retries;
        self
    }

    pub fn with_capacity(mut self, capacity: usize) -> Self {
        self.capacity = capacity;
        self
    }

    pub fn with_unlimited_client_pool(mut self, threads: usize) -> Self {
        self.pool_config = Some(PoolConfig::Unlimited { threads });
        self
    }

    pub fn with_limited_client_pool(mut self, threads: usize, rate_limit: Decimal) -> Self {
        self.pool_config = Some(PoolConfig::Limited {
            threads,
            rate_limit,
            dampener_config: None,
        });
        self
    }

    pub fn with_dampener(mut self, min_multiplier: usize, max_multiplier: usize) -> Self {
        if let Some(PoolConfig::Limited {
            dampener_config, ..
        }) = &mut self.pool_config
        {
            *dampener_config = Some(DampenerConfig {
                min_multiplier,
                max_multiplier,
            });
        }
        self
    }

    pub fn with_stats_interval<F>(mut self, interval: Duration, callback: F) -> Self
    where
        F: Fn(&Stats) + Send + Sync + 'static,
    {
        self.stats_config = Some(StatsConfig {
            interval,
            callback: Box::new(callback),
        });
        self
    }

    pub async fn build(self, base_url: &str) -> anyhow::Result<Arc<VantageApiClient>> {
        use super::client::VantageApiClient;
        use super::stats::Stats;
        use std::sync::{Arc, Mutex};
        use tokio::sync::RwLock;

        // Create executor based on pool_config - executor is required
        let executor = match self.pool_config {
            Some(PoolConfig::Unlimited { threads }) => {
                Executor::new_unlimited(threads, self.capacity)
            }
            Some(PoolConfig::Limited {
                threads,
                rate_limit,
                dampener_config,
            }) => {
                let use_dampener = dampener_config.is_some();
                Executor::new_rate_limited(threads, rate_limit, use_dampener, self.capacity)
            }
            None => panic!("Pool config must be selected"),
        };

        let client = VantageApiClient {
            stats: Arc::new(RwLock::new(Stats::new())),
            executor: executor,
            base_url: base_url.to_string(),
            http_client: self.http_client,
            shutdown: Arc::new(RwLock::new(false)),
            total_stats: Arc::new(Mutex::new(Stats::new())),
            last_snapshot: Arc::new(Mutex::new(None)),
            request_seq: AtomicU64::new(0),
            response_matcher: ResponseMatcher::new(),
        };
        let client = Arc::new(client);

        let client_clone = client.clone();

        let matcher_handle = tokio::spawn(async move {
            loop {
                let response = client_clone.executor.recv_response().await.unwrap();
                let r = ResponseMetadata {
                    received_at: Some(std::time::Instant::now()),
                    request_id: todo!(),
                    response: response.result.unwrap(),
                    error: todo!(),
                    retries: todo!(),
                    response_started_at: todo!(),
                    response_completed_at: todo!(),
                };
                client_clone
                    .response_matcher
                    .complete_request(response.unwrap())
                    .await
            }
        });

        Ok(client)
    }
}
