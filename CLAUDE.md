# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

LazyDNS is a lightweight, fast DNS server/forwarder written in Rust (2024 edition), inspired by [mosdns](https://github.com/IrineSistiana/mosdns). It supports UDP/TCP/DoT/DoH/DoQ protocols with a plugin-based query processing pipeline.

## Build System

Uses [cargo-make](https://github.com/sagiegurari/cargo-make) as the build orchestrator. All tasks are defined in `Makefile.toml` with proper dependency graphs, conditions, and descriptions. A legacy `Makefile` is kept for basic `make` compatibility.

**Install:** `cargo install cargo-make`

### Common Tasks

```bash
cargo make build                # Debug build
cargo make release              # Optimized release build (LTO enabled)
cargo make minimal              # Size-optimized build (panic=abort, opt-level=z)
cargo make check                # lint + fmt (runs both as dependencies)
cargo make test                 # All tests: unit (all-features + no-default-features) + integration
cargo make cov                  # Code coverage via cargo llvm-cov
cargo make doc                  # Generate rustdoc
cargo make --list-all-steps     # List all available tasks with descriptions
```

### WebUI

```bash
cargo make webui                # Build Svelte frontend (skips if webui/dist/ exists)
cargo make webui-clean          # Remove webui/dist/ and node_modules/
```

The `web-embed` feature uses `rust-embed` to compile `webui/dist/` into the binary. `build.rs` only warns about missing `webui/dist` when `web-embed` is enabled. Web UI is configured via a top-level `web:` section in config YAML (not a plugin):

```yaml
web:
  enabled: true
  listen: "0.0.0.0:8002"
```

### Cross-Compilation & RouterOS

```bash
cargo make cross-arm64          # aarch64-unknown-linux-musl (depends on webui)
cargo make cross-amd64          # x86_64-unknown-linux-musl (depends on webui)
cargo make routeros             # Both RouterOS images (depends on cross-*)
cargo make routeros-arm64       # RB5009 image only
cargo make routeros-amd64       # CHR image only
```

### Docker Integration Tests

```bash
cargo make test-docker          # Build binary → compose up → run tests → cleanup
```

Three containers on isolated network: CoreDNS upstream (static zone), lazydns (SUT), Alpine test runner (dig assertions). 14 test cases.

### Task Dependency Graph

```
webui → cross-arm64 → routeros-arm64 ─┐
                                       ├→ routeros
webui → cross-amd64 → routeros-amd64 ─┘

lint ─┐
      ├→ check
fmt  ─┘

test-unit ────────┐
                  ├→ test
test-integration ─┘

test-docker-build → test-docker-run → test-docker-cleanup
```

### Legacy Make Targets

The `Makefile` wraps `scripts/cross_build.sh` for platforms not covered by cargo-make:

```bash
make build-for PLATFORM=linux/arm/v7 EXTRA='--features full'
make build-all          # linux/amd64 + linux/arm/v7 + linux/arm64
make local              # Build + Docker image via Dockerfile.local.scratch
```

## Testing

Unit tests run with both `--all-features` and `--no-default-features`. Integration tests require `--test-threads=1`:

```bash
cargo make test-unit            # Both feature sets
cargo make test-integration     # All integration_* tests sequentially
cargo make test                 # Both of the above
cargo make test-docker          # Docker E2E tests (requires Docker)
```

## Feature Flags

- **default**: `log-ansi`
- **full**: all features enabled (audit, cron, log-ansi, log-file, dot, doh, doq, admin, metrics, web-embed)
- Protocol features: `dot` (DoT/TLS), `doh` (DoH/HTTPS), `doq` (DoQ/QUIC)
- Service features: `admin` (HTTP admin API), `metrics` (Prometheus), `web`/`web-embed` (WebUI with real-time streaming)
- Utility features: `audit` (timestamped logging), `cron` (scheduled tasks), `log-file` (file logging)

Code must compile cleanly under both `--all-features` and `--no-default-features`.

## Workspace Structure

- **`lazydns`** (root) — main binary and library
- **`lazydns-macros`** — procedural macros for plugin registration (`#[RegisterPlugin]`, `#[RegisterExecPlugin]`, `#[ShutdownPlugin]`)

## Architecture

### Module Layout (`src/`)

- **`dns/`** — DNS protocol: message parsing/serialization, record types, wire format (built on `hickory-proto`)
- **`server/`** — Server implementations: UDP, TCP, DoT, DoH, DoQ, admin API
- **`plugin/`** — Plugin system core: `Plugin` trait, `Context`, `Executor`, `Registry`, `PluginBuilder`, `PluginHandler`
- **`plugins/`** — Plugin implementations (see below)
- **`config/`** — YAML config loading, validation, hot reload (via `notify`)
- **`metrics/`** — Prometheus metrics collection (feature-gated)
- **`web/`** — WebUI REST API + WebSocket streaming (feature-gated)
- **`utils/`** — Shared utilities

### Plugin System

The core abstraction is the `Plugin` trait (`src/plugin/traits.rs`):

```rust
#[async_trait]
pub trait Plugin: Send + Sync + Debug + Any + 'static {
    async fn execute(&self, ctx: &mut Context) -> Result<()>;
    fn name(&self) -> &str;
    fn tag(&self) -> Option<&str>;
    fn should_execute(&self, ctx: &Context) -> bool;
    fn priority(&self) -> i32;
}
```

**Request flow**: Server → `PluginHandler` → `Registry` → `Executor` runs plugin chain → `Context` accumulates response. Goto chains are capped at 16 hops (`MAX_GOTO_HOPS`).

**Plugin categories**:
- **Data/Matcher** (`plugins/dataset/`, `plugins/`): `hosts`, `domain_set`, `ip_set`, `geoip`, `geosite`, `acl`
- **Processing**: `forward` (upstream queries), `cache` (LRU + stale-serving), `cron` (scheduled ops)
- **Executable** (`plugins/executable/`, ~21 plugins): `arbitrary`, `black_hole`, `ratelimit`, `redirect`, `ecs`, `ttl`, `reverse_lookup`, `ipset`, `nftset`, etc.
- **Flow control** (`plugins/flow/`): `sequence`, `goto`, `jump`, `accept`, `reject`, `return`, `prefer_ipv4`, `prefer_ipv6`

Plugins are registered via proc macros from `lazydns-macros` and built from YAML config via `PluginBuilder`/`PluginFactory`.

### Key Types

- **`Message`** (`dns/message.rs`): DNS message with questions, answers, authorities, additionals
- **`Context`** (`plugin/context.rs`): Per-request state carrying request message, optional response, and metadata
- **`RequestHandler`** trait (`server/`): Server-to-plugin bridge
- **`Config`** (`config/types.rs`): Top-level config with servers, plugins, and log settings
- **`ServerConfig`** (`server/config.rs`): Per-server settings including `trusted_proxies` for DoH X-Forwarded-For validation

### Conventions

- **Lock poisoning**: Use `match lock() { Ok(guard) => ..., Err(poisoned) => { warn!(...); poisoned.into_inner() } }` — never `.unwrap()` or `.expect()` on Mutex/RwLock in production code (see `collector.rs` for reference pattern)
- **Wire format**: SRV, CAA, A, AAAA, CNAME, MX, NS, PTR, TXT, SOA are fully supported in `dns/wire.rs`. Other record types are logged at trace level and skipped. To add a new record type, add conversion arms in both `convert_hickory_record` and `convert_to_hickory_record`
- **Cache keys**: Include the DNSSEC DO bit from the OPT pseudo-record — format is `{qname}:{qtype}:{qclass}:{do_bit}`
- **Config includes**: Circular `!include` directives are detected via canonicalized path tracking
