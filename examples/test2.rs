use anyhow::Result;
use clap::Parser;
use colored::*;
use reqwest::Client;
use rust_decimal::Decimal;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tokio::time::{interval, sleep};

#[derive(Parser)]
#[command(about = "API benchmark client")]
struct Args {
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
    #[arg(
        short,
        long,
        help = "Expected server rate limit (requests per second per token)"
    )]
    r: Option<Decimal>,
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

    // Get auth token
    let auth_url = format!("{}/auth", args.url);
    let auth_response = client.post(&auth_url).send().await?;
    if !auth_response.status().is_success() {
        anyhow::bail!("Auth failed: {}", auth_response.status());
    }

    let auth_json: Value = auth_response.json().await?;
    let token = auth_json["token"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("No token in auth response"))?;

    println!("Got auth token: {}", &token[..8]);

    // Rate dampener setup
    let use_dampener = args.r.is_some();

    match (args.n, &args.r) {
        (Some(n), Some(r)) => match args.t {
            Some(t) => println!(
                "Starting benchmark: {} requests with {}s timeout (expecting {}req/s rate limit{})",
                n,
                t,
                r,
                if use_dampener {
                    ", with adaptive dampener"
                } else {
                    ""
                }
            ),
            None => println!(
                "Starting benchmark: {} requests (expecting {}req/s rate limit{})",
                n,
                r,
                if use_dampener {
                    ", with adaptive dampener"
                } else {
                    ""
                }
            ),
        },
        (None, Some(r)) => match args.t {
            Some(t) => println!(
                "Starting benchmark: continuous for {}s (expecting {}req/s rate limit{})",
                t,
                r,
                if use_dampener {
                    ", with adaptive dampener"
                } else {
                    ""
                }
            ),
            None => println!(
                "Starting benchmark: continuous (expecting {}req/s rate limit{})",
                r,
                if use_dampener {
                    ", with adaptive dampener"
                } else {
                    ""
                }
            ),
        },
        (Some(n), None) => match args.t {
            Some(t) => println!("Starting benchmark: {} requests with {}s timeout", n, t),
            None => println!("Starting benchmark: {} requests", n),
        },
        (None, None) => match args.t {
            Some(t) => println!("Starting benchmark: continuous for {}s", t),
            None => println!("Starting benchmark: continuous"),
        },
    }

    // Setup counters
    let completed = Arc::new(RwLock::new(0usize));
    let errors = Arc::new(RwLock::new(HashMap::<String, usize>::new()));
    let latencies = Arc::new(RwLock::new(Vec::<u128>::new()));
    let start_time = Instant::now();
    let dampener_adjustment = Arc::new(RwLock::new(Decimal::ZERO));

    // Start stats reporter with dampener tracking
    let stats_completed = completed.clone();
    let stats_dampener = dampener_adjustment.clone();
    let stats_latencies = latencies.clone();
    let base_rate = args.r;
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(1));
        let mut last_count = 0;

        loop {
            interval.tick().await;
            let current_count = *stats_completed.read().await;
            let rps = current_count - last_count;
            let elapsed = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();
            let avg_rps = if elapsed > Decimal::ZERO {
                Decimal::from(current_count) / elapsed
            } else {
                Decimal::ZERO
            };

            // Update dampener if enabled
            if use_dampener && elapsed >= Decimal::ONE {
                if let Some(expected_rate) = base_rate {
                    let total_expected = expected_rate * elapsed;
                    let actual_total = Decimal::from(current_count);
                    let new_adjustment = actual_total - total_expected;
                    *stats_dampener.write().await = new_adjustment;
                }
            }

            let dampener_display = if use_dampener {
                let current_adjustment = *stats_dampener.read().await;
                format!(" | Dampener: {}", current_adjustment.round_dp(1))
            } else {
                String::new()
            };

            let latency_display = {
                let latency_vec = stats_latencies.read().await;
                if !latency_vec.is_empty() {
                    let avg_latency = latency_vec.iter().sum::<u128>() / latency_vec.len() as u128;
                    format!(" | Avg Latency: {}ms", avg_latency)
                } else {
                    String::new()
                }
            };

            println!(
                "RPS: {} | Avg RPS: {} | Total: {}{}{}",
                rps,
                avg_rps.round_dp(2),
                current_count,
                latency_display,
                dampener_display
            );
            last_count = current_count;
        }
    });

    // Setup timeout if specified
    if let Some(timeout_secs) = args.t {
        let timeout_completed = completed.clone();
        tokio::spawn(async move {
            let timeout_ms = (timeout_secs * Decimal::from(1000))
                .to_string()
                .parse::<u64>()
                .unwrap_or(0);
            sleep(Duration::from_millis(timeout_ms)).await;
            let final_count = *timeout_completed.read().await;
            let total_time = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();
            println!(
                "Timeout reached! Completed {} requests in {}s | Final avg RPS: {}",
                final_count,
                total_time.round_dp(2),
                (Decimal::from(final_count) / total_time).round_dp(2)
            );
            std::process::exit(0);
        });
    }

    // Send requests
    let payload_url = format!("{}/payload", args.url);
    let auth_header = format!("Bearer {}", token);

    let mut handles = Vec::new();

    match args.n {
        Some(n) => {
            // Send fixed number of requests with rate limiting if specified
            if let Some(base_rate) = args.r {
                let current_adjustment = *dampener_adjustment.read().await;
                let target_rate = if use_dampener {
                    base_rate + current_adjustment
                } else {
                    base_rate
                };

                let delay_ms = if target_rate > Decimal::ZERO {
                    (Decimal::from(1000) / target_rate)
                        .to_string()
                        .parse::<u64>()
                        .unwrap_or(100)
                } else {
                    100
                };

                for _ in 0..n {
                    let client = client.clone();
                    let url = payload_url.clone();
                    let header = auth_header.clone();
                    let completed = completed.clone();
                    let errors = errors.clone();
                    let latencies = latencies.clone();

                    let handle = tokio::spawn(async move {
                        send_request(client, url, header, completed, errors, latencies).await;
                    });

                    handles.push(handle);
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
            } else {
                // No rate limiting - send all at once
                for _ in 0..n {
                    let client = client.clone();
                    let url = payload_url.clone();
                    let header = auth_header.clone();
                    let completed = completed.clone();
                    let errors = errors.clone();
                    let latencies = latencies.clone();

                    let handle = tokio::spawn(async move {
                        send_request(client, url, header, completed, errors, latencies).await;
                    });

                    handles.push(handle);
                }
            }

            // Wait for all requests to complete
            for handle in handles {
                let _ = handle.await;
            }
        }
        None => {
            // Send requests continuously with adaptive rate
            let end_time = if let Some(timeout) = args.t {
                Some(
                    start_time
                        + std::time::Duration::from_millis(
                            (timeout * Decimal::from(1000))
                                .to_string()
                                .parse::<u64>()
                                .unwrap_or(0),
                        ),
                )
            } else {
                None
            };

            while end_time.map_or(true, |end| std::time::Instant::now() < end) {
                let current_adjustment = *dampener_adjustment.read().await;

                if let Some(base_rate) = args.r {
                    let target_rate = if use_dampener {
                        base_rate + current_adjustment
                    } else {
                        base_rate
                    };

                    let delay_ms = if target_rate > Decimal::ZERO {
                        (Decimal::from(1000) / target_rate)
                            .to_string()
                            .parse::<u64>()
                            .unwrap_or(100)
                    } else {
                        100
                    };

                    let client = client.clone();
                    let url = payload_url.clone();
                    let header = auth_header.clone();
                    let completed = completed.clone();
                    let errors = errors.clone();
                    let latencies = latencies.clone();

                    let handle = tokio::spawn(async move {
                        send_request(client, url, header, completed, errors, latencies).await;
                    });

                    handles.push(handle);
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                } else {
                    // No rate limit - send requests as fast as possible
                    let client = client.clone();
                    let url = payload_url.clone();
                    let header = auth_header.clone();
                    let completed = completed.clone();
                    let errors = errors.clone();
                    let latencies = latencies.clone();

                    let handle = tokio::spawn(async move {
                        send_request(client, url, header, completed, errors, latencies).await;
                    });

                    handles.push(handle);
                }
            }

            // Wait for remaining requests to complete
            for handle in handles {
                let _ = handle.await;
            }
        }
    }

    let final_count = *completed.read().await;
    let error_counts = errors.read().await;
    let latency_vec = latencies.read().await;
    let total_time = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();

    let avg_latency = if !latency_vec.is_empty() {
        latency_vec.iter().sum::<u128>() / latency_vec.len() as u128
    } else {
        0
    };

    println!(
        "Completed {} requests in {}s | Final avg RPS: {} | Avg Latency: {}ms",
        final_count,
        total_time.round_dp(2),
        (Decimal::from(final_count) / total_time).round_dp(2),
        avg_latency
    );

    if !error_counts.is_empty() {
        println!("\nError Summary:");
        for (error, count) in error_counts.iter() {
            println!("  {} ({}x)", error.bright_red(), count);
        }
    }

    Ok(())
}

async fn send_request(
    client: reqwest::Client,
    url: String,
    header: String,
    completed: Arc<RwLock<usize>>,
    errors: Arc<RwLock<HashMap<String, usize>>>,
    latencies: Arc<RwLock<Vec<u128>>>,
) {
    let request_start = Instant::now();
    match client
        .get(&url)
        .header("Authorization", &header)
        .send()
        .await
    {
        Ok(response) => {
            let latency = request_start.elapsed().as_millis();
            if response.status().is_success() {
                let mut count = completed.write().await;
                *count += 1;
                drop(count);

                let mut latency_vec = latencies.write().await;
                latency_vec.push(latency);
            } else {
                let status_code = response.status().as_u16();
                let error_text = response.text().await.unwrap_or_default();
                let error_key = format!("{}: {}", status_code, error_text);

                let mut error_counts = errors.write().await;
                let count = error_counts.entry(error_key.clone()).or_insert(0);
                *count += 1;

                if *count == 1 {
                    println!("{}", error_key.bright_red());
                } else if *count == 10 {
                    println!("{} (10 times)", error_key.bright_red());
                }
            }
        }
        Err(e) => {
            let error_key = format!("Network error: {}", e);

            let mut error_counts = errors.write().await;
            let count = error_counts.entry(error_key.clone()).or_insert(0);
            *count += 1;

            if *count == 1 {
                println!("{}", error_key.bright_red());
            } else if *count == 10 {
                println!("{} (10 times)", error_key.bright_red());
            }
        }
    }
}
