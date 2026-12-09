# ledger

A small append-only key-value ledger with token authentication.

- `src/auth` issues and verifies signed bearer tokens and tracks sessions.
- `src/storage` persists writes through a write-ahead log and compacts old segments.
- `src/api` exposes the HTTP routes.
- `src/config.rs` loads settings from `ledger.toml` and environment variables.
