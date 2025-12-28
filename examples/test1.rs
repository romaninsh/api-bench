use anyhow::Result;
use chrono::Utc;
use clap::Parser;
use colored::*;
use dashmap::DashMap;
use rust_decimal::Decimal;
use serde_json::json;
use std::collections::HashMap;
use std::convert::TryInto;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, Semaphore};
use tokio::time::{interval, sleep};
use uuid::Uuid;
use warp::Filter;

#[derive(Parser)]
#[command(about = "API benchmark server")]
struct Args {
    #[arg(
        short,
        long,
        default_value = "0.1",
        help = "Delay in seconds for each payload request"
    )]
    d: Decimal,
    #[arg(short, long, default_value = "1", help = "Number of threads")]
    n: usize,
    #[arg(
        short,
        long,
        default_value = "10",
        help = "Rate limit: requests per second per auth token"
    )]
    r: u64,
}

type TokenStore = Arc<RwLock<HashMap<String, bool>>>;
type Counter = Arc<RwLock<u64>>;
type AuthCounter = Arc<RwLock<u64>>;
type RateLimitCounter = Arc<RwLock<u64>>;
type ConcurrencyLimiter = Arc<Semaphore>;
type RateLimiter = Arc<DashMap<String, Vec<Instant>>>;

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let delay = args.d;
    let tokens: TokenStore = Arc::new(RwLock::new(HashMap::new()));
    let counter: Counter = Arc::new(RwLock::new(0));
    let auth_counter: AuthCounter = Arc::new(RwLock::new(0));
    let rate_limit_counter: RateLimitCounter = Arc::new(RwLock::new(0));
    let limiter: ConcurrencyLimiter = Arc::new(Semaphore::new(args.n));
    let rate_limiter: RateLimiter = Arc::new(DashMap::new());
    let start_time = Instant::now();

    let health = warp::path("health")
        .and(warp::get())
        .map(|| warp::reply::with_status("OK", warp::http::StatusCode::OK));

    let auth = warp::path("auth")
        .and(warp::post())
        .and(with_tokens(tokens.clone()))
        .and(with_auth_counter(auth_counter.clone()))
        .and_then(handle_auth);

    let payload = warp::path("payload")
        .and(warp::get())
        .and(warp::header::<String>("authorization"))
        .and(with_tokens(tokens.clone()))
        .and(with_counter(counter.clone()))
        .and(with_delay(delay))
        .and(with_limiter(limiter.clone()))
        .and(with_rate_limiter(rate_limiter.clone(), args.r))
        .and(with_rate_limit_counter(rate_limit_counter.clone()))
        .and_then(handle_payload);

    let routes = health.or(auth).or(payload);

    println!(
        "[{}] Server listening on port 8080 with {} threads, delay {}s, rate limit {} req/s per token",
        Utc::now().format("%Y-%m-%d %H:%M:%S").to_string().blue(),
        args.n,
        args.d,
        args.r
    );

    // Start stats reporter
    let stats_counter = counter.clone();
    let stats_auth_counter = auth_counter.clone();
    let stats_rate_limit_counter = rate_limit_counter.clone();
    tokio::spawn(async move {
        sleep(Duration::from_millis(100)).await; // Offset to avoid exact second boundaries
        let mut interval = interval(Duration::from_secs(1));
        let mut last_payload_count = 0;
        let mut last_auth_count = 0;
        let mut last_rate_limit_count = 0;

        loop {
            interval.tick().await;
            let current_payload_count = *stats_counter.read().await;
            let current_auth_count = *stats_auth_counter.read().await;
            let current_rate_limit_count = *stats_rate_limit_counter.read().await;
            let payload_requests_this_second = current_payload_count - last_payload_count;
            let auth_requests_this_second = current_auth_count - last_auth_count;
            let rate_limit_responses_this_second = current_rate_limit_count - last_rate_limit_count;

            if payload_requests_this_second > 0
                || auth_requests_this_second > 0
                || rate_limit_responses_this_second > 0
            {
                let elapsed = start_time.elapsed();
                let duration_str = format_precise_duration(elapsed);

                let mut message = format!("Served {} requests", payload_requests_this_second);
                if auth_requests_this_second > 0 {
                    message.push_str(&format!(", {} auth tokens", auth_requests_this_second));
                }
                if rate_limit_responses_this_second > 0 {
                    message.push_str(&format!(
                        ", {} rate limited (429)",
                        rate_limit_responses_this_second
                    ));
                }
                message.push_str(" in last second");

                println!("[{}] {}", duration_str.green(), message.yellow());
            }

            last_payload_count = current_payload_count;
            last_auth_count = current_auth_count;
            last_rate_limit_count = current_rate_limit_count;
        }
    });

    // Cleanup rate limiter periodically
    let cleanup_rate_limiter = rate_limiter.clone();
    tokio::spawn(async move {
        let mut interval = interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            let now = Instant::now();
            cleanup_rate_limiter.retain(|_, timestamps| {
                timestamps.retain(|&ts| now.duration_since(ts).as_secs() < 60);
                !timestamps.is_empty()
            });
        }
    });

    warp::serve(routes).run(([127, 0, 0, 1], 8080)).await;

    Ok(())
}

fn with_tokens(
    tokens: TokenStore,
) -> impl Filter<Extract = (TokenStore,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || tokens.clone())
}

fn with_counter(
    counter: Counter,
) -> impl Filter<Extract = (Counter,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || counter.clone())
}

fn with_delay(
    delay: Decimal,
) -> impl Filter<Extract = (Decimal,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || delay)
}

fn with_limiter(
    limiter: ConcurrencyLimiter,
) -> impl Filter<Extract = (ConcurrencyLimiter,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || limiter.clone())
}

fn with_rate_limiter(
    rate_limiter: RateLimiter,
    rate_limit: u64,
) -> impl Filter<Extract = (RateLimiter, u64), Error = std::convert::Infallible> + Clone {
    warp::any()
        .map(move || rate_limiter.clone())
        .and(warp::any().map(move || rate_limit))
}

fn with_rate_limit_counter(
    counter: RateLimitCounter,
) -> impl Filter<Extract = (RateLimitCounter,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || counter.clone())
}

fn with_auth_counter(
    auth_counter: AuthCounter,
) -> impl Filter<Extract = (AuthCounter,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || auth_counter.clone())
}

async fn handle_auth(
    tokens: TokenStore,
    auth_counter: AuthCounter,
) -> Result<impl warp::Reply, warp::Rejection> {
    let token = Uuid::new_v4().to_string();
    tokens.write().await.insert(token.clone(), true);

    let mut count = auth_counter.write().await;
    *count += 1;

    Ok(warp::reply::json(&json!({"token": token})))
}

async fn handle_payload(
    auth_header: String,
    tokens: TokenStore,
    counter: Counter,
    delay: Decimal,
    limiter: ConcurrencyLimiter,
    rate_limiter: RateLimiter,
    rate_limit: u64,
    rate_limit_counter: RateLimitCounter,
) -> Result<warp::reply::WithStatus<warp::reply::Json>, warp::Rejection> {
    let _permit = limiter.acquire().await.unwrap();
    let token = auth_header.strip_prefix("Bearer ").unwrap_or(&auth_header);

    if !tokens.read().await.contains_key(token) {
        return Ok(warp::reply::with_status(
            warp::reply::json(&json!({"error": "Unauthorized"})),
            warp::http::StatusCode::UNAUTHORIZED,
        ));
    }

    // Rate limiting check
    let now = Instant::now();
    let mut should_rate_limit = false;

    rate_limiter
        .entry(token.to_string())
        .and_modify(|timestamps| {
            timestamps.retain(|&ts| now.duration_since(ts).as_secs() < 1);
            if timestamps.len() >= rate_limit as usize {
                should_rate_limit = true;
            } else {
                timestamps.push(now);
            }
        })
        .or_insert_with(|| vec![now]);

    if should_rate_limit {
        let mut rate_limit_count = rate_limit_counter.write().await;
        *rate_limit_count += 1;
        drop(rate_limit_count);

        return Ok(warp::reply::with_status(
            warp::reply::json(&json!({"error": "Rate limit exceeded"})),
            warp::http::StatusCode::TOO_MANY_REQUESTS,
        ));
    }

    let delay_ms: u64 = (delay * Decimal::from(1000)).try_into().unwrap_or(0);
    sleep(Duration::from_millis(delay_ms)).await;

    let mut count = counter.write().await;
    *count += 1;
    let current = *count;

    Ok(warp::reply::with_status(
        warp::reply::json(&json!({"sequence": current})),
        warp::http::StatusCode::OK,
    ))
}

fn format_precise_duration(duration: Duration) -> String {
    let total_millis = duration.as_millis() as u64;
    let hours = total_millis / 3600000;
    let minutes = (total_millis % 3600000) / 60000;
    let seconds = (total_millis % 60000) / 1000;
    let centiseconds = (total_millis % 1000) / 10;

    if hours > 0 {
        format!(
            "+{}:{:02}:{:02}.{:02}",
            hours, minutes, seconds, centiseconds
        )
    } else {
        format!("+{:02}:{:02}.{:02}", minutes, seconds, centiseconds)
    }
}
