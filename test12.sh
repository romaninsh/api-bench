#!/bin/bash

# Parse arguments - split on --
server_args=""
client_args=""
parsing_server=true

for arg in "$@"; do
    if [ "$arg" = "--" ]; then
        parsing_server=false
    elif $parsing_server; then
        server_args="$server_args $arg"
    else
        client_args="$client_args $arg"
    fi
done

# Start test1 server in background
echo "Starting server with args:$server_args"
cargo run --quiet --example test1 --$server_args &
SERVER_PID=$!

# Wait for server to start
sleep 1

# Run test2 client
echo "Running client with args:$client_args"
cargo run --quiet --example test2 --$client_args

# Sleep for 1 second
sleep 1

# Terminate server
echo "Terminating server (PID: $SERVER_PID)"
kill $SERVER_PID

# Exit
exit 0
