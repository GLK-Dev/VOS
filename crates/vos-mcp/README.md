# vos-mcp

Stateless stdio & Streamable HTTP **Model Context Protocol (MCP)** server crate for VOS (Velocity Orientation System, 3.0.0).

## Architecture

- [`src/lib.rs`](src/lib.rs) — newline-delimited JSON-RPC 2.0 loop (`serve_stdio`, `serve_reader_writer`, `handle_request`), supporting `initialize`, `notifications/initialized`, `ping`, `tools/list` (`--profile full|core`), `tools/call`, `resources/list`, `resources/read`, `prompts/list`, and `prompts/get`, exiting cleanly on EOF with zero background daemons.
- [`src/tools.rs`](src/tools.rs) — JSON Schema tool definitions and deterministic dispatchers into `vos-store`, `vos-indexer`, and `vos-core::compact` (`CompactContinue`, `CompactStatus`, `CompactWhy`, `CompactGraph`, `CompactSearchHit`).

## Exposed Tools

- `vos_list_projects`
- `vos_continue`
- `vos_status`
- `vos_search`
- `vos_show`
- `vos_why`
- `vos_graph`
- `vos_drift`
- `vos_index`
- `vos_session_start`
- `vos_session_stop`
- `vos_init`
- `vos_coverage`
- `vos_evolution`
- `vos_changed_since`
- `vos_related`
- `vos_snapshot`
- `vos_doctor`
- `vos_tags`
- `vos_tag`
- `vos_untag`
- `vos_archaeology`
- `vos_slice`
- `vos_symbols`
- `vos_fact`
- `vos_claim`
- `vos_release`
- `vos_handoff`
- `vos_recall`
- `vos_guard`
- `vos_affected_tests`
- `vos_preflight`
- `vos_pack`
- `vos_calibrate`
- `vos_constellation`
- `vos_roi`
- `vos_discover`
- `vos_repomap`
- `vos_friction`
- `vos_sync`
- `vos_callers`
- `vos_scip_import`

Launch via `vos mcp` (optionally with `--db <path>` or `VOS_DB`).