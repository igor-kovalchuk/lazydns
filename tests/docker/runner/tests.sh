#!/usr/bin/env bash
#
# Integration test suite for lazydns running in Docker.
# Queries lazydns via dig and asserts on responses.
#
set -uo pipefail

DNS="${LAZYDNS_ADDR:-172.20.0.20}"
PASS=0
FAIL=0
ERRORS=""

# ── Helpers ──────────────────────────────────────────────────────────

pass() {
    PASS=$((PASS + 1))
    echo "  PASS: $1"
}

fail() {
    FAIL=$((FAIL + 1))
    ERRORS="${ERRORS}\n  FAIL: $1 — $2"
    echo "  FAIL: $1 — $2"
}

# Run dig and capture output. Args: query_name [type] [extra_flags...]
run_dig() {
    local name="$1"
    local type="${2:-A}"
    shift 2 2>/dev/null || shift 1 2>/dev/null || true
    dig "@${DNS}" -p 53 "${name}" "${type}" +noall +answer +comments +tries=1 +time=5 "$@" 2>&1
}

# Run dig and return just the status line
run_dig_status() {
    local name="$1"
    local type="${2:-A}"
    shift 2 2>/dev/null || shift 1 2>/dev/null || true
    dig "@${DNS}" -p 53 "${name}" "${type}" +tries=1 +time=5 "$@" 2>&1 | grep -E "status:"
}

# Assert dig answer section contains a string
assert_answer_contains() {
    local test_name="$1"
    local query_name="$2"
    local query_type="$3"
    local expected="$4"
    shift 4
    local output
    output=$(run_dig "$query_name" "$query_type" "$@")
    if echo "$output" | grep -q "$expected"; then
        pass "$test_name"
    else
        fail "$test_name" "expected '$expected' in answer, got: $(echo "$output" | grep -v '^;')"
    fi
}

# Assert dig returns a specific response status
assert_status() {
    local test_name="$1"
    local query_name="$2"
    local query_type="$3"
    local expected_status="$4"
    shift 4
    local output
    output=$(run_dig_status "$query_name" "$query_type" "$@")
    if echo "$output" | grep -qi "$expected_status"; then
        pass "$test_name"
    else
        fail "$test_name" "expected status $expected_status, got: $output"
    fi
}

# ── Wait for lazydns to be ready ─────────────────────────────────────

echo "Waiting for lazydns at ${DNS}:53..."
for i in $(seq 1 30); do
    result=$(dig "@${DNS}" -p 53 basic.test.lazydns A +short +time=1 +tries=1 2>/dev/null)
    if [ -n "$result" ]; then
        echo "lazydns is ready (attempt $i, got: $result)"
        break
    fi
    if [ "$i" -eq 30 ]; then
        echo "FATAL: lazydns not reachable after 30 attempts"
        exit 1
    fi
    sleep 1
done

# Small settle delay
sleep 1

# ── Test Suite ───────────────────────────────────────────────────────

echo ""
echo "=== Basic Resolution ==="

assert_answer_contains \
    "A record" \
    "basic.test.lazydns" A \
    "93.184.216.34"

assert_answer_contains \
    "AAAA record" \
    "ipv6.test.lazydns" AAAA \
    "2001:db8::1"

assert_answer_contains \
    "CNAME following" \
    "alias.test.lazydns" A \
    "93.184.216.34"

assert_answer_contains \
    "MX record" \
    "test.lazydns" MX \
    "mail.test.lazydns"

assert_answer_contains \
    "TXT record" \
    "txt.test.lazydns" TXT \
    "v=spf1"

assert_answer_contains \
    "SRV record" \
    "_sip._tcp.test.lazydns" SRV \
    "5060"

assert_answer_contains \
    "SOA record" \
    "test.lazydns" SOA \
    "ns1.test.lazydns"

echo ""
echo "=== Multiple Records ==="

# Check that multiple A records are returned
multi_output=$(run_dig "multi.test.lazydns" A)
multi_count=$(echo "$multi_output" | grep -c "IN.*A")
if [ "$multi_count" -ge 2 ]; then
    pass "Multiple A records (got $multi_count)"
else
    fail "Multiple A records" "expected >= 2 records, got $multi_count"
fi

many_output=$(run_dig "many.test.lazydns" A)
many_count=$(echo "$many_output" | grep -c "IN.*A")
if [ "$many_count" -ge 5 ]; then
    pass "Large response - 5 A records (got $many_count)"
else
    fail "Large response" "expected >= 5 records, got $many_count"
fi

echo ""
echo "=== Error Handling ==="

assert_status \
    "NXDOMAIN for non-existent name" \
    "nonexistent.test.lazydns" A \
    "NXDOMAIN"

assert_status \
    "NOERROR for existing name wrong type" \
    "basic.test.lazydns" AAAA \
    "NOERROR"

echo ""
echo "=== Transport ==="

assert_answer_contains \
    "TCP query" \
    "basic.test.lazydns" A \
    "93.184.216.34" \
    "+tcp"

echo ""
echo "=== Cache ==="

# First query - populates cache
run_dig "basic.test.lazydns" A >/dev/null

# Second query - should also succeed (from cache)
assert_answer_contains \
    "Cache hit (second query)" \
    "basic.test.lazydns" A \
    "93.184.216.34"

echo ""
echo "=== Concurrency ==="

# Fire 5 queries in parallel for different names
pids=""
tmpdir=$(mktemp -d)
for name in basic ipv6 multi many txt; do
    (dig "@${DNS}" -p 53 "${name}.test.lazydns" A +short +time=10 +tries=2 > "$tmpdir/$name.out" 2>&1) &
    pids="$pids $!"
done
for pid in $pids; do
    wait "$pid" || true
done
concurrent_results=0
for name in basic ipv6 multi many txt; do
    if [ -s "$tmpdir/$name.out" ]; then
        concurrent_results=$((concurrent_results + 1))
    fi
done
rm -rf "$tmpdir"
if [ "$concurrent_results" -ge 3 ]; then
    pass "Concurrent queries ($concurrent_results/5 succeeded)"
else
    fail "Concurrent queries" "only $concurrent_results/5 returned results"
fi

# ── Summary ──────────────────────────────────────────────────────────

echo ""
echo "════════════════════════════════════════"
echo "  Results: $PASS passed, $FAIL failed"
echo "════════════════════════════════════════"

if [ "$FAIL" -gt 0 ]; then
    echo -e "\nFailures:$ERRORS"
    echo ""
    exit 1
fi

echo ""
exit 0
