# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

LazyDNS is a lightweight, fast DNS server/forwarder written in Rust (2024 edition), inspired by [mosdns](https://github.com/IrineSistiana/mosdns). It supports UDP/TCP/DoT/DoH/DoQ protocols with a plugin-based query processing pipeline.

## Build Commands

Uses [cargo-make](https://github.com/sagiegurari/cargo-make) (`cargo install cargo-make`). The legacy `Makefile` is kept for `make` compatibility but `Makefile.toml` is the source of truth.

```bash
cargo make build              # Debug build
cargo make release            # Optimized release build (LTO enabled)
cargo make minimal            # Minimal profile (panic=abort, opt-level=z)
cargo make lint               # Clippy with --all-features AND --no-default-features
cargo make fmt                # cargo fmt --all
cargo make check              # lint + fmt (dependency graph: lint → fmt)
cargo make test               # All tests (unit + integration)
cargo make cov                # Code coverage via cargo llvm-cov
cargo make doc                # Generate docs for lazydns package
cargo make webui              # Build WebUI assets (skips if webui/dist exists)
cargo make --list-all-steps   # List all available tasks
```

## Testing

Unit tests run with both `--all-features` and `--no-default-features`. Integration tests require `--test-threads=1`:

```bash
cargo test --all-features --lib --bins
cargo test --no-default-features --lib --bins
cargo test --test integration_cache -- --test-threads=1
cargo test --test integration_ratelimit -- --test-threads=1
cargo test --test integration_tls_doh_dot -- --test-threads=1
cargo test --test integration_doq -- --test-threads=1
cargo test --test integration_ipset_nftset -- --test-threads=1
cargo test --test integration_save_hook -- --test-threads=1
cargo test --test integration_test -- --test-threads=1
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

## Web UI

The web UI is a Svelte app in `webui/`. Build it before compiling with `web-embed`:

```bash
cd webui && npm ci && npm run build   # outputs to webui/dist/
```

The `web-embed` feature uses `rust-embed` to compile `webui/dist/` into the binary. The `build.rs` script only warns about missing `webui/dist` when `web-embed` is enabled.

Web UI is configured via a top-level `web:` section in config YAML (not a plugin):

```yaml
web:
  enabled: true
  listen: "0.0.0.0:8002"
```

## Cross-Compilation

```bash
make build-for PLATFORM=linux/amd64
make build-for PLATFORM=linux/arm64
make build-for PLATFORM=linux/arm/v7
make local PLATFORM=linux/arm/v7  # Build + Docker image
```

## RouterOS Container Images

```bash
cargo make routeros           # both arm64 + amd64 (all features + embedded web UI)
cargo make routeros-arm64     # RB5009
cargo make routeros-amd64     # CHR
```

See `routeros/README.md` for deployment guide.

## Docker Integration Tests

```bash
cargo make test-docker   # 3-container test: CoreDNS upstream + lazydns + dig test runner
```
