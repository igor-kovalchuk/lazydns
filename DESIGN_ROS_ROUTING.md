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

/// Structured comment tag for route ownership and synchronization.
///
/// Encoded in the route's comment field as: `lazydns:<scope>:<key>`
///
/// Examples:
///   "lazydns:vpn-split:netflix.com"        — route created by vpn-split rule for netflix.com
///   "lazydns:geo-routing:AS13335"          — route for Cloudflare's AS
///   "lazydns:vpn-split:10.0.0.0/8"        — static CIDR route from a rule
///
/// The tag serves as the identity for sync: two routes with the same
/// (scope, key, dst_address) are considered the same logical route.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RouteTag {
    /// Namespace/rule that owns this route (e.g., "vpn-split", "geo-routing")
    pub scope: String,
    /// Domain, ASN, CIDR, or other identifier that caused this route
    pub key: String,
}

impl RouteTag {
    pub fn new(scope: impl Into<String>, key: impl Into<String>) -> Self {
        Self { scope: scope.into(), key: key.into() }
    }

    /// Encode to RouterOS comment string: "lazydns:<scope>:<key>"
    pub fn to_comment(&self) -> String {
        format!("lazydns:{}:{}", self.scope, self.key)
    }

    /// Parse from RouterOS comment string. Returns None if not a lazydns tag.
    pub fn from_comment(comment: &str) -> Option<Self> {
        let rest = comment.strip_prefix("lazydns:")?;
        let (scope, key) = rest.split_once(':')?;
        Some(Self { scope: scope.to_string(), key: key.to_string() })
    }

    /// Check if a comment belongs to a given scope (pattern match).
    /// Supports exact match ("vpn-split") and glob ("vpn-*").
    pub fn matches_scope(comment: &str, scope_pattern: &str) -> bool {
        let Some(tag) = Self::from_comment(comment) else { return false };
        if scope_pattern.ends_with('*') {
            tag.scope.starts_with(scope_pattern.trim_end_matches('*'))
        } else {
            tag.scope == scope_pattern
        }
    }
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
    /// Filter by comment prefix (e.g., "lazydns:" or "lazydns:vpn-split:")
    pub comment_prefix: Option<String>,
    /// Filter by scope pattern (e.g., "vpn-split" or "vpn-*")
    pub scope_pattern: Option<String>,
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

    #[error("operation rejected: routing table \"{0}\" is protected")]
    ProtectedTable(String),
}

impl RosError {
    /// Whether this error is transient and the request should be retried.
    pub fn is_transient(&self) -> bool {
        match self {
            RosError::Http(e) => {
                e.is_timeout() || e.is_connect()
                    || e.status().is_some_and(|s| s.is_server_error())
            }
            RosError::Timeout(_) | RosError::Connection(_) => true,
            _ => false,
        }
    }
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
    pub retries: u32,               // max retry attempts for transient errors, default: 2
    pub retry_backoff: Duration,    // initial backoff between retries, default: 100ms
                                     // doubles each attempt: 100ms → 200ms → 400ms
    pub protected_tables: Vec<String>, // tables that must never be mutated, default: ["main"]
                                     // see "Main Table Protection" section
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

### Retry & Backoff

Individual HTTP requests (used directly and within batch ops) retry on transient failures:

- **Retryable**: HTTP 5xx, connection reset, timeout
- **Not retryable**: HTTP 4xx (client error — bad request, not found, unauthorized)
- **Strategy**: exponential backoff — `retry_backoff * 2^attempt` (default: 100ms → 200ms → 400ms)
- **Max attempts**: `config.retries` (default: 2 retries = 3 total attempts)

```rust
async fn request_with_retry<T>(&self, f: impl Fn() -> Future<Output = Result<T, RosError>>) -> Result<T, RosError> {
    let mut last_err = None;
    for attempt in 0..=self.config.retries {
        if attempt > 0 {
            let delay = self.config.retry_backoff * 2u32.pow(attempt - 1);
            tokio::time::sleep(delay).await;
        }
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) if e.is_transient() => { last_err = Some(e); }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap())
}
```

`BatchResult` tracks retries per operation for observability:

```rust
#[derive(Debug)]
pub struct BatchResult {
    pub succeeded: usize,
    pub failed: Vec<(RouteOp, RosError)>,
    pub total_retries: usize,          // sum of retries across all ops
}
```

### Main Table Protection

**Problem:** A misconfigured rule or bug in the sync engine could inject routes into the `main`
routing table, potentially blackholing traffic or creating routing loops on the router. The `main`
table carries the router's default gateway and critical infrastructure routes — corrupting it
can make the router (and everything behind it) unreachable.

**Solution:** A `protected_tables` config field (default: `["main"]`) that makes it impossible
for the client to add, update, or remove routes in the listed tables. This is enforced at the
`RosClient` level — before any HTTP request is made — so it cannot be bypassed by calling
trait methods directly.

```rust
impl RosClient {
    /// Returns Err(ProtectedTable) if the operation targets a protected table.
    fn check_table_protection(&self, table: &str) -> Result<(), RosError> {
        if self.config.protected_tables.iter().any(|t| t == table) {
            return Err(RosError::ProtectedTable(table.to_string()));
        }
        Ok(())
    }
}
```

**Enforcement points** — every mutation path checks before executing:

| Operation | Check |
|-----------|-------|
| `add(route)` | `check_table_protection(&route.routing_table)` |
| `update(id, patch)` | If `patch.routing_table` is `Some(t)`, check `t`. Also fetch the existing route's table and check it (prevent updating a route that's already in a protected table). |
| `remove(id)` | Fetch the route first, check its `routing_table` |
| `apply_batch(ops)` | Check each op; reject the entire batch if any op targets a protected table (fail-fast, not partial) |
| `SyncPlan::into_ops()` | Reconciler validates desired routes' tables before generating ops |

**Batch behavior:** If any operation in a batch targets a protected table, the entire batch is
rejected with `RosError::ProtectedTable`. This is intentional — partial application of a sync
plan would leave the router in an inconsistent state. Fix the config, not the batch.

**Config examples:**

```yaml
# Default — protect main table (recommended for all deployments)
ros:
  protected_tables: ["main"]

# Protect multiple tables
ros:
  protected_tables: ["main", "production"]

# Explicitly allow main table mutations (dangerous — use only if you know what you're doing)
ros:
  protected_tables: []
```

**Read operations are not restricted** — `list()` and `get()` work on all tables, including
protected ones. Protection only applies to mutations (add/update/remove). This allows monitoring
and auditing routes in any table.

**Logging:** Every rejected operation logs at `warn!` level with the table name and operation
type, so misconfigurations are immediately visible.

### Filtering: Server-Side vs Client-Side

RouterOS REST API supports exact field equality filters (`?dst-address=10.0.0.0/8`) but **not** glob, prefix, or containment queries. This means:

- `?comment=lazydns:vpn-split:netflix.com` — works (exact match)
- `?comment=lazydns:vpn-split:*` — **does NOT work** (no glob support)
- Prefix containment ("all routes within 10.0.0.0/8") — not supported server-side

**Strategy: fetch broadly, filter client-side.** For lazydns-managed routes:

1. Fetch all static routes from the router (`GET /rest/ip/route`)
2. Use `?.proplist=.id,dst-address,gateway,routing-table,distance,scope,comment,disabled,dynamic` to reduce payload
3. Apply all `RouteFilter` predicates client-side

This is acceptable because even 10K routes produce ~2MB of JSON, parseable in < 5s.

**Early validation task:** During initial CHR integration, test whether RouterOS supports any prefix/regex filtering in query params. If it does, use server-side filtering to reduce payload for large route tables. Until validated, assume client-side only.

#### RouteFilter Field Semantics

`comment_prefix` and `scope_pattern` overlap intentionally — they operate at different abstraction levels:

- **`comment_prefix`**: raw string prefix match on the comment field. Use for broad filtering (e.g., `"lazydns:"` matches all lazydns routes). This is the filter that _could_ be pushed server-side if RouterOS supports it.
- **`scope_pattern`**: parses the comment as a `RouteTag`, then matches the scope component with glob support (e.g., `"vpn-*"` matches `"vpn-split"`, `"vpn-us"`). Implies `comment_prefix: "lazydns:"` — only meaningful for lazydns-tagged routes.
- When both are set, both must match. Setting `scope_pattern` without `comment_prefix` automatically restricts to `lazydns:`-prefixed comments.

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
    if let Some(pattern) = &filter.scope_pattern {
        if !route.comment.as_ref().is_some_and(|c| RouteTag::matches_scope(c, pattern)) {
            return false;
        }
    }
    if filter.static_only {
        // Exclude dynamic/connected routes (RouterOS marks these with "dynamic": "true")
        // This check uses a `dynamic` field not shown in Route — see serde_helpers.rs
    }
    // ... other fields (dst_address exact, routing_table, gateway)
    true
}
```

### Module Structure

```
src/ros/
├── mod.rs              # pub mod + re-exports
├── client.rs           # RosClient, RosConfig, HTTP plumbing, retry logic
├── types.rs            # Route, Gateway, RoutingTable, RouteOp, ResourceId,
│                       #   RouteUpdate, BatchResult (core domain types only)
├── tag.rs              # RouteTag — structured comment encoding/parsing/matching
├── error.rs            # RosError enum (incl. is_transient() for retry decisions)
├── route.rs            # impl RouteManager for RosClient
├── table.rs            # impl TableManager for RosClient
├── filter.rs           # RouteFilter, client-side matching (matches_filter)
├── sync.rs             # DesiredRoute, SyncPlan, Reconciler — sync-specific types
│                       #   live here, not in types.rs (they depend on RouteTag + Route)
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

### Route Synchronization

The sync layer reconciles the desired state (from lazydns rules) against the actual state (on the router). The comment tag is the primary key for matching.

#### Sync Types

```rust
/// Desired route state — what lazydns wants on the router.
/// No ResourceId (we don't know the router's internal ID until we fetch).
#[derive(Debug, Clone)]
pub struct DesiredRoute {
    pub dst_address: IpNet,
    pub gateway: Gateway,
    pub routing_table: String,
    pub distance: u8,
    pub tag: RouteTag,
}

/// Computed sync plan — the diff between desired and actual.
#[derive(Debug)]
pub struct SyncPlan {
    /// Routes to add (exist in desired but not on router)
    pub to_add: Vec<DesiredRoute>,
    /// Routes to update (exist on both but differ in gateway/distance/table)
    pub to_update: Vec<(ResourceId, RouteUpdate)>,
    /// Routes to remove (exist on router but not in desired set)
    pub to_remove: Vec<ResourceId>,
    /// Routes already in sync (no action needed)
    pub unchanged: usize,
}

impl SyncPlan {
    /// Convert the plan into a batch of RouteOps for apply_batch().
    pub fn into_ops(self) -> Vec<RouteOp> { /* ... */ }

    /// True if no changes are needed.
    pub fn is_empty(&self) -> bool {
        self.to_add.is_empty() && self.to_update.is_empty() && self.to_remove.is_empty()
    }
}
```

#### Reconciler

```rust
/// Computes the diff between desired routes and actual routes on the router.
///
/// Matching logic:
/// - Two routes are "the same" if they share (tag.scope, tag.key, dst_address)
/// - If gateway, distance, or table differ → update
/// - Desired routes without a match on the router → add
/// - Router routes (within the scope) without a match in desired → remove
pub struct Reconciler;

impl Reconciler {
    /// Compute a sync plan for a given scope.
    ///
    /// # Arguments
    /// - `desired`: the routes lazydns wants on the router
    /// - `actual`: routes currently on the router (fetched with scope filter)
    pub fn plan(desired: &[DesiredRoute], actual: &[Route]) -> SyncPlan {
        // 1. Index actual routes by (scope, key, dst_address)
        // 2. For each desired route, find match in actual:
        //    - Found + same gateway/distance → unchanged
        //    - Found + different → to_update
        //    - Not found → to_add
        // 3. Actual routes with no match in desired → to_remove
    }
}
```

#### Sync Flow

```
┌──────────────┐
│ lazydns rule  │ resolves DNS, produces desired routes
│ (plugin)      │ e.g., "*.netflix.com → table:streaming gw:10.0.0.1"
└──────┬───────┘
       │ Vec<DesiredRoute>
       ▼
┌──────────────┐
│ Reconciler   │ compares desired vs actual
│              │
│ actual = RouteManager::list(         ◄── fetch from router
│   filter: { scope: "streaming" }     │   GET /rest/ip/route?comment=lazydns:streaming:*
│ )                                    │
│                                      │
│ plan = Reconciler::plan(desired, actual)
└──────┬───────┘
       │ SyncPlan
       ▼
┌──────────────┐
│ RouteManager │ applies the diff
│ ::apply_batch│ removes → updates → adds
└──────────────┘
```

#### Identity & Conflict Resolution

Routes are identified by the tuple `(scope, key, dst_address)`:

```
Comment: "lazydns:vpn-split:netflix.com"   dst: 23.246.0.0/18   gw: 10.0.0.1
Comment: "lazydns:vpn-split:netflix.com"   dst: 198.38.96.0/19  gw: 10.0.0.1
Comment: "lazydns:vpn-split:youtube.com"   dst: 216.58.0.0/16   gw: 10.0.0.1
```

One domain (key) can produce multiple routes (different dst_address). The scope groups all routes from one lazydns rule. Fetching all routes for a scope: `list(filter: { scope_pattern: "vpn-split" })` returns only lazydns-managed routes for that rule.

#### Pattern-Based Fetch

The `RouteManager::list` method supports scope-pattern filtering:

```rust
// Fetch all routes owned by the "vpn-split" rule
let routes = client.list(&RouteFilter {
    scope_pattern: Some("vpn-split".into()),
    ..Default::default()
}).await?;

// Fetch all lazydns-managed routes (any scope)
let all = client.list(&RouteFilter {
    comment_prefix: Some("lazydns:".into()),
    ..Default::default()
}).await?;

// Fetch routes for a specific domain within a scope
let netflix = client.list(&RouteFilter {
    comment_prefix: Some("lazydns:vpn-split:netflix.com".into()),
    ..Default::default()
}).await?;

// Fetch all routes within a CIDR, owned by any lazydns rule
let subnet = client.list(&RouteFilter {
    within: Some("10.0.0.0/8".parse().unwrap()),
    comment_prefix: Some("lazydns:".into()),
    ..Default::default()
}).await?;
```

Server-side filter: `GET /rest/ip/route` with `?comment=lazydns:vpn-split:*` (if RouterOS supports glob — otherwise fetch all `lazydns:*` and filter client-side).

### Feature Gating

Gate behind a `ros` feature flag to avoid adding weight for users who don't need it:

```toml
[features]
ros = ["dep:reqwest"]  # explicitly depend on reqwest for REST API client
```

**Note:** `reqwest` is used elsewhere (e.g., `doh`, `admin`), but those features may be disabled.
The `ros` feature must explicitly pull in `reqwest` so that `--no-default-features --features ros`
compiles. Use `dep:reqwest` syntax (Rust 1.60+) to avoid a `reqwest` feature flag name collision
if reqwest is already an optional dependency.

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

### Integration Testing with Real RouterOS CHR

MikroTik distributes CHR (Cloud Hosted Router) images for free. The [EvilFreelancer/docker-routeros](https://github.com/EvilFreelancer/docker-routeros) project runs CHR inside QEMU within a Docker container — this lets us spin up a real RouterOS instance in our docker-compose test pipeline.

#### Test Architecture

```
┌──────────────────────────────────────────────────────────────────┐
│ Docker network: ros-test                                         │
│                                                                  │
│  ┌───────────────┐                    ┌───────────────────────┐  │
│  │ routeros-chr  │◄── REST API ───────│ test-runner           │  │
│  │ (QEMU in      │    :80/rest/       │ (Rust integration     │  │
│  │  Docker)       │                    │  tests or shell+curl) │  │
│  │               │                    │                       │  │
│  │ RouterOS v7   │                    │ 1. wait for boot      │  │
│  │ :80 (www)     │                    │ 2. provision via REST │  │
│  │ :22 (ssh)     │                    │ 3. CRUD route tests   │  │
│  │ :8728 (api)   │                    │ 4. batch tests        │  │
│  └───────────────┘                    │ 5. sync/reconcile     │  │
│                                       └───────────────────────┘  │
└──────────────────────────────────────────────────────────────────┘
```

#### CHR Container Setup

```yaml
# tests/docker/ros-integration/docker-compose.yml
services:
  routeros:
    image: evilfreelancer/docker-routeros:7.18
    cap_add:
      - NET_ADMIN
    devices:
      - /dev/net/tun
    ports:
      - "8080:80"      # HTTP (REST API)
      - "8443:443"     # HTTPS (REST API, self-signed cert — for TLS tests)
      - "2222:22"      # SSH
    networks:
      ros-test:
        ipv4_address: 172.21.0.10
    environment:
      - ROUTEROS_DHCP_DNS=8.8.8.8

  test-runner:
    build:
      context: .
    depends_on:
      - routeros
    networks:
      ros-test:
        ipv4_address: 172.21.0.20
    environment:
      - ROS_ADDR=172.21.0.10
      - ROS_USER=admin
      - ROS_PASS=

networks:
  ros-test:
    driver: bridge
    ipam:
      config:
        - subnet: 172.21.0.0/24
```

#### Boot & Provisioning Sequence

CHR takes 30-60 seconds to boot. The test runner must:

1. **Wait for boot** — poll `GET http://routeros:80/rest/system/resource` until it returns 200 (or SSH port opens). Timeout after 90 seconds.

2. **Enable HTTP REST API** — CHR has `www` service enabled by default on port 80 (no TLS). For testing, HTTP is sufficient (no certificate setup needed). If www is disabled, provision via SSH:
   ```
   /ip/service/set www disabled=no
   ```

3. **Set password** (if needed) — default CHR has `admin` with no password. REST API works with basic auth `admin:` (empty password).

4. **Create test routing table**:
   ```
   PUT /rest/routing/table {"name":"test-lazydns","fib":"true"}
   ```

5. **Run test suite** against the REST API.

6. **Cleanup** — `docker compose down` destroys the VM.

#### Test Cases (against real RouterOS)

**Functional (CRUD & sync):**
```
test_ros_connectivity          — GET /rest/system/resource returns 200
test_ros_list_routes           — GET /rest/ip/route returns array
test_ros_add_route             — PUT /rest/ip/route adds static route
test_ros_get_route_by_id       — GET /rest/ip/route/*ID returns route
test_ros_update_route          — PATCH /rest/ip/route/*ID changes gateway
test_ros_delete_route          — DELETE /rest/ip/route/*ID removes route
test_ros_add_route_with_tag    — PUT with comment "lazydns:test:example.com"
test_ros_filter_by_comment     — GET with ?comment filter returns tagged routes
test_ros_batch_add_100_routes  — 100 concurrent PUTs, verify all created
test_ros_batch_remove_all      — DELETE all tagged routes, verify clean
test_ros_add_routing_table     — PUT /rest/routing/table creates custom table
test_ros_route_in_custom_table — add route with routing-table=test-lazydns
test_ros_sync_add_new          — reconcile desired vs empty → all added
test_ros_sync_remove_stale     — reconcile empty desired vs actual → all removed
test_ros_sync_update_gateway   — reconcile changed gateway → updated
test_ros_sync_idempotent       — reconcile same state twice → no changes
test_ros_ipv6_route            — PUT /rest/ipv6/route with IPv6 prefix
test_ros_tls_self_signed       — enable HTTPS on CHR, connect with accept_invalid_certs=true
test_ros_tls_reject_invalid    — connect with accept_invalid_certs=false, expect error
test_ros_filter_server_side    — test ?comment=exact query param, validate behavior
test_ros_retry_on_timeout      — set timeout=1ms, verify retry then fail with Timeout
test_ros_error_duplicate       — add same route twice, expect AlreadyExists
test_ros_error_invalid_gw      — add route with invalid gateway, expect Api error
test_ros_error_not_found       — DELETE non-existent *ID, expect NotFound
test_ros_protect_main_add      — add route to "main" table, expect ProtectedTable error
test_ros_protect_main_remove   — remove route from "main" table, expect ProtectedTable error
test_ros_protect_main_update   — update route in "main" table, expect ProtectedTable error
test_ros_protect_main_move_to  — update route moving it INTO "main", expect ProtectedTable
test_ros_protect_batch_reject  — batch with one "main" op fails entire batch
test_ros_protect_sync_reject   — sync plan targeting "main" table rejected before apply
test_ros_protect_read_allowed  — list/get routes in "main" table succeeds (reads not blocked)
test_ros_protect_custom_table  — add protected_tables=["main","prod"], both blocked
test_ros_protect_disabled      — protected_tables=[], mutations to "main" succeed
```

**Performance (10K routes):**
```
test_ros_perf_add_10k          — add 10,000 routes in batches, measure wall time
test_ros_perf_list_10k         — list all 10K routes, measure response time + parse time
test_ros_perf_filter_10k       — filter 10K routes by comment prefix, measure time
test_ros_perf_sync_10k_noop    — reconcile 10K desired = 10K actual → 0 changes, measure time
test_ros_perf_sync_10k_delta   — change 100 of 10K routes, reconcile, measure diff+apply time
test_ros_perf_remove_10k       — batch delete all 10K routes, measure wall time
```

The performance tests use 10,000 routes in the `10.0.0.0/8` space with unique /32 destinations
(10.0.0.1 through 10.0.39.16), all tagged `lazydns:perf-test:<index>`.

**Performance targets (CHR QEMU, concurrency=16):**

| Operation | 10K routes | Target |
|-----------|-----------|--------|
| Batch add | 10,000 PUTs | < 60s |
| Full list + parse | 1 GET, ~2MB JSON | < 5s |
| Filter by comment | 1 GET + client parse | < 5s |
| Sync (no-op) | list + reconcile | < 10s |
| Sync (1% delta) | list + reconcile + 100 ops | < 15s |
| Batch remove | 10,000 DELETEs | < 60s |

These targets assume QEMU without KVM. With KVM (CI), expect 2-3x faster.
Tests report actual timings and warn (not fail) if targets are exceeded —
router CPU/QEMU overhead varies across environments.

#### cargo-make Integration

```toml
# Makefile.toml additions

[tasks.test-ros]
description = "Integration tests against real RouterOS CHR (requires Docker)"
script = '''
docker compose -f tests/docker/ros-integration/docker-compose.yml up \
    --build --abort-on-container-exit --exit-code-from test-runner
docker compose -f tests/docker/ros-integration/docker-compose.yml down -v
'''

[tasks.test-ros-up]
description = "Start RouterOS CHR for manual testing"
script = '''
docker compose -f tests/docker/ros-integration/docker-compose.yml up -d routeros
echo "RouterOS booting... REST API at http://localhost:8080/rest/"
echo "SSH: ssh -p 2222 admin@localhost"
'''

[tasks.test-ros-down]
description = "Stop RouterOS CHR"
script = "docker compose -f tests/docker/ros-integration/docker-compose.yml down -v"
```

#### Performance Considerations

- CHR boot: ~45 seconds (QEMU without KVM on macOS). In Linux CI with KVM: ~15 seconds.
- REST API latency: ~5-20ms per request over local Docker network.
- Batch of 100 routes: ~2-5 seconds with concurrency=16.
- Batch of 10K routes: ~60 seconds with concurrency=16 (QEMU, no KVM).
- Total functional test suite: < 120 seconds including boot.
- Total with performance tests: < 300 seconds including boot.
- Performance tests report timings but use warn-not-fail thresholds (env-dependent).

#### CI Gating

Not all CI environments support nested virtualization (QEMU in Docker). Gate CHR tests:

- **GitHub Actions**: works on `ubuntu-latest` with `--privileged` flag (KVM available).
- **macOS**: works but slower (QEMU without KVM).
- **Feature flag**: `cargo make test-ros` is a separate target, not part of `cargo make test`. Run in CI only when `ros` module changes.

#### Files

```
tests/docker/ros-integration/
├── docker-compose.yml          # CHR + test runner
├── provision.sh                # Wait for boot, enable REST, create test table
├── run-tests.sh                # Execute test cases via curl or Rust binary
└── Dockerfile                  # Test runner (Alpine + curl + jq, or Rust test binary)
```

## Key Design Decisions

1. **Own REST client, not an existing crate** — no mature REST API crate exists; socket API crates use the wrong protocol. Our needs are narrow (routes + tables only), so a focused implementation is cleaner than a generic wrapper.

2. **Trait-based API** — `RouteManager` and `TableManager` traits enable mocking for tests and potential future backends (e.g., socket API, or other router vendors).

3. **`IpNet` for prefixes** — `ipnet` crate is already a dependency, handles both IPv4 and IPv6 prefixes uniformly.

4. **Concurrent batch via `buffer_unordered`** — no native batch API in RouterOS REST. Bounded concurrency avoids overwhelming the router CPU.

5. **String-based serde** — RouterOS JSON uses strings for everything. Custom deserializers handle the conversion cleanly.

6. **Structured comment tags** — routes are tagged with `lazydns:<scope>:<key>` in the comment field. The `(scope, key, dst_address)` tuple is the unique identity for sync. Scope groups routes by rule, key identifies the trigger (domain, ASN, etc.). This enables pattern-based fetch (`scope_pattern: "vpn-*"`) and safe reconciliation without touching manually-created routes.

7. **Reconciler as pure function** — `Reconciler::plan()` takes desired + actual and returns a `SyncPlan` with no side effects. The caller decides whether to apply it. This makes sync logic testable without any HTTP/router interaction.

8. **One domain → many routes** — a single DNS domain (key) can resolve to multiple IPs, producing multiple routes with the same tag but different `dst_address`. The sync layer handles this correctly by using the full `(scope, key, dst_address)` tuple as identity.

9. **Main table protection by default** — `protected_tables: ["main"]` prevents any mutation to the main routing table. This is a defensive measure: a bug in sync logic or a misconfigured rule could inject routes that blackhole traffic or create loops. The protection is enforced at the client level before HTTP requests, applies to all mutation paths (add/update/remove/batch/sync), and fails the entire batch if any op targets a protected table. Can be explicitly disabled with `protected_tables: []` for users who need it.
