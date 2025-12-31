# VantageApiClient Architecture

## Overview

VantageApiClient provides a thread-safe HTTP client with built-in request/response matching, statistics tracking, and rate limiting capabilities.

## Architecture Diagram

```
┌─────────────────────────────────────────────────────────────────┐
│                        VantageApiClient                         │
│  ┌─────────────────┐                    ┌─────────────────────┐ │
│  │     Client      │                    │   Arc<RwLock<Stats>>│ │
│  │  (thread-safe)  │◄──────────────────►│    (shared stats)   │ │
│  │                 │                    │                     │ │
│  │ - get()         │                    │ - total_requests    │ │
│  │ - execute_req() │                    │ - error_count       │ │
│  │ - get_stats()   │                    │ - retry_count       │ │
│  └─────────────────┘                    │ - average_latency   │ │
│           │                             │ - rps               │ │
│           │                             └─────────────────────┘ │
│           ▼                                        ▲            │
│  ┌─────────────────────────────────────────────────┼──────────┐ │
│  │              ResponseMatcher                    │          │ │
│  │            (single-threaded)                    │          │ │
│  │                                                 │          │ │
│  │ ┌─────────────────┐    ┌──────────────────────┐ │          │ │
│  │ │ register_req()  │    │   Background Task    │ │          │ │
│  │ │ execute_req()   │    │                      │ │          │ │
│  │ │                 │    │ loop {               │ │          │ │
│  │ │ pending_reqs:   │    │   response =         │ │          │ │
│  │ │ HashMap<        │    │     executor.recv()  │ │          │ │
│  │ │   RequestId,    │    │                      │ │          │ │
│  │ │   oneshot::Tx   │    │   update_stats() ────┼─┼──────────┘ │
│  │ │ >               │    │                      │ │            │
│  │ └─────────────────┘    │   complete_req()     │ │            │
│  │           │            │ }                    │ │            │
│  │           │            └──────────────────────┘ │            │
│  │           │                       ▲             │            │
│  │           ▼                       │             │            │
│  │  ┌─────────────────────────────────┼───────────┐ │            │
│  │  │             Executor           │           │ │            │
│  │  │                               │           │ │            │
│  │  │ ┌─────────────────┐    ┌──────▼─────────┐ │ │            │
│  │  │ │ request_sender  │    │ ExecutorVariant│ │ │            │
│  │  │ │ mpsc::Sender    │    │                │ │ │            │
│  │  │ └─────────────────┘    │ ┌────────────┐ │ │ │            │
│  │  │          │             │ │   Basic    │ │ │ │            │
│  │  │          │             │ │     or     │ │ │ │            │
│  │  │          ▼             │ │RateLimited │ │ │ │            │
│  │  │ ┌─────────────────┐    │ └────────────┘ │ │ │            │
│  │  │ │ Worker Threads  │    │                │ │ │            │
│  │  │ │ (HTTP requests) │────┤ response_recv  │ │ │            │
│  │  │ │                 │    │ mpsc::Receiver │ │ │            │
│  │  │ └─────────────────┘    └────────────────┘ │ │            │
│  │  └─────────────────────────────────────────────┘ │            │
│  └─────────────────────────────────────────────────────────────┘ │
└─────────────────────────────────────────────────────────────────┘
```

## Request Flow

1. **Client Request Initiation**
   ```rust
   client.get("/api/data").send().await?
   ```

2. **Request Registration**
   - `Client.execute_request()` calls `ResponseMatcher.register_request()`
   - Creates oneshot channel for response
   - Generates unique `request_id`

3. **Request Execution**
   - `ResponseMatcher.execute_request()` forwards to `Executor`
   - Request sent via MPSC channel to worker threads

4. **Response Processing** 
   - Background task polls `executor.recv_response()`
   - Updates shared stats (RPS, latency, errors, retries)
   - Matches response by `request_id` to waiting oneshot sender

5. **Response Delivery**
   - Client awaits oneshot receiver
   - Gets final response or error

## Threading Model

- **Client**: Thread-safe, can be cloned/sent across threads
- **ResponseMatcher**: Single-threaded coordinator with background task
- **Executor**: Multi-threaded worker pool for HTTP requests
- **Stats**: Shared via `Arc<RwLock<Stats>>` for thread-safe access

## Key Benefits

- **Decoupled**: Client doesn't manage executor complexity
- **Thread-safe**: Client can be shared across async tasks
- **Centralized Stats**: Single source of truth for metrics
- **Rate Limiting**: Built-in support with adaptive dampening
- **Error Handling**: Automatic retry logic with exponential backoff
