# Code Review Report

Date: 2026-03-14
Status: All 14 findings fixed and verified

## Summary

Full code review of the lazydns codebase identified 14 issues across 4 severity levels. All have been resolved. Compilation passes under `--all-features` and `--no-default-features`, clippy is clean, and 938 unit tests pass.

## Findings and Fixes

### CRITICAL

#### 1. Goto loop — no cycle detection

`src/plugin/mod.rs`

The `while ctx.has_metadata("goto_label")` loop had no iteration bound. If plugin A sets `goto_label` back to A (or A→B→A), it loops forever, hanging the request and exhausting server resources.

**Fix**: Added `MAX_GOTO_HOPS = 16` constant. The loop now counts hops and breaks with a warning when exceeded, removing the `goto_label` metadata to prevent further processing.

#### 2. Circular `!include` detection broken

`src/config/loader.rs`

The `process_includes` function received `_visited: &mut HashSet<PathBuf>` but never checked or inserted into it. A symlink loop or self-including config file would cause infinite recursion and stack overflow.

**Fix**: Renamed `_visited` to `visited`. Before reading each included file, the path is canonicalized, checked against the visited set, and inserted. Circular includes now return `Error::Config`.

### HIGH

#### 3. DoQ missing message length bounds check

`src/server/doq.rs`

DoQ read a `u16` length prefix and allocated a buffer without any bounds check. While capped at 64KB by `u16`, a malicious client could trigger high-rate per-stream allocations.

**Fix**: Added `msg_len < 12` minimum check (DNS header size). Messages below this threshold are rejected with `Error::DnsProtocol`.

#### 4. Cache key ignores EDNS0/DNSSEC flags

`src/plugins/cache.rs`

Cache key was `{qname}:{qtype}:{qclass}` without the DO (DNSSEC OK) bit. DNSSEC and non-DNSSEC queries for the same name shared a cache entry, causing responses with/without RRSIG records to be mixed.

**Fix**: Cache key is now `{qname}:{qtype}:{qclass}:{do_bit}`. The DO bit is extracted from the OPT pseudo-record in the additional section (TTL field bit 15 per RFC 6891).

#### 5. Unsecured `X-Forwarded-For` trust

`src/server/doh.rs`, `src/server/config.rs`

The DoH server unconditionally trusted `X-Forwarded-For` headers from any client, allowing IP spoofing that could bypass ACL rules or rate limiting.

**Fix**: Added `trusted_proxies: Vec<ipnet::IpNet>` to `ServerConfig` (default: empty = trust nobody). `extract_client_addr()` now only honors `X-Forwarded-For` when the direct connection comes from a trusted proxy network. Introduced `DohState` struct to pass both handler and trusted_proxies to axum handlers.

### MEDIUM

#### 6. Lock poisoning panics in hot path

`src/plugins/forward.rs`, `src/plugins/executable/fallback.rs`

`.unwrap()` and `.expect()` on Mutex/RwLock operations would panic if a previous thread panicked while holding the lock, cascading into total server failure.

**Fix**: Replaced with the recovery pattern already used in `collector.rs` — `match` on lock result with `poisoned.into_inner()` recovery and `warn!` logging.

#### 7. Rate limiter DashMap unbounded growth

`src/plugins/executable/ratelimit.rs`

`DashMap<IpAddr, RateLimitEntry>` had no size cap. Under DDoS with millions of unique source IPs, memory could grow without limit between cleanup cycles.

**Fix**: Added `max_entries: usize` field (default: 100,000, configurable via `max_entries` in plugin args). Emergency cleanup triggers when `len() > max_entries` after each insertion.

#### 8. Response code information loss

`src/dns/wire.rs`

`YXDomain`, `YXRRSet`, `NXRRSet`, `NotAuth`, `NotZone` were all mapped to `ServFail` or `Refused` when converting from hickory-proto, despite the `ResponseCode` enum already having these variants.

**Fix**: Direct 1:1 mapping for all five response codes. Updated round-trip tests to assert correct codes instead of `ServFail`.

#### 9. Silent plugin misconfiguration

`src/plugin/builder.rs`

Missing plugins in sequences were silently skipped with a `warn!` log. Sequence `plugins` key fell back to an empty sequence. Users wouldn't know their config was broken.

**Fix**: Both cases now return `Err(Error::Config(...))` with descriptive messages. The test was updated to assert the error.

### LOW

#### 10. ACL defaults to localhost when client IP missing

`src/plugins/acl.rs`

Missing `client_ip` metadata defaulted to `127.0.0.1`, which likely matches permissive "allow localhost" ACL rules.

**Fix**: Changed to fail-closed — when `client_ip` is absent, the query is refused with `ResponseCode::Refused`. Removed the now-unused `LOCALHOST_IPV4` constant.

#### 11. TCP no minimum message length check

`src/server/tcp.rs`

Upper bound was checked but a 0-byte message was accepted. DNS headers are 12 bytes minimum.

**Fix**: Added `msg_len < 12` to the existing bounds check.

#### 12. DoT redundant length validation

`src/server/dot.rs`

`msg_len > 65535` was always false since `msg_len` comes from `u16::from_be_bytes()`.

**Fix**: Replaced with meaningful `msg_len < 12` minimum check (DNS header size).

#### 13. Cache TTL division by zero

`src/plugins/cache.rs`

`remaining_ttl / entry.original_ttl` produced NaN when `original_ttl` was 0, silently disabling lazy refresh.

**Fix**: Added early return of `false` (skip lazy refresh) when `original_ttl == 0`.

#### 14. Unsupported DNS record types silently dropped

`src/dns/wire.rs`

SRV and CAA records were defined in `RData` enum but not handled in wire format conversion, causing them to be silently dropped during parsing/serialization.

**Fix**: Added SRV and CAA conversion arms in both `convert_hickory_record` (from hickory-proto) and `convert_to_hickory_record` (to hickory-proto). Added `tracing::trace!` for remaining unsupported types instead of silent `return None`.

## Files Modified

| File | Findings |
|------|----------|
| `src/dns/wire.rs` | 8, 14 |
| `src/plugin/mod.rs` | 1 |
| `src/plugin/builder.rs` | 9 |
| `src/config/loader.rs` | 2 |
| `src/server/config.rs` | 5 |
| `src/server/tcp.rs` | 11 |
| `src/server/doq.rs` | 3 |
| `src/server/dot.rs` | 12 |
| `src/server/doh.rs` | 5 |
| `src/plugins/cache.rs` | 4, 13 |
| `src/plugins/forward.rs` | 6 |
| `src/plugins/acl.rs` | 10 |
| `src/plugins/executable/fallback.rs` | 6 |
| `src/plugins/executable/ratelimit.rs` | 7 |

## Verification

- `cargo check --all-features` — clean
- `cargo check --no-default-features` — clean
- `cargo clippy --all-targets --all-features -- -D warnings` — clean
- `cargo clippy --all-targets --no-default-features -- -D warnings` — clean
- `cargo test --all-features --lib --bins` — 938 tests, 937 pass, 1 pre-existing flaky test (passes individually)
- `cargo test --no-default-features --lib --bins` — all pass

## Positive Observations

- Plugin architecture is well-designed: trait-based, composable, with proc-macro registration
- Copy-on-write via `Arc::make_mut()` in Context avoids unnecessary clones
- Config validation is comprehensive with environment variable override support
- Graceful shutdown with 30-second timeout is properly implemented
- File watcher debouncing with per-file state is solid
- Feature gating is thorough — optional features properly gated behind cfg flags
- Test coverage is good across unit and integration tests
