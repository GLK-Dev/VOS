<p align="center">
  <img src="website/assets/vos-logo.svg" alt="VOS Logo" width="84"/>
</p>
<h1 align="center">VOS — Velocity Orientation System</h1>
<p align="center">
  <a href="https://glk-dev.github.io/VOS/"><img src="https://img.shields.io/badge/Website-glk--dev.github.io%2FVOS-38bdf8?style=for-the-badge" alt="VOS Website"/></a>
  <a href="https://glk-dev.github.io/VOS/wiki.html"><img src="https://img.shields.io/badge/Docs-Interactive_Wiki-34d399?style=for-the-badge" alt="VOS Interactive Wiki"/></a>
  <a href="CHANGELOG.md"><img src="https://img.shields.io/badge/Release-v4.0.0-f59e0b?style=for-the-badge" alt="VOS v4.0.0"/></a>
  <a href="LICENSE.md"><img src="https://img.shields.io/badge/License-GUIL--1.0-8b9bb4?style=for-the-badge" alt="GUIL-1.0"/></a>
</p>
<p align="center">
  <strong>Official Website:</strong> <a href="https://glk-dev.github.io/VOS/">https://glk-dev.github.io/VOS/</a> &nbsp;|&nbsp;
  <strong>Wiki:</strong> <a href="https://glk-dev.github.io/VOS/wiki.html">https://glk-dev.github.io/VOS/wiki.html</a>
</p>
<p align="center">
  <a href="https://glk-dev.github.io/VOS/"><img src="website/assets/vos-banner.jpg" alt="VOS Constellation Banner" width="860"/></a>
</p>

VOS is a local-first **Project Memory System** built on SQLite + FTS5 + deterministic heuristics to help you recover project context, track evolution, detect drift, and decide what to do next.

See [CHANGELOG.md](CHANGELOG.md) for release notes, [SPEC.md](SPEC.md) for the technical specification, [ROADMAP.md](ROADMAP.md) for the v1.2–v4.0 innovation roadmap, [AGENTS.md](AGENTS.md) for engineering rules, and the workspace crates ([models.rs](crates/vos-core/src/models.rs), [lib.rs](crates/vos-store/src/lib.rs), [indexer](crates/vos-indexer/src/lib.rs), [vos-mcp](crates/vos-mcp/src/lib.rs), [main.rs](apps/vos-cli/src/main.rs)) for implementation details.

## Project Status

**Website & Interactive Wiki:** https://glk-dev.github.io/VOS/ ([Wiki](https://glk-dev.github.io/VOS/wiki.html))

**Version:** VOS 4.0.0 (main)

**Status:** Production Release (`v4.0.0` — Stateless MCP 2026-07-28, 46 MCP Tools over stdio & Streamable HTTP, Constellation HUD as an MCP App, frozen gold-suite proof harness with `no_relevant_memory` abstention, `vos init --agent` packs for Claude/Cursor/Copilot/Codex, Claude Code plugin export, VS Code extension, and serverless Team Sync with a Git merge driver and signed provenance; builds on v3.0 KV-cache context packs, PageRank RepoMap and `tree-sitter`/SCIP call graphs)

### Validation Summary

- `11` real projects indexed (`1470+` active objects, `2290+` deterministic relations)
- `128 / 128` workspace tests passing (+ opt-in `--features semantic` hybrid RRF suite) (`0` clippy warnings under `-D warnings`)
- `30 / 30` live sprint recovery scenarios passing (`~77ms` median CLI latency)
- `24 / 24` isolated multi-project session lifecycle checks passing (`active=0`)

### Search Benchmark (`tests/search_live.yaml`)

- Top-1: `100.0%` (`3/3`)
- Top-3: `100.0%` (`19/19`)
- Top-5: `97.8%` (`44/45`)
- Cross-Project Recall: `83.3%` (`5/6`)

### Current Focus

Collecting timed human Recovery Benchmark sessions (`scripts/sprint_session.ps1` + `scripts/analyze_recovery.ps1`) to evaluate `Recovery Difficulty`, `False Alarm` (`Hard -> Easy`), `Missed Difficulty` (`Easy -> Hard`), and per-signal utility (`Critical Risk`, `Hub Importance`, `Coverage Health`, `Ownership Hotspots`).

## Quick Start

```bash
# One-line binary install (macOS / Linux)
curl -fsSL https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.sh | sh

# One-line binary install (Windows PowerShell)
irm https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.ps1 | iex

# Or install locally from source (release build)
cargo install --path apps/vos-cli

# Register and idempotently index a project
vos init ./path/to/project --name my-app
vos init ./path/to/project --hooks
vos init ./path/to/project --agent claude,cursor,copilot,codex

# Distributable Claude Code plugin (MCP + hooks + skills), then in Claude Code:
#   /plugin marketplace add ./vos-plugin   and   /plugin install vos@vos
vos plugin export --out ./vos-plugin --project my-app
vos project create my-app ./path/to/project
vos project update my-app --path ./new/path --description "Core service"
vos project remove old-app
vos index ./path/to/project --project my-app
vos index --all
vos watch my-app --interval-ms 1500

# Context Recovery & Continuation
vos start my-app
vos start my-app --experimental
vos continue my-app
vos continue my-app --experimental
vos resume my-app

# Decision Support & Project Evolution
vos status my-app --experimental
vos status --all --experimental
vos evolution my-app --since 30d
vos drift my-app
vos drift --all
vos changed-since 2026-11-01 my-app

# Dependency Graph, Ownership & Coverage
vos pack my-app "implement feature" --budget 2000 --raw
vos roi my-app
vos repomap my-app --focus "auth"
vos friction add my-app --symptom "lock" --avoid "parallel DB write"
vos sync export my-app
vos callers my_symbol --project my-app
vos index --project my-app --scip index.scip.json
vos calibrate
vos ui --once
vos preflight my-app crates/core/src/lib.rs
vos affected-tests my-app crates/core/src/lib.rs
vos guard my-app --strict
vos graph my-app --experimental
vos graph my-app --target src/lib.rs --direction both
vos ownership my-app --days 14
vos coverage my-app --experimental
vos why src/lib.rs --project my-app --experimental

# Snapshots, Sessions & Scriptable JSON Output
vos snapshot my-app --label before-break
vos snapshot --all --label before-break
vos compare-snapshot 1 2
vos compare-snapshot --project my-app --live
vos session start my-app --note "Resume task"
vos session stop my-app --quality 5 --note "Next step"
vos session stop my-app --quality 4 --log docs/recovery_benchmark.md --first-command continue --helpful "Critical Risk"
vos session stats my-app
vos status my-app --experimental
vos status --all --experimental --json

# Search, Explainability & Quality Benchmarks
vos search "scheduler" --explain
vos search --tag auth --kind code --project my-app
vos search --since 7d --kind code --project my-app
vos tags --project my-app
vos tag src/lib.rs --project my-app core
vos untag src/lib.rs --project my-app core
vos related scheduler
vos explain "project context"
vos benchmark search --config tests/search_live.yaml --save --min-top5 90 --min-mrr 0.75
vos benchmark history
vos doctor
```

## AI Agent Integration (MCP & Compact JSON)

VOS provides both a stateless stdio **Model Context Protocol (MCP)** server (`vos mcp`, or `npx -y @glk-dev/vos-mcp`) and a zero-dependency **Streamable HTTP** MCP server (`vos mcp --http 127.0.0.1:4174 [--token <SECRET>]`) plus a global `--compact` flag for minimal-token CLI JSON (`vos ... --json --compact`). Errors under `--json` emit structured `{"error": "..."}` JSON to `stderr`.

### MCP Server Setup

**Claude Code / Claude Desktop / Gemini CLI / Antigravity** (`mcpServers`):

```json
{
  "mcpServers": {
    "vos": {
      "command": "vos",
      "args": ["mcp"]
    }
  }
}
```

**VS Code / GitHub Copilot Agent Mode** (`.vscode/mcp.json`):

```json
{
  "servers": {
    "vos": {
      "type": "stdio",
      "command": "vos",
      "args": ["mcp"]
    }
  }
}
```

**Streamable HTTP & `npx` Launchers:**

```bash
npx -y @glk-dev/vos-mcp --profile core
vos mcp --http 127.0.0.1:4174 --token "$VOS_MCP_TOKEN"
```

**Exposed MCP tools (46, or 8 via `--profile core` including `vos_discover`):** `vos_init`, `vos_list_projects`, `vos_continue`, `vos_status`, `vos_search`, `vos_show`, `vos_why`, `vos_pack`, `vos_calibrate`, `vos_constellation`, `vos_roi`, `vos_hud`, `vos_discover`, `vos_repomap`, `vos_friction`, `vos_ripple`, `vos_utility`, `vos_skills`, `vos_sync`, `vos_callers`, `vos_scip_import`, `vos_preflight`, `vos_affected_tests`, `vos_guard`, `vos_archaeology`, `vos_slice`, `vos_symbols`, `vos_fact`, `vos_claim`, `vos_release`, `vos_handoff`, `vos_recall`, `vos_graph`, `vos_drift`, `vos_coverage`, `vos_evolution`, `vos_changed_since`, `vos_related`, `vos_snapshot`, `vos_tags`, `vos_tag`, `vos_untag`, `vos_index`, `vos_session_start`, `vos_session_stop`, `vos_doctor`.

**MCP App (Constellation HUD):** `vos_hud` links to the `ui://vos/constellation` resource (`text/html;profile=mcp-app`, extension `io.modelcontextprotocol/ui`). Hosts that support MCP Apps (Claude, VS Code and others) render the project portfolio, token ROI by command and friction warnings inline, with a Refresh button. Other hosts receive the same data as JSON text. The HUD is a single self-contained HTML file with no network access.

### VS Code Extension

`editors/vscode` is a thin client over the `vos` CLI with no npm dependencies. The status bar shows the workspace project, the open work session, tokens saved and active friction warnings, all from a single `vos ide status <path> --json --compact` call. Hovering the first line of a file shows "why is this here" from `vos why`: area, tags and the top related files with reasons. Commands open related files, start or stop a work session, and launch the Constellation HUD. To install it from source:

```bash
cd editors/vscode && npm test            # unit tests for the formatting layer
npx @vscode/vsce package                  # builds vos-vscode-0.1.0.vsix
code --install-extension vos-vscode-0.1.0.vsix
```

### Team Sync (Git-portable, no server)

`.vos/memory.jsonl` carries a project's facts, friction warnings and handoffs through the normal Git workflow. Each line is one record keyed by kind and id. Concurrent edits merge deterministically: the newest `updated_at` wins, and on a tie an archived record beats a stale one, which beats an active one. Friction hit counts take the maximum. The merge is commutative, associative and idempotent, so the result does not depend on who merges first. Archiving acts as a tombstone, and an import never revives an archived record.

```bash
vos sync setup my-app          # once per clone: .gitattributes + local merge driver config
vos sync export my-app         # merge local memory into .vos/memory.jsonl (keeps records only in the file)
git add .vos .gitattributes && git commit -m "Update VOS memory"
git pull                       # concurrent edits of memory.jsonl merge without conflict markers
vos sync import my-app         # new and newer records land in the local database
```

Commit `.gitattributes` once. Each teammate runs `vos sync setup` after cloning, because the merge driver lives in the local Git config.

**Signed provenance.** Every exported record carries `prov: {signer, content_hash, sig?}`. The signer defaults to Git `user.email`, and `--signer` overrides it. With `--sign` (Git `user.signingkey` when `gpg.format=ssh`) or `--sign-key <path>`, records are signed with `ssh-keygen -Y sign -n vos`. Unchanged records keep their existing provenance. `vos sync verify my-app [--allowed-signers FILE]` recomputes every hash and checks signatures against a Git-style `allowed_signers` file. If any record is invalid, it exits non-zero.

### Compact CLI Mode

```bash
vos continue my-app --experimental --json --compact
vos status my-app --experimental --json --compact
vos search "scheduler" --project my-app --json --compact
vos why src/lib.rs --project my-app --experimental --json --compact
```
