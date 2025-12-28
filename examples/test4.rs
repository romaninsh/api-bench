use anyhow::Result;
use api_bench::payload_infinite_tester::PayloadInfiniteTester;
use api_bench::rate_limited_concurrent_request_executor::RateLimitedConcurrentRequestExecutor;
use clap::Parser;

use reqwest::Client;
use rust_decimal::Decimal;
use serde_json::Value;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::RwLock;
use tokio::time::{Duration, interval, sleep};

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

#[derive(Parser)]
struct Args {
    #[arg(short, long, default_value = "3", help = "Number of auth tokens")]
    a: usize,
    #[arg(
        short,
        long,
        help = "Number of requests to send (optional, runs continuously if not specified)"
    )]
    n: Option<usize>,
    #[arg(
        long,
        default_value = "http://127.0.0.1:8080",
        help = "Server URL to benchmark"
    )]
    url: String,
    #[arg(short, long, help = "Timeout in seconds before stopping benchmark")]
    t: Option<Decimal>,
    #[arg(short = 'c', long, default_value = "5", help = "Concurrency level")]
    concurrency: usize,
    #[arg(
        short,
        long,
        default_value = "10",
        help = "Rate limit in requests per second"
    )]
    rate_limit: Decimal,
    #[arg(
        long,
        action = clap::ArgAction::SetTrue,
        help = "Disable dampener (enabled by default)"
    )]
    no_dampener: bool,
    #[arg(short, long, help = "Spawner rate in requests per second (optional)")]
    spawner_rate: Option<Decimal>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let client = Client::new();

    // Check health
    let health_url = format!("{}/health", args.url);
    let health_response = client.get(&health_url).send().await?;
    if !health_response.status().is_success() {
        anyhow::bail!("Health check failed: {}", health_response.status());
    }
    println!("Health check passed");

    // Get auth tokens
    let auth_url = format!("{}/auth", args.url);
    let mut auth_tokens = Vec::new();

    for i in 1..=args.a {
        let auth_response = client.post(&auth_url).send().await?;
        if !auth_response.status().is_success() {
            anyhow::bail!("Auth {} failed: {}", i, auth_response.status());
        }

        let auth_json: Value = auth_response.json().await?;
        let token = auth_json["token"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("No token in auth response {}", i))?;

        auth_tokens.push(token.to_string());
        println!("Got auth token {}: {}", i, &token[..8]);
    }

    // Initialize channel with tokens and 100 capacity
    println!(
        "Initializing PayloadInfiniteTester with {} tokens, capacity 100",
        args.a
    );
    let metadata_template = RequestMetadata::default();
    let tester = PayloadInfiniteTester::<RequestMetadata>::new(
        auth_tokens,
        100,
        args.url.clone(),
        metadata_template,
        args.spawner_rate,
    );

    // Initialize rate-limited concurrent request executor
    let use_dampener = !args.no_dampener;
    println!(
        "Initializing RateLimitedConcurrentRequestExecutor with {} threads, rate limit: {} req/s, dampener: {}",
        args.concurrency, args.rate_limit, use_dampener
    );
    let (mut executor, shared_state) = RateLimitedConcurrentRequestExecutor::<RequestMetadata>::new(
        args.concurrency,
        tester.receiver,
        args.rate_limit,
        use_dampener,
    );

    // Setup timeout if specified
    if let Some(timeout_secs) = args.t {
        tokio::spawn(async move {
            let timeout_ms = (timeout_secs * Decimal::from(1000))
                .to_string()
                .parse::<u64>()
                .unwrap_or(0);
            sleep(Duration::from_millis(timeout_ms)).await;
            println!("Timeout reached!");
            std::process::exit(0);
        });
    }

    let start_time = Instant::now();
    let completed = Arc::new(RwLock::new(0usize));
    let latencies = Arc::new(RwLock::new(Vec::<u128>::new()));

    // Start stats reporter
    let stats_completed = completed.clone();
    let stats_latencies = latencies.clone();
    let response_latencies = Arc::new(RwLock::new(Vec::<u128>::new()));
    let stats_response_latencies = response_latencies.clone();
    let stats_shared_state = shared_state.clone();
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(1));
        let mut last_count = 0;
        let mut last_retry_count = 0;

        loop {
            interval.tick().await;
            let current_count = *stats_completed.read().await;
            let current_retry_count = {
                let state = stats_shared_state.read().await;
                state.retry_429_count
            };
            let rps = current_count - last_count;
            let new_429s = current_retry_count - last_retry_count;
            let elapsed = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();
            let avg_rps = if elapsed > Decimal::ZERO {
                Decimal::from(current_count) / elapsed
            } else {
                Decimal::ZERO
            };

            let latency_display = {
                let request_latency_vec = stats_latencies.read().await;
                let response_latency_vec = stats_response_latencies.read().await;

                let request_display = if !request_latency_vec.is_empty() {
                    let avg_request_latency = request_latency_vec.iter().sum::<u128>()
                        / request_latency_vec.len() as u128;
                    format!(" | Req Latency: {}ms", avg_request_latency)
                } else {
                    String::new()
                };

                let response_display = if !response_latency_vec.is_empty() {
                    let avg_response_latency = response_latency_vec.iter().sum::<u128>()
                        / response_latency_vec.len() as u128;
                    format!(" | Resp Latency: {}ms", avg_response_latency)
                } else {
                    String::new()
                };

                format!("{}{}", request_display, response_display)
            };

            let rate_display = {
                let state = stats_shared_state.read().await;
                let actual_rate = state.actual_rate;
                if actual_rate > Decimal::ZERO {
                    format!(" | Actual: {}", actual_rate.round_dp(1))
                } else {
                    String::new()
                }
            };

            let retry_display = if new_429s > 0 {
                format!(" | 429s: {}", new_429s)
            } else {
                String::new()
            };

            println!(
                "RPS: {} | Avg RPS: {} | Total: {}{}{}{}",
                rps,
                avg_rps.round_dp(2),
                current_count,
                latency_display,
                rate_display,
                retry_display
            );
            last_count = current_count;
            last_retry_count = current_retry_count;
        }
    });

    println!("Starting benchmark...");
    println!("RPS: 0 | Avg RPS: 0 | Total: 0");

    match args.n {
        Some(n) => {
            // Read fixed number of responses
            println!("Reading {} responses...", n);
            for _ in 1..=n {
                match executor.receiver.recv().await {
                    Some(mut response) => {
                        response.request.metadata.received_at = Some(Instant::now());

                        // Calculate request latency (end-to-end pipeline)
                        let request_latency_ms = if let (Some(created), Some(received)) = (
                            response.request.metadata.created_at,
                            response.request.metadata.received_at,
                        ) {
                            received.duration_since(created).as_millis()
                        } else {
                            0
                        };

                        // Calculate response latency (HTTP execution only)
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
                                    let mut count = completed.write().await;
                                    *count += 1;
                                    drop(count);

                                    let mut request_latency_vec = latencies.write().await;
                                    if request_latency_ms > 0 {
                                        request_latency_vec.push(request_latency_ms);
                                    }
                                    drop(request_latency_vec);

                                    // Track response latency
                                    let mut response_latency_vec = response_latencies.write().await;
                                    if response_latency_ms > 0 {
                                        response_latency_vec.push(response_latency_ms);
                                    }
                                }
                            }
                            Err(_) => {}
                        }
                    }
                    None => {
                        break;
                    }
                }
            }

            let final_count = *completed.read().await;

            let request_latency_vec = latencies.read().await;
            let response_latency_vec = response_latencies.read().await;
            let total_time = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();

            let avg_request_latency = if !request_latency_vec.is_empty() {
                request_latency_vec.iter().sum::<u128>() / request_latency_vec.len() as u128
            } else {
                0
            };

            let avg_response_latency = if !response_latency_vec.is_empty() {
                response_latency_vec.iter().sum::<u128>() / response_latency_vec.len() as u128
            } else {
                0
            };

            println!(
                "Completed {} requests in {}s | Final avg RPS: {} | Avg Req Latency: {}ms | Avg Resp Latency: {}ms",
                final_count,
                total_time.round_dp(2),
                (Decimal::from(final_count) / total_time).round_dp(2),
                avg_request_latency,
                avg_response_latency
            );
        }
        None => {
            // Read responses continuously
            println!("Reading responses continuously...");
            loop {
                match executor.receiver.recv().await {
                    Some(mut response) => {
                        response.request.metadata.received_at = Some(Instant::now());

                        // Calculate request latency (end-to-end pipeline)
                        let request_latency_ms = if let (Some(created), Some(received)) = (
                            response.request.metadata.created_at,
                            response.request.metadata.received_at,
                        ) {
                            received.duration_since(created).as_millis()
                        } else {
                            0
                        };

                        // Calculate response latency (HTTP execution only)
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
                                    let mut count = completed.write().await;
                                    *count += 1;
                                    drop(count);

                                    let mut request_latency_vec = latencies.write().await;
                                    if request_latency_ms > 0 {
                                        request_latency_vec.push(request_latency_ms);
                                    }
                                    drop(request_latency_vec);

                                    // Track response latency
                                    let mut response_latency_vec = response_latencies.write().await;
                                    if response_latency_ms > 0 {
                                        response_latency_vec.push(response_latency_ms);
                                    }
                                }
                            }
                            Err(_) => {}
                        }
                    }
                    None => {
                        break;
                    }
                }
            }
        }
    }

    println!("Test4 completed successfully!");
    Ok(())
}
