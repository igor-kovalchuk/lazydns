# Task: RouterOS v7 Routing Provisioning Module

## Objective

Design and implement a Rust module for provisioning MikroTik RouterOS v7 routing tables and routes via the RouterOS REST API. This module will serve as the foundation for a future lazydns plugin that provisions routers based on DNS responses and policy rules.

## Scope

**In scope:**
- RouterOS REST API client with authentication and connection pooling
- CRUD operations on static routes (`/ip/route`, `/ipv6/route`)
- CRUD operations on routing tables (`/routing/table`)
- Batch operations: apply multiple route changes concurrently (add/update/remove)
- Structured comment tags (`lazydns:<scope>:<key>`) for route ownership and identification
- Fetch routes by scope pattern, comment prefix, or CIDR containment
- Reconciliation engine: diff desired state vs actual state, produce a sync plan
- Type-safe route representation with algebraic types (sum types for gateways, route operations)
- Designed for performance: concurrent requests, connection reuse, minimal allocations

**Out of scope (future work):**
- Address lists (`/ip/firewall/address-list`) — existing `ros_addrlist` plugin handles this
- DNS-to-route policy engine (will be a separate lazydns plugin consuming this module)
- Firewall rules, NAT, or other RouterOS resources
- RouterOS API-over-socket (port 8728) — REST only

## RouterOS REST API

RouterOS v7 exposes a REST API at `https://<router>/rest/`:
- **Auth**: HTTP Basic or API token
- **Endpoints**: mirror CLI paths — `/rest/ip/route`, `/rest/ipv6/route`, `/rest/routing/table`
- **Methods**: GET (list/print), PUT (add), PATCH (set/update by `.id`), DELETE (remove by `.id`)
- **Body**: JSON
- **Filtering**: query parameters (e.g., `?.proplist=dst-address,gateway`, `?dst-address=10.0.0.0/8`)
- **Responses**: JSON arrays (GET) or objects (PUT/PATCH), `.id` field identifies each resource

## Design Requirements

### Types

```
Route
├── dst_address: IpNet          (destination prefix, IPv4 or IPv6)
├── gateway: Gateway            (sum type: IP address | interface | blackhole | unreachable)
├── routing_table: Option<str>  (default: "main")
├── distance: Option<u8>        (administrative distance)
├── scope: Option<u8>
├── comment: Option<str>        (used for tagging lazydns-managed routes)
├── disabled: bool
└── id: Option<RouteId>         (RouterOS internal `.id`, present for existing routes)

Gateway = Address(IpAddr) | Interface(String) | Blackhole | Unreachable

RouteOp = Add(Route) | Update(RouteId, RouteUpdate) | Remove(RouteId)

RouteBatch = Vec<RouteOp>

RouteFilter
├── dst_prefix: Option<IpNet>   (match by prefix/supernet)
├── table: Option<str>
├── gateway: Option<str>
├── comment_pattern: Option<str> (e.g., "lazydns:*")
└── disabled: Option<bool>
```

### Traits

```rust
#[async_trait]
trait RouteManager {
    async fn list(&self, filter: &RouteFilter) -> Result<Vec<Route>>;
    async fn get(&self, id: &RouteId) -> Result<Route>;
    async fn add(&self, route: &Route) -> Result<RouteId>;
    async fn update(&self, id: &RouteId, patch: &RouteUpdate) -> Result<()>;
    async fn remove(&self, id: &RouteId) -> Result<()>;
    async fn apply(&self, batch: RouteBatch) -> Result<BatchResult>;
}

#[async_trait]
trait TableManager {
    async fn list_tables(&self) -> Result<Vec<RoutingTable>>;
    async fn add_table(&self, table: &RoutingTable) -> Result<()>;
    async fn remove_table(&self, name: &str) -> Result<()>;
}
```

### Performance

- `reqwest::Client` with connection pooling (reuse TCP/TLS connections to router)
- Batch operations execute route adds/removes concurrently via `futures::join_all`
- Minimize serde allocations: use `#[serde(skip_serializing_if = "Option::is_none")]`
- Response streaming for large route tables (RouterOS can have thousands of routes)
- Rate limiting to avoid overwhelming router CPU

### Error Handling

- RouterOS returns HTTP 400 with JSON error body for invalid requests
- Map RouterOS-specific errors to typed enum variants
- Batch operations return per-operation results (partial success possible)

## Module Location

`src/ros/` as a new top-level module (not inside plugins — this is infrastructure):
```
src/ros/
├── mod.rs          # Module root, re-exports
├── client.rs       # REST API client (auth, HTTP, connection pool)
├── types.rs        # Route, Gateway, RoutingTable, RouteOp, etc.
├── route.rs        # RouteManager implementation
├── table.rs        # TableManager implementation
├── error.rs        # ROS-specific error types
└── filter.rs       # RouteFilter, CIDR matching logic
```

## Verification

### Unit Tests
- Mock HTTP responses with RouterOS JSON format (string-typed values)
- RouteTag parsing/encoding/matching
- RouteFilter client-side CIDR matching
- Reconciler::plan() with various desired/actual combinations
- Serde roundtrip for all types

### Integration Tests with Real RouterOS CHR
MikroTik CHR runs for free in QEMU. Use [EvilFreelancer/docker-routeros](https://github.com/EvilFreelancer/docker-routeros) to run CHR inside Docker.

```bash
cargo make test-ros          # Full: boot CHR → provision → test → teardown
cargo make test-ros-up       # Start CHR for manual testing (REST at :8080)
cargo make test-ros-down     # Stop CHR
```

Test cases against real RouterOS:
- CRUD: add/get/update/delete single route via REST API
- Tagged routes: add with `lazydns:test:*` comment, filter by pattern
- Batch: add 100 routes concurrently, verify all created, batch delete
- Custom routing tables: create table, add route to it
- Sync: reconcile desired vs actual (add/update/remove/idempotent)
- IPv6: add and list IPv6 routes
- Error handling: duplicate route, invalid gateway, non-existent ID

### Performance Tests (10K routes)
- Add 10,000 routes in batches with concurrency=16
- List and parse all 10K routes
- Filter 10K routes by comment pattern
- Reconcile 10K desired vs 10K actual (no-op sync)
- Reconcile 1% delta (100 changes out of 10K)
- Batch delete all 10K routes
- Report timings, warn (not fail) if targets exceeded

CHR boot time: ~45s (QEMU). Functional tests: < 120s. With perf tests: < 300s.
Separate from `cargo make test` — runs only when `ros` module changes or explicitly invoked.
