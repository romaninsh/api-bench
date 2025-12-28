use anyhow::Result;
use api_bench::dampener::apply_rate;
use clap::Parser;
use colored::*;
use reqwest::Client;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tokio::time::interval;

#[derive(Debug)]
enum RequestResult {
    Success,
    Retry429,
    Failed { error_key: String },
}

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
    #[arg(long, help = "Disable dampener (retry instantly on errors)")]
    no_dampener: bool,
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
    let use_dampener = args.r.is_some() && !args.no_dampener;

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
    let rate_limited_429 = Arc::new(RwLock::new(0usize));
    let latencies = Arc::new(RwLock::new(Vec::<u128>::new()));
    let start_time = Instant::now();
    let last_429_time = Arc::new(RwLock::new(None::<Instant>));
    let actual_rate = Arc::new(RwLock::new(Decimal::ZERO));
    let desired_rate = Arc::new(RwLock::new(args.r.unwrap_or(Decimal::ZERO)));

    // Start stats reporter with dampener tracking
    let stats_completed = completed.clone();
    let stats_rate_limited = rate_limited_429.clone();
    let stats_latencies = latencies.clone();
    let stats_last_429_time = last_429_time.clone();
    let stats_actual_rate = actual_rate.clone();
    let stats_desired_rate = desired_rate.clone();
    let base_rate = args.r;
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(1));
        let mut last_count = 0;
        let mut last_429_count = 0;

        loop {
            interval.tick().await;
            let current_count = *stats_completed.read().await;
            let current_429_count = *stats_rate_limited.read().await;
            let rps = current_count - last_count;
            let new_429s = current_429_count - last_429_count;
            let elapsed = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();
            let avg_rps = if elapsed > Decimal::ZERO {
                Decimal::from(current_count) / elapsed
            } else {
                Decimal::ZERO
            };

            // Update dampener if enabled
            if use_dampener && elapsed >= Decimal::ONE {
                if let Some(expected_rate) = base_rate {
                    let actual_rate = avg_rps;
                    let seconds_since_error =
                        if let Some(last_time) = *stats_last_429_time.read().await {
                            Decimal::from_f64_retain(last_time.elapsed().as_secs_f64())
                                .unwrap_or(Decimal::ZERO)
                        } else {
                            Decimal::from(1000) // No error yet, use high value
                        };
                    let adjusted_rate = apply_rate(expected_rate, actual_rate, seconds_since_error);
                    *stats_desired_rate.write().await = adjusted_rate;
                }
            }

            let dampener_display = if use_dampener {
                let actual = *stats_actual_rate.read().await;
                let desired = *stats_desired_rate.read().await;
                format!(
                    " | Actual: {} | Desired: {}",
                    actual.round_dp(1),
                    desired.round_dp(1)
                )
            } else {
                let actual = *stats_actual_rate.read().await;
                if actual > Decimal::ZERO {
                    format!(" | Actual: {}", actual.round_dp(1))
                } else {
                    String::new()
                }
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

            let rate_limit_display = if new_429s > 0 {
                format!(" | 429s: {}", new_429s).bright_yellow().to_string()
            } else {
                String::new()
            };

            println!(
                "RPS: {} | Avg RPS: {} | Total: {}{}{}{}",
                rps,
                avg_rps.round_dp(2),
                current_count,
                latency_display,
                dampener_display,
                rate_limit_display
            );
            last_count = current_count;
            last_429_count = current_429_count;
        }
    });

    // Send requests
    let payload_url = format!("{}/payload", args.url);
    let auth_header = format!("Bearer {}", token);

    // Setup end conditions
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

    // Rate limiting setup
    let loop_start_time = std::time::Instant::now();
    let mut request_count = 0usize;
    let mut before_request = loop_start_time;

    loop {
        // Check exit conditions
        if let Some(n) = args.n {
            if request_count >= n {
                break;
            }
        }
        if let Some(end) = end_time {
            if std::time::Instant::now() >= end {
                break;
            }
        }

        // Send request
        let result =
            send_request_raw(client.clone(), payload_url.clone(), auth_header.clone()).await;

        // Handle response
        match result {
            RequestResult::Success => {
                request_count += 1;
                let mut count = completed.write().await;
                *count += 1;
                drop(count);

                let latency_ms = before_request.elapsed().as_millis();
                let mut latency_vec = latencies.write().await;
                latency_vec.push(latency_ms);
            }
            RequestResult::Retry429 => {
                // Count for timing but not completion
                request_count += 1;
                *last_429_time.write().await = Some(before_request);
                let mut count_429 = rate_limited_429.write().await;
                *count_429 += 1;
            }
            RequestResult::Failed { error_key } => {
                // Failed requests counted in error counters, not request_count
                request_count += 1;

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

        // Apply rate limiting if configured
        if args.r.is_some() {
            // Update actual rate for stats
            let completed_count = *completed.read().await;
            let elapsed = loop_start_time.elapsed().as_secs_f64();

            if elapsed >= 0.1 && completed_count > 0 {
                let calculated_actual_rate = Decimal::from(completed_count)
                    / Decimal::from_f64_retain(elapsed).unwrap_or(Decimal::ONE);
                *actual_rate.write().await = calculated_actual_rate;
            }

            // Get current desired rate (set by dampener in stats loop)
            let calculated_desired_rate = *desired_rate.read().await;

            if calculated_desired_rate > Decimal::ZERO {
                let us_per_request = Decimal::from(1_000_000) / calculated_desired_rate;
                if let Some(us) = us_per_request.to_u64() {
                    let next_request_time = before_request + Duration::from_micros(us);
                    let now = std::time::Instant::now();
                    if next_request_time > now {
                        tokio::time::sleep(next_request_time - now).await;
                    }
                    before_request = next_request_time;
                } else {
                    before_request = std::time::Instant::now();
                }
            } else {
                before_request = std::time::Instant::now();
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

async fn send_request_raw(client: reqwest::Client, url: String, header: String) -> RequestResult {
    match client
        .get(&url)
        .header("Authorization", &header)
        .send()
        .await
    {
        Ok(response) => {
            let status_code = response.status().as_u16();

            if response.status().is_success() {
                RequestResult::Success
            } else if status_code == 429 {
                RequestResult::Retry429
            } else {
                let error_text = response.text().await.unwrap_or_default();
                let error_key = format!("{}: {}", status_code, error_text);
                RequestResult::Failed { error_key }
            }
        }
        Err(e) => {
            let error_key = format!("Network error: {}", e);
            RequestResult::Failed { error_key }
        }
    }
}
