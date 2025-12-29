use anyhow::{Context, Result};
use clap::Parser;
use reqwest::Client;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde_json::Value;
use std::time::Duration;
use tokio::signal;
use tokio::time::sleep;

use api_bench::vantage_api_client::VantageApiClient;

#[derive(Parser)]
struct Args {
    #[arg(short = 'a', long, default_value = "3", help = "Number of auth tokens")]
    auth_tokens: usize,

    #[arg(
        short = 'c',
        long,
        default_value = "3",
        help = "Number of worker threads"
    )]
    threads: usize,

    #[arg(
        short,
        long,
        help = "Rate limit in requests per second (enables limited pool)"
    )]
    rate_limit: Option<Decimal>,

    #[arg(long, default_value = "http://127.0.0.1:8080", help = "Server URL")]
    url: String,

    #[arg(
        short = 'n',
        long,
        help = "Number of requests to send (unlimited if not specified)"
    )]
    requests: Option<usize>,

    #[arg(short, long, help = "Timeout in seconds before stopping benchmark")]
    timeout: Option<Decimal>,

    #[arg(long, help = "Enable stats reporting every N seconds")]
    stats_interval: Option<u64>,

    #[arg(long, help = "Enable dampener (only for limited pool)")]
    dampener: bool,

    #[arg(long, default_value = "3", help = "Number of retry attempts")]
    retries: usize,

    #[arg(long, default_value = "100", help = "Channel capacity")]
    capacity: Option<usize>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    // 1. Create request client
    let http_client = Client::builder().timeout(Duration::from_secs(10)).build()?;

    // 2. Ping health endpoint
    let health_response = http_client
        .get(&format!("{}/health", args.url))
        .send()
        .await?;

    if !health_response.status().is_success() {
        anyhow::bail!("Health check failed: {}", health_response.status());
    }

    // 3. Acquire auth tokens
    let mut auth_tokens = Vec::with_capacity(args.auth_tokens);

    for i in 1..=args.auth_tokens {
        let auth_response = http_client
            .post(&format!("{}/auth", args.url))
            .send()
            .await?;

        if !auth_response.status().is_success() {
            anyhow::bail!("Auth token {} failed: {}", i, auth_response.status());
        }

        let auth_json: Value = auth_response.json().await?;
        let token = auth_json["token"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("No token in auth response {}", i))?;

        auth_tokens.push(token.to_string());
    }

    let timeout_duration = args
        .timeout
        .map(|d| parse_duration_secs(&d))
        .transpose()
        .context("Parsing timeout")?;

    let channel_capacity = args
        .capacity
        .unwrap_or_else(|| args.requests.map_or(100, |n| n.min(100)));

    // 3. Configure VantageApiClient
    println!(
        "VantageApiClient config: {} threads, {} tokens, capacity={}, retries={}, {}",
        args.threads,
        auth_tokens.len(),
        channel_capacity,
        args.retries,
        if let Some(limit) = args.rate_limit {
            format!(
                "rate_limit={}{}",
                limit,
                if args.dampener { " +dampener" } else { "" }
            )
        } else {
            "unlimited".to_string()
        }
    );

    let mut client_builder = VantageApiClient::new(http_client)
        .with_retries(args.retries)
        .with_capacity(channel_capacity);

    client_builder = if let Some(rate_limit) = args.rate_limit {
        let mut builder = client_builder.with_limited_client_pool(args.threads, rate_limit);
        if args.dampener {
            builder = builder.with_dampener(1, 100);
        }
        builder
    } else {
        client_builder.with_unlimited_client_pool(args.threads)
    };

    if let Some(interval_secs) = args.stats_interval {
        client_builder =
            client_builder.with_stats_interval(Duration::from_secs(interval_secs), |stats| {
                println!(
                    "RPS: {} | Avg: {} | Total: {} | Errors: {} | Retries: {} | Latency: {}ms",
                    stats.get_average_rps(),
                    stats.get_average_rps(),
                    stats.total_requests,
                    stats.error_count,
                    stats.retry_count,
                    stats.get_average_latency_ms()
                );
            });
    }

    // 4. Build client using our main URL
    let client = client_builder.build(&args.url).await?;

    // 5. Start some futures
    let shutdown_future = async {
        signal::ctrl_c().await.ok();
        "Interrupted"
    };

    let timeout_future = async {
        if let Some(timeout) = timeout_duration {
            sleep(timeout).await;
        } else {
            std::future::pending::<()>().await;
        }
        "Timeout reached"
    };

    let benchmark_future = request_loop(client.clone(), auth_tokens, args.requests);

    let exit_reason = tokio::select! {
        result = benchmark_future => {
            match result {
                Ok(()) => "Benchmark completed",
                Err(_) => "Benchmark failed",
            }
        }
        reason = shutdown_future => reason,
        reason = timeout_future => reason,
    };

    println!("{}", exit_reason);
    client.graceful_shutdown().await?;

    if args.stats_interval.is_some() {
        sleep(Duration::from_secs(2)).await;
    }

    Ok(())
}

fn parse_duration_secs(duration: &Decimal) -> Result<Duration> {
    let duration_f64 = duration
        .to_f64()
        .ok_or_else(|| anyhow::anyhow!("Invalid duration value: {}", duration))?;
    Ok(Duration::from_secs_f64(duration_f64))
}

async fn request_loop(
    client: std::sync::Arc<VantageApiClient>,
    auth_tokens: Vec<String>,
    max_requests: Option<usize>,
) -> Result<()> {
    let mut request_count = 0usize;

    loop {
        if let Some(max) = max_requests {
            if request_count >= max {
                break;
            }
        }

        let current_auth_index = request_count % auth_tokens.len();
        request_count += 1;

        let response = client
            .get("/payload")
            .header(
                "Authorization",
                &format!("Bearer {}", auth_tokens[current_auth_index]),
            )
            .send()
            .await?;

        if !response.status().is_success() {
            return Err(anyhow::anyhow!("Request failed: {}", response.status()));
        }
    }

    Ok(())
}
