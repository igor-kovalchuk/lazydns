# Task: Docker-Based Integration Testing

## Objective

Build a Docker Compose integration test environment that validates lazydns end-to-end with real DNS traffic flowing through a controlled network of containers: an upstream DNS authority, the lazydns forwarder under test, and a test runner that issues queries and asserts on responses.

## Motivation

Existing integration tests (`tests/integration_*.rs`) run in-process with mock handlers or loopback sockets. They validate individual features but don't exercise the full stack: config loading → server startup → upstream forwarding → response caching → client delivery. A Docker-based test catches issues that unit/integration tests miss:
- Binary startup and config parsing in a real container
- DNS wire format correctness across network boundaries
- Cache behavior with real TTLs and timing
- TCP fallback, connection reuse
- Rate limiting under concurrent load
- Multi-upstream failover when one upstream is unreachable
- Correct behavior of the distroless RouterOS image

## Architecture

```
┌──────────────────────────────────────────────────────┐
│ Docker network: lazydns-test                         │
│                                                      │
│  ┌──────────┐     ┌──────────┐     ┌──────────────┐  │
│  │ upstream  │◄────│ lazydns  │◄────│ test-runner  │  │
│  │ (CoreDNS) │     │ (SUT)    │     │ (dig/drill)  │  │
│  │ :1053     │     │ :53      │     │              │  │
│  └──────────┘     └──────────┘     └──────────────┘  │
│                                                      │
│  ┌──────────────┐  (optional, for failover tests)    │
│  │ upstream-bad │                                    │
│  │ (blackhole)  │                                    │
│  └──────────────┘                                    │
└──────────────────────────────────────────────────────┘
```

### Components

1. **upstream** — CoreDNS container serving a static test zone (`test.lazydns.`) with known records (A, AAAA, CNAME, MX, TXT, SRV, SOA, NXDOMAIN). Fully deterministic — same query always returns same answer.

2. **lazydns** — the system under test, built from the project source. Configured to forward to `upstream:1053`. Cache enabled with small TTL for testability.

3. **test-runner** — Alpine-based container with `dig` and a shell test script. Runs test cases sequentially, asserts on `dig` output (response code, answer section, flags). Exits 0 on success, non-zero on failure.

4. **upstream-bad** (optional) — a container that accepts connections but never responds, for testing upstream timeout and failover behavior.

## Test Cases

### Basic Resolution
- Query A record → correct IP returned
- Query AAAA record → correct IPv6 returned
- Query CNAME → chain followed, final IP returned
- Query MX → preference and exchange returned
- Query TXT → text data returned
- Query SRV → priority, weight, port, target returned
- Query SOA → all SOA fields correct
- Query PTR → reverse lookup works

### Error Handling
- Query non-existent name → NXDOMAIN
- Query non-existent type for existing name → NOERROR with empty answer
- Upstream unreachable → SERVFAIL (or failover to second upstream)

### Cache
- First query → response with upstream TTL
- Second identical query → response from cache (faster, or verify via lazydns logs/metrics)
- Wait for TTL expiry → next query hits upstream again

### Transport
- UDP query → works
- TCP query (`dig +tcp`) → works
- Large response that triggers TC bit → TCP retry works

### Concurrency & Rate Limiting
- 10 concurrent queries for different domains → all resolve
- Rapid queries from same source → rate limiter triggers after threshold

### Configuration
- lazydns starts successfully with the test config
- lazydns serves on both UDP and TCP port 53
- Container health check passes

## Deliverables

```
tests/docker/
├── docker-compose.yml        # Orchestrates all containers
├── run.sh                    # Entry point: compose up → run tests → compose down
├── upstream/
│   ├── Corefile              # CoreDNS configuration
│   └── test.lazydns.zone     # Static test zone file
├── lazydns/
│   └── config.yaml           # lazydns config for test environment
└── runner/
    ├── Dockerfile            # Alpine + dig + test script
    └── tests.sh              # Test cases with assertions
```

### Makefile Target
- `make test-docker` — runs the full Docker integration test suite

## Constraints

- Tests must be fully deterministic — no external DNS dependency
- Tests must be idempotent — can run repeatedly without side effects
- Total test runtime target: < 30 seconds (excluding image build)
- Must work with Docker Desktop on macOS and Docker Engine on Linux
- Test output should be clear: each test case prints PASS/FAIL with details on failure
- Exit code 0 = all tests pass, non-zero = at least one failure

## Out of Scope
- DoT/DoH/DoQ server testing (requires TLS certificate setup in Docker)
- Performance benchmarking (separate concern)
- Web UI testing
- RouterOS-specific container testing (requires RouterOS hardware)
