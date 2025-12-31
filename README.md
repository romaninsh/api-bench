# API Bench

A Rust-based API benchmarking tool with server and client components for testing HTTP endpoint
performance, rate limiting, and adaptive load testing:

![Screenshot](./demo.png)

## Test1 - HTTP Server

Test1 provides a mock API server with three endpoints and configurable rate limiting. It simulates
real-world API behavior with authentication, payload delivery delays, and per-token rate limiting.
The server reports real-time statistics about served requests and issued authentication tokens.

### Examples

- `cargo run --example test1` - Start server on port 8080 with default settings (0.1s delay, 1
  thread, 10 req/s rate limit)
- `cargo run --example test1 -- -d 0.5 -r 20` - Server with 0.5 second payload delay and 20 requests
  per second rate limit
- `cargo run --example test1 -- -n 4 -r 5` - Use 4 concurrent threads with strict 5 req/s rate
  limiting
- `cargo run --example test1 -- -d 2.5 -n 8 -r 100` - High-capacity server with 2.5s delay, 8
  threads, and 100 req/s limit
- `cargo run --example test1 -- --help` - Display all available server configuration options

## Test2 - HTTP Client

Test2 is an adaptive benchmarking client that tests API servers with intelligent rate limiting
detection. It includes error tracking, adaptive dampening to find optimal throughput, and flexible
execution modes for both fixed request counts and continuous load testing.

### Examples

- `cargo run --example test2 -- -n 100` - Send exactly 100 requests without timeout constraints
- `cargo run --example test2 -- -t 30` - Run continuous load test for 30 seconds with adaptive rate
  discovery
- `cargo run --example test2 -- -n 500 -r 15` - Send 500 requests expecting 15 req/s server rate
  limit with adaptive dampening
- `cargo run --example test2 -- -r 5 -t 60` - Continuous testing for 1 minute starting at 5 req/s
  with automatic rate optimization
- `cargo run --example test2 -- --url http://api.example.com:9000 -n 50` - Benchmark external API
  server with 50 requests

## Test3 - Channel-Based Concurrent Client

Test3 demonstrates a sophisticated channel-based architecture for high-performance API benchmarking.
It uses generic channels to pipeline request generation, concurrent execution, and response
processing with detailed latency tracking and rate limiting detection.

### Examples

- `cargo run --example test3 -- -n 100 -a 3 -c 5` - Process 100 requests using 3 auth tokens with 5
  concurrent threads
- `cargo run --example test3 -- -t 30 -a 5 -c 10` - Run continuously for 30 seconds with 5 tokens
  and 10 concurrent workers
- `cargo run --example test3 -- -n 500 -a 2 -c 3` - Send 500 requests with minimal concurrency using
  2 auth tokens
- `cargo run --example test3 -- --url http://api.example.com -t 60 -a 4` - Benchmark external server
  for 1 minute with 4 tokens
- `cargo run --example test3 -- -a 1 -c 1 -n 50` - Single-threaded sequential processing with one
  auth token

## Architecture

The tool uses a multi-component architecture with both sequential and channel-based clients:

**Test1 (Server)**: Configurable API server with realistic patterns including health checks,
token-based authentication, payload delivery with delays, and per-token rate limiting.

**Test2 (Sequential Client)**: Single-threaded adaptive client with intelligent rate limiting
detection that learns server capacity and optimizes throughput.

**Test3 (Channel Architecture)**: Advanced concurrent client using generic channels:

- `PayloadInfiniteTester<T>`: Generic request generator with round-robin auth token distribution
- `BasicConcurrentRequestExecutor<T>`: Concurrent processor with exponential backoff retry logic for
  rate limiting
- Generic metadata system for end-to-end latency tracking via timestamped requests
- Real-time statistics with RPS monitoring and latency analysis

## Dependencies

- **tokio** - Async runtime for concurrent request handling and channel operations
- **reqwest** - HTTP client for benchmarking requests
- **warp** - Web server framework with concurrent request processing
- **clap** - Command-line argument parsing with derive macros
- **rust_decimal** - Precise decimal arithmetic for timing and rates
- **dashmap** - Concurrent hashmap for rate limiting state management
- **colored** - Terminal output coloring for error reporting and statistics
- **chrono** - Date/time handling for server logging and timestamps
- **uuid** - Authentication token generation
- **serde_json** - JSON serialization for API responses
