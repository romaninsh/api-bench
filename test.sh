#!/bin/bash

set -e

echo "=== API Bench Test Suite ==="
echo

echo "Test 1: Basic functionality test"
echo "Server: 1 thread, 50 req/s limit | Client: 20 requests, expecting 10 req/s"
./test12.sh -n 1 -r 50 -- -n 20 -r 10
echo

echo "Test 2: High rate limit server test"
echo "Server: 2 threads, 1000 req/s limit | Client: 100 requests, expecting 100 req/s"
./test12.sh -n 2 -r 1000 -- -n 100 -r 100
echo

echo "Test 3: Low rate limit stress test"
echo "Server: 1 thread, 5 req/s limit | Client: 30 requests, expecting 10 req/s (will hit rate limit)"
./test12.sh -n 1 -r 5 -- -n 30 -r 10
echo

echo "Test 4: Slow server with patience"
echo "Server: 1 thread, 0.5s delay, 20 req/s limit | Client: 15 requests, expecting 5 req/s"
./test12.sh -n 1 -d 0.5 -r 20 -- -n 15 -r 5
echo

echo "Test 5: Continuous load test"
echo "Server: 4 threads, 100 req/s limit | Client: continuous for 8 seconds, expecting 25 req/s"
./test12.sh -n 4 -r 100 -- -t 8 -r 25
echo

echo "Test 6: Adaptive rate discovery"
echo "Server: 1 thread, 15 req/s limit | Client: continuous for 10 seconds, expecting 5 req/s (will adapt up)"
./test12.sh -n 1 -r 15 -- -t 10 -r 5
echo

echo "Test 7: No rate limit expectation"
echo "Server: 2 threads, 200 req/s limit | Client: 50 requests, no rate expectation"
./test12.sh -n 2 -r 200 -- -n 50
echo

echo "Test 8: Fast server, conservative client"
echo "Server: 8 threads, 500 req/s limit | Client: 25 requests, expecting 50 req/s"
./test12.sh -n 8 -r 500 -- -n 25 -r 50
echo

echo "Test 9: Maximum performance test"
echo "Server: 8 threads, no delay, 10000 req/s limit | Client: continuous for 10 seconds, no rate expectation"
./test12.sh -n 8 -d 0 -r 10000 -- -t 10
echo

echo "=== All tests completed successfully! ==="
