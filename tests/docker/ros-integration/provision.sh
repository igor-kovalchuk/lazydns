#!/bin/bash
# Wait for RouterOS CHR to boot and provision for testing.
set -euo pipefail

ROS_URL="http://${ROS_ADDR}:${ROS_PORT}/rest"
AUTH="${ROS_USER}:${ROS_PASS}"
MAX_WAIT=120
INTERVAL=3

echo "=== Waiting for RouterOS CHR to boot (max ${MAX_WAIT}s) ==="

elapsed=0
while [ $elapsed -lt $MAX_WAIT ]; do
    if curl -sf -u "${AUTH}" "${ROS_URL}/system/resource" > /dev/null 2>&1; then
        echo "RouterOS is up after ${elapsed}s"
        break
    fi
    echo "  waiting... (${elapsed}s)"
    sleep $INTERVAL
    elapsed=$((elapsed + INTERVAL))
done

if [ $elapsed -ge $MAX_WAIT ]; then
    echo "FATAL: RouterOS did not boot within ${MAX_WAIT}s"
    exit 1
fi

# Show system info
echo "=== RouterOS System Info ==="
curl -sf -u "${AUTH}" "${ROS_URL}/system/resource" | jq '{version, "board-name", "cpu-count", "free-memory"}'

# Create test routing table
echo "=== Creating test routing table ==="
RESULT=$(curl -sf -o /dev/null -w "%{http_code}" -u "${AUTH}" \
    -X PUT "${ROS_URL}/routing/table" \
    -H "Content-Type: application/json" \
    -d '{"name":"test-lazydns","fib":"true"}' 2>/dev/null || true)

case "$RESULT" in
    "201"|"200")
        echo "  Created 'test-lazydns' routing table"
        ;;
    "400")
        echo "  Table 'test-lazydns' may already exist (OK)"
        ;;
    *)
        echo "  Warning: unexpected status $RESULT when creating table"
        ;;
esac

echo "=== Provisioning complete ==="
