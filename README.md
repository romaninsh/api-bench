# API Bench

A Rust-based API benchmarking tool with server and client components for testing HTTP endpoint performance, rate limiting, and adaptive load testing.

## Test1 - HTTP Server

Test1 provides a mock API server with three endpoints and configurable rate limiting. It simulates real-world API behavior with authentication, payload delivery delays, and per-token rate limiting. The server reports real-time statistics about served requests and issued authentication tokens.

### Examples

- `cargo run --example test1` - Start server on port 8080 with default settings (0.1s delay, 1 thread, 10 req/s rate limit)
- `cargo run --example test1 -- -d 0.5 -r 20` - Server with 0.5 second payload delay and 20 requests per second rate limit
- `cargo run --example test1 -- -n 4 -r 5` - Use 4 concurrent threads with strict 5 req/s rate limiting
- `cargo run --example test1 -- -d 2.5 -n 8 -r 100` - High-capacity server with 2.5s delay, 8 threads, and 100 req/s limit
- `cargo run --example test1 -- --help` - Display all available server configuration options

## Test2 - HTTP Client

Test2 is an adaptive benchmarking client that tests API servers with intelligent rate limiting detection. It includes error tracking, adaptive dampening to find optimal throughput, and flexible execution modes for both fixed request counts and continuous load testing.

### Examples

- `cargo run --example test2 -- -n 100` - Send exactly 100 requests without timeout constraints
- `cargo run --example test2 -- -t 30` - Run continuous load test for 30 seconds with adaptive rate discovery
- `cargo run --example test2 -- -n 500 -r 15` - Send 500 requests expecting 15 req/s server rate limit with adaptive dampening
- `cargo run --example test2 -- -r 5 -t 60` - Continuous testing for 1 minute starting at 5 req/s with automatic rate optimization
- `cargo run --example test2 -- --url http://api.example.com:9000 -n 50` - Benchmark external API server with 50 requests

## Architecture

The tool uses a two-component architecture where test1 serves as a configurable API server and test2 acts as an intelligent benchmarking client. The server implements realistic API patterns including health checks, token-based authentication, and payload delivery with configurable delays. The client features adaptive rate limiting that learns server capacity and optimizes request throughput while minimizing rate limit errors.

## Dependencies

- **tokio** - Async runtime for concurrent request handling
- **reqwest** - HTTP client for benchmarking requests
- **warp** - Web server framework for API endpoints
- **clap** - Command-line argument parsing
- **rust_decimal** - Precise decimal arithmetic for timing and rates
- **dashmap** - Concurrent hashmap for rate limiting state
- **colored** - Terminal output coloring for error reporting
- **chrono** - Date/time handling for server logging
