# Architecture Design: RouterOS Routing Module

## Research Summary

### Existing Rust Crates for MikroTik

| Crate | Protocol | Status | Usable? |
|-------|----------|--------|---------|
| [mikrotik-rs](https://crates.io/crates/mikrotik-rs) | Socket API (port 8728) | Active, async/tokio | No — wrong protocol |
| [mikrotik_api](https://crates.io/crates/mikrotik_api) | Socket API (port 8728) | Low activity | No — wrong protocol |
| [mikrotik_lite](https://crates.io/crates/mikrotik_lite) | Socket API | Minimal | No — wrong protocol |
| [mikrotik](https://crates.io/crates/mikrotik) | REST API | Unknown maturity | Possibly — needs evaluation |

**Conclusion:** No production-ready Rust crate for RouterOS REST API exists. All mature crates use the socket API (port 8728). We should build our own REST client — it's simple HTTP + JSON over `reqwest`, which the project already depends on.

### RouterOS REST API for Routing

**Endpoints:**
- `GET /rest/ip/route` — list IPv4 static routes
- `PUT /rest/ip/route` — add IPv4 route (body: JSON)
- `PATCH /rest/ip/route/*ID` — update route by `.id`
- `DELETE /rest/ip/route/*ID` — remove route by `.id`
- `GET /rest/ipv6/route` — list IPv6 routes
- `PUT /rest/ipv6/route` — add IPv6 route
- `GET /rest/routing/table` — list routing tables
- `PUT /rest/routing/table` — add routing table
- `POST /rest/execute` — run arbitrary script (batch workaround, 60s timeout)

**Key properties returned by `/ip/route`:**
```json
{
  ".id": "*1A",
  "dst-address": "10.0.0.0/8",
  "gateway": "192.168.1.1",
  "routing-table": "main",
  "distance": "1",
  "scope": "30",
  "comment": "lazydns:managed",
  "disabled": "false",
  "dynamic": "false"
}
```

All values are strings. No native batch API — concurrent HTTP requests or `/rest/execute` with script.

### Existing Pattern in This Project

`ros_addrlist.rs` creates a fresh `reqwest::Client` per call. This module should improve on that with a shared pooled client.

---

## Architecture

### Type Hierarchy

```rust
/// RouterOS internal resource identifier (e.g., "*1A")
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResourceId(pub String);

/// A static route in RouterOS
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub id: Option<ResourceId>,
    pub dst_address: IpNet,
    pub gateway: Gateway,
    pub routing_table: String,       // default: "main"
    pub distance: u8,                // default: 1
    pub scope: Option<u8>,
    pub comment: Option<String>,
    pub disabled: bool,
}

/// Gateway target — sum type covering all RouterOS gateway forms
#[derive(Debug, Clone, PartialEq)]
pub enum Gateway {
    /// Next-hop IP address (most common)
    Address(IpAddr),
    /// Outgoing interface name
    Interface(String),
    /// IP via interface: "10.0.0.1%ether1" or "10.0.0.1@main"
    AddressWithHint { address: IpAddr, hint: String },
    /// Blackhole — silently drop
    Blackhole,
    /// Unreachable — return ICMP unreachable
    Unreachable,
    /// Prohibit — return ICMP prohibited
    Prohibit,
}

/// Routing table definition
#[derive(Debug, Clone, PartialEq)]
pub struct RoutingTable {
    pub id: Option<ResourceId>,
    pub name: String,
    pub fib: bool,                   // install to FIB (forwarding)
    pub comment: Option<String>,
}

/// Partial update — only set fields that are Some
#[derive(Debug, Clone, Default)]
pub struct RouteUpdate {
    pub gateway: Option<Gateway>,
    pub distance: Option<u8>,
    pub scope: Option<u8>,
    pub comment: Option<String>,
    pub disabled: Option<bool>,
    pub routing_table: Option<String>,
}

/// Filter for querying routes
#[derive(Debug, Clone, Default)]
pub struct RouteFilter {
    /// Match routes whose dst-address falls within this prefix
    pub within: Option<IpNet>,
    /// Exact dst-address match
    pub dst_address: Option<IpNet>,
    /// Filter by routing table name
    pub routing_table: Option<String>,
    /// Filter by gateway (string match)
    pub gateway: Option<String>,
    /// Filter by comment prefix (e.g., "lazydns:")
    pub comment_prefix: Option<String>,
    /// Only static routes (exclude dynamic/connected)
    pub static_only: bool,
}

/// A batch of route operations to apply
#[derive(Debug, Clone)]
pub enum RouteOp {
    Add(Route),
    Update(ResourceId, RouteUpdate),
    Remove(ResourceId),
}

/// Result of a batch operation
#[derive(Debug)]
pub struct BatchResult {
    pub succeeded: usize,
    pub failed: Vec<(RouteOp, RosError)>,
}
```

### Traits

```rust
/// Core route management trait.
///
/// Generic over the connection/client type to allow mocking.
#[async_trait]
pub trait RouteManager: Send + Sync {
    /// List routes matching the filter.
    async fn list(&self, filter: &RouteFilter) -> Result<Vec<Route>, RosError>;

    /// Get a single route by its ResourceId.
    async fn get(&self, id: &ResourceId) -> Result<Route, RosError>;

    /// Add a new static route. Returns the assigned ResourceId.
    async fn add(&self, route: &Route) -> Result<ResourceId, RosError>;

    /// Update an existing route (partial update).
    async fn update(&self, id: &ResourceId, patch: &RouteUpdate) -> Result<(), RosError>;

    /// Remove a route by ResourceId.
    async fn remove(&self, id: &ResourceId) -> Result<(), RosError>;

    /// Apply a batch of operations concurrently.
    /// Returns results for each operation (partial success is possible).
    async fn apply_batch(&self, ops: Vec<RouteOp>) -> BatchResult;
}

/// Routing table management.
#[async_trait]
pub trait TableManager: Send + Sync {
    async fn list_tables(&self) -> Result<Vec<RoutingTable>, RosError>;
    async fn add_table(&self, table: &RoutingTable) -> Result<(), RosError>;
    async fn remove_table(&self, id: &ResourceId) -> Result<(), RosError>;
}
```

### Error Type

```rust
#[derive(Debug, thiserror::Error)]
pub enum RosError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("RouterOS error {code}: {message}")]
    Api { code: u16, message: String, detail: Option<String> },

    #[error("authentication failed")]
    Unauthorized,

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("route already exists: {0}")]
    AlreadyExists(String),

    #[error("connection failed: {0}")]
    Connection(String),

    #[error("invalid response: {0}")]
    InvalidResponse(String),

    #[error("timeout after {0:?}")]
    Timeout(std::time::Duration),
}
```

### Client Implementation

```rust
/// RouterOS REST API client with connection pooling.
pub struct RosClient {
    http: reqwest::Client,           // shared, pooled
    base_url: String,                // "https://192.168.88.1"
    concurrency: usize,             // max concurrent requests for batch ops
}

impl RosClient {
    pub fn new(config: &RosConfig) -> Result<Self, RosError> {
        let http = reqwest::Client::builder()
            .danger_accept_invalid_certs(config.accept_invalid_certs)
            .timeout(config.timeout)
            .pool_max_idle_per_host(config.pool_size)
            .default_headers(/* basic auth header */)
            .build()?;
        // ...
    }
}

pub struct RosConfig {
    pub address: String,             // router IP or hostname
    pub port: u16,                   // default: 443
    pub username: String,
    pub password: String,
    pub use_tls: bool,               // default: true
    pub accept_invalid_certs: bool,  // default: true (routers use self-signed)
    pub timeout: Duration,           // default: 10s
    pub pool_size: usize,            // default: 4
    pub concurrency: usize,         // max concurrent batch requests, default: 8
}
```

### Batch Execution Strategy

RouterOS has no native batch API. Our `apply_batch` uses concurrent HTTP requests with bounded parallelism:

```
apply_batch(ops: Vec<RouteOp>) → BatchResult
    │
    ├─ Partition ops into: adds, updates, removes
    │
    ├─ Execute removes first (avoid conflicts)
    │  └─ futures::stream::iter(removes)
    │      .map(|op| async { self.remove(op.id) })
    │      .buffer_unordered(self.concurrency)
    │
    ├─ Execute updates next
    │  └─ same pattern
    │
    └─ Execute adds last
       └─ same pattern
```

Order: removes → updates → adds prevents conflicts when replacing routes (remove old, add new).

### CIDR/Prefix Filtering

RouterOS REST API supports basic field equality filters (`?dst-address=10.0.0.0/8`) but not prefix containment queries ("all routes within 10.0.0.0/8"). For `within` filtering:

1. Fetch all routes matching the table/comment filter (server-side)
2. Client-side filter using `IpNet::contains()` or `IpNet::is_supernet_of()`

```rust
fn matches_filter(route: &Route, filter: &RouteFilter) -> bool {
    if let Some(within) = &filter.within {
        if !within.contains(&route.dst_address) {
            return false;
        }
    }
    if let Some(prefix) = &filter.comment_prefix {
        if !route.comment.as_ref().is_some_and(|c| c.starts_with(prefix)) {
            return false;
        }
    }
    // ... other fields
    true
}
```

### Module Structure

```
src/ros/
├── mod.rs              # pub mod + re-exports
├── client.rs           # RosClient, RosConfig, HTTP plumbing
├── types.rs            # Route, Gateway, RoutingTable, RouteOp, ResourceId, RouteUpdate
├── error.rs            # RosError enum
├── route.rs            # impl RouteManager for RosClient
├── table.rs            # impl TableManager for RosClient
├── filter.rs           # RouteFilter, client-side matching
└── serde_helpers.rs    # RouterOS JSON ↔ Rust type conversions
                        # (all values are strings in RouterOS JSON)
```

### Serde: RouterOS JSON Quirks

RouterOS returns all values as strings, including booleans and numbers:
```json
{"disabled": "false", "distance": "1", ".id": "*1A"}
```

We need custom deserializers:
```rust
// Deserialize "true"/"false" strings as bool
fn bool_from_string<'de, D>(d: D) -> Result<bool, D::Error>
    where D: Deserializer<'de>
{
    let s: &str = Deserialize::deserialize(d)?;
    match s { "true" => Ok(true), "false" => Ok(false), _ => Err(...) }
}

// Deserialize numeric strings as u8
fn u8_from_string<'de, D>(d: D) -> Result<u8, D::Error> { ... }
```

### Feature Gating

Gate behind a `ros` feature flag to avoid adding weight for users who don't need it:

```toml
[features]
ros = []  # no extra deps — uses reqwest already in the project
```

### Integration with lazydns Plugin System

Future plugin (out of scope for this module, but designed for):
```yaml
plugins:
  - tag: ros_router
    type: ros_route
    args:
      server: "https://192.168.88.1"
      user: admin
      password: secret
      comment_prefix: "lazydns:"
      rules:
        - match: "qname *.vpn.example.com"
          table: vpn
          gateway: "10.0.0.1"
```

The plugin would use `RouteManager` to add/remove routes based on DNS query results. The module we're building now provides the `RouteManager` trait and `RosClient` implementation.

## Key Design Decisions

1. **Own REST client, not an existing crate** — no mature REST API crate exists; socket API crates use the wrong protocol. Our needs are narrow (routes + tables only), so a focused implementation is cleaner than a generic wrapper.

2. **Trait-based API** — `RouteManager` and `TableManager` traits enable mocking for tests and potential future backends (e.g., socket API, or other router vendors).

3. **`IpNet` for prefixes** — `ipnet` crate is already a dependency, handles both IPv4 and IPv6 prefixes uniformly.

4. **Concurrent batch via `buffer_unordered`** — no native batch API in RouterOS REST. Bounded concurrency avoids overwhelming the router CPU.

5. **String-based serde** — RouterOS JSON uses strings for everything. Custom deserializers handle the conversion cleanly.

6. **Comment-based ownership** — routes managed by lazydns are tagged with a comment prefix (e.g., `lazydns:`). This allows safe cleanup without touching manually-created routes.
