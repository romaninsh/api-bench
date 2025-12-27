use anyhow::Result;
use clap::Parser;
use reqwest::Client;
use rust_decimal::Decimal;
use serde_json::Value;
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
        default_value = "1000",
        help = "Number of requests to send"
    )]
    n: usize,
    #[arg(
        long,
        default_value = "http://127.0.0.1:8080",
        help = "Server URL to benchmark"
    )]
    url: String,
    #[arg(
        short,
        long,
        default_value = "10",
        help = "Timeout in seconds before stopping benchmark"
    )]
    t: Decimal,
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
    println!(
        "Starting benchmark: {} requests with {}s timeout",
        args.n, args.t
    );

    // Setup counters
    let completed = Arc::new(RwLock::new(0usize));
    let start_time = Instant::now();

    // Start stats reporter
    let stats_completed = completed.clone();
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(1));
        let mut last_count = 0;

        loop {
            interval.tick().await;
            let current_count = *stats_completed.read().await;
            let rps = current_count - last_count;
            let elapsed = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();
            let avg_rps = Decimal::from(current_count) / elapsed;

            println!(
                "RPS: {} | Avg RPS: {} | Total: {}",
                rps,
                avg_rps.round_dp(2),
                current_count
            );
            last_count = current_count;
        }
    });

    // Setup timeout
    {
        let timeout_secs = args.t;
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

    for _ in 0..args.n {
        let client = client.clone();
        let url = payload_url.clone();
        let header = auth_header.clone();
        let completed = completed.clone();

        let handle = tokio::spawn(async move {
            match client
                .get(&url)
                .header("Authorization", &header)
                .send()
                .await
            {
                Ok(response) => {
                    if response.status().is_success() {
                        let mut count = completed.write().await;
                        *count += 1;
                    }
                }
                Err(_) => {}
            }
        });

        handles.push(handle);
    }

    // Wait for all requests to complete
    for handle in handles {
        let _ = handle.await;
    }

    let final_count = *completed.read().await;
    let total_time = Decimal::from_f64_retain(start_time.elapsed().as_secs_f64()).unwrap();
    println!(
        "Completed {} requests in {}s | Final avg RPS: {}",
        final_count,
        total_time.round_dp(2),
        (Decimal::from(final_count) / total_time).round_dp(2)
    );

    Ok(())
}
