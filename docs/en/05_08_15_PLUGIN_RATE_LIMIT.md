# Rate Limit Plugin

`rate_limit` enforces per-client query limits within a time window to mitigate abuse.

## Args

- `max_queries` (int): maximum queries allowed per window (default 100).
- `window_secs` (int): window duration in seconds (default 60).
- `max_entries` (int): maximum number of tracked client IPs (default 100000). When exceeded, expired entries are cleaned up immediately. This prevents unbounded memory growth under high client diversity (e.g., DDoS with spoofed source IPs).

## Example

```yaml
plugins:
  - tag: rate_limiter
    type: rate_limit
    args:
      max_queries: 100
      window_secs: 60
      max_entries: 50000  # Cap tracked IPs at 50k
```

## Behavior

- Tracks request counts per client IP and rejects (sets response code) when limits are exceeded.
- Stores internal counters in an in-memory map and periodically cleans old entries.
- If the number of tracked IPs exceeds `max_entries`, an immediate cleanup is triggered after each new insertion.

## Audit Integration

When the `audit` feature is enabled and an audit plugin is active, this plugin will trigger a `rate_limit_exceeded` security event whenever a client's request is rejected.

## When to use

- Place early in the execution chain to protect resources from high-rate clients.
- Useful for public DNS servers or APIs to prevent abuse and ensure fair usage.
