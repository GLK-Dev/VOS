# Changelog

All notable changes to **VOS (Velocity Orientation System)** are documented in this file.

## [Unreleased]

## [4.0.0] - 2026-12-09

VOS 4.0 "Everywhere" collects phases A to E of [MODERNIZATION_PLAN.md](MODERNIZATION_PLAN.md): stateless MCP 2026-07-28, the gold-suite proof harness, precision memory with abstention, structural incremental indexing, and agent, IDE and serverless team-sync integrations. The MCP server now exposes 46 tools.

Phase A (`v3.1`) MCP 2026-07-28 dual-generation protocol support:

- **Stateless MCP 2026-07-28 (`crates/vos-mcp/src/protocol.rs`):** Per-request negotiation from `params._meta` (`io.modelcontextprotocol/protocolVersion`), mandatory `server/discover`, `resultType: "complete"` plus `_meta` server identity on every stateless result, and `ttlMs`/`cacheScope` cache hints on `server/discover`, `tools/list`, `prompts/list`, `resources/list`, `resources/read`, and `resources/templates/list`.
- **Legacy handshake clients keep working:** `initialize` (`2024-11-05` … `2025-11-25`) and `ping` are still served with unchanged result shapes. `initialize` never negotiates a stateless revision, and under 2026-07-28 it returns `-32601`.
- **New error semantics:** `-32022` UnsupportedProtocolVersion (with the supported list), `-32020` HeaderMismatch, and `-32602` for missing projects in `resources/read`.
- **Streamable HTTP routing headers:** `Mcp-Method`, `Mcp-Name`, and `MCP-Protocol-Version` are validated against the body (`400` on mismatch). CORS allows `traceparent`/`tracestate`/`baggage`, and `GET /mcp` advertises `supportedVersions`.
- **`resources/templates/list`** exposes the `vos://project/{name}/{view}` template.
- **Conformance tests:** stateless and legacy generation suites, an HTTP header-validation test, and a deterministic `tools/list` snapshot (`crates/vos-mcp/tests/snapshots/tools_list_full.txt`).

Phase B (`v3.2`) benchmark hygiene:

- **Hermetic benchmark corpus scope (`SearchBenchmarkSuite`, `load_benchmark_suite`, `run_search_benchmark_suite`):** A benchmark YAML can now be a mapping with `projects: [...]` and `cases: [...]`. Unscoped queries then rank only hits from the listed projects, so registering unrelated repositories in the live database cannot shift the metrics. The legacy plain-list format still loads unchanged.
- **Root cause of the live MRR drop (0.699 < 0.75 gate):** It was not a ranking regression. Repositories registered after the live suite was written (for example `ARCHITECTURE.md` from three other projects) took the top-5 slots. With the scope applied, the live suite scores MRR 0.763, Top-1 3/3, Top-3 19/19, Top-5 43/45. Two genuine misses remain (`clippy`, `active area`).
- **Sprint #17 (`tortor`)** now asserts that coverage telemetry is present instead of a fixed `Documentation Health: Low`, because the live repository gained documentation and now honestly reports `Partial`.

Phase B (`v3.2`) proof harness:

- **New `crates/vos-bench` crate:** Retrieval metrics (MRR, F1@k, recall@k, budgeted context yield), a lexical term-overlap baseline, and a paired-comparison engine. The engine reports the mean delta, a paired bootstrap confidence interval (seeded, so it is reproducible), win/tie/loss counts and an `improvement` / `regression` / `inconclusive` verdict.
- **Dataset adapters:** VibeMemBench, ContextBench and Agent Retrieval Bench task files, plus native JSONL. They accept JSONL, JSON arrays, or objects with a records array, and field names can be overridden (`--id-field`, `--query-field`, `--gold-field`, `--repo-field`).
- **External agent runner:** VOS makes no LLM calls. `vos benchmark run` gives every task to a user-supplied agent command twice, with memory ON and with memory OFF, using the same agent, seed and token budget. Available placeholders: `{task_id}`, `{seed}`, `{budget}`, `{memory}`, `{prompt_file}`. Both arms are saved as `on.jsonl` / `off.jsonl`.
- **CLI:** `vos benchmark gold`, `vos benchmark retrieval`, `vos benchmark run` and `vos benchmark paired` (all support `--json`). The CLI only parses and prints; the logic lives in `vos_bench::driver`.
- **Frozen gold-context suite (`bench/gold/`):** 15 hand-labelled queries over two small corpora (Rust and Python), gated in CI by `cargo test -p vos-bench --test gold_ci`. Measured on 2026-12-09: VOS MRR 0.789 / F1@5 0.376. **Negative result:** the lexical baseline scores higher (MRR 0.933 / F1@5 0.396). In 5 of 15 queries VOS ranks overview docs above the implementing file.
- **CI workflow (`.github/workflows/ci.yml`):** clippy and tests on Ubuntu and Windows, plus a gold-suite regression job.
- **Results page (`website/results.html`, EN/RU):** gold, live, recovery-calibration and agent-outcome sections. Every number comes with its reproduction command, negative results included. It states plainly that no paired ON/OFF agent-outcome runs have been published yet.

Search ranking (symbol-aware scoring, `crates/vos-store/src/search.rs`):

- **Defining code outranks overview docs on specific queries:** A Code candidate whose indexed symbols match the query (`srgb_to_linear` → `srgb`, `linear`) gets +5 per matching term, capped at +15. The boost applies only to specific queries (four or more content terms) or to identifier-shaped queries (`_` or `::`), so short concept queries such as `database` keep ranking their documentation first.
- **Identifier-aware term matching:** Title, path and symbol tokens are split on snake_case, camelCase and path separators. Partial matches use a conservative stem rule (plural or common prefix of five or more characters), function words are ignored, and terms shorter than three characters no longer match inside longer title words.
- **Measured on 2026-12-09:** The gold suite went from VOS MRR 0.789 to **1.000** (lexical baseline 0.933). All 15 queries now rank the implementing file first, and the CI threshold `min_mrr` was raised from 0.75 to 0.95. F1@5 is unchanged at 0.376 (baseline 0.396), because VOS always fills five slots while most cases have one or two gold files. The live suite moved from MRR 0.763 to 0.778, with Top-5 still 43/45; the two misses (`clippy`, `active area`) remain.
- **Relative score floor:** Query results drop hits scoring below 25% of the top hit (the top hit is always kept; nothing is dropped when the top score is not positive). Measured on 2026-12-09, gold F1@5 rose from 0.376 to **0.624** (baseline 0.396), MRR stayed at 1.000, and recall@5 and yield went from 1.000 to 0.967 because `ledger-compaction` loses its weakly scored second gold file. The CI threshold `min_f1` was raised from 0.35 to 0.55. The live suite is unchanged (Top-5 43/45, MRR 0.778, cross-project recall 5/6) while returning 234 hits instead of 250.
- **Plain-word symbol names:** The symbol boost also applies to short queries when every content term (3+ characters, not a stopword) of a multi-term query lands in one defined symbol, so `active area` reaches `compute_active_areas` / `ActiveArea`. Measured on 2026-12-09: gold unchanged (MRR 1.000, F1@5 0.624); live Top-5 rose from 43/45 to **44/45** and MRR from 0.778 to 0.780. The remaining miss, `clippy`, is left as is: its expected `deny.toml` never mentions clippy, and the files ranked above `CONTRIBUTING.md` (audit reports, `scripts/test_all.ps1`) discuss clippy more often.

Phase D (`v3.4`) Merkle incremental index:

- **Index tree (migration `0013_index_tree.sql`, `crates/vos-store/src/index_tree.rs`):** Each indexed file has a leaf with a stat signature (`v{INDEX_FORMAT_VERSION}:{size}:{mtime_nanos}`) and its content hash. Each directory has a node hashed over its sorted children. The indexed root carries the root hash.
- **Reuse without reading:** A file is skipped if all of these match the previous run:
  - its stat signature;
  - the live object's content hash;
  - its project.

  The file's relations and symbols are kept.
- **Racy-mtime guard:** Files modified within 2 s of the run start get no stat signature and are re-read next time.
- **Re-reading references:** When the file set changes (adds, restores or deletions), clean text files are re-read for references only. Links to new files therefore resolve.
- **`vos index --full` / `vos_index {"full": true}`:** Re-read everything.
- **Reports:** `reused`, `changed_dirs` and `root_hash` are added to the CLI, JSON and MCP output.
- **Measured on this repository (152 files):** A repeat run reuses 152/152 files with 0 changed directories, the same root hash and the same 342 relations. Time drops from 1.95 s to 0.15 s.

Phase D (`v3.4`) watch mode:

- **`vos index <path> --watch [--interval-ms N]`:** Runs the same foreground loop as `vos watch`. It conflicts with `--all`, `--scip`, `--semantic` and `--full`.
- **Resilient watch loop (`WatchEvent::{Synced, Failed}`):** After the initial run, a failed re-index (a vanished root, or a file locked mid-write) is reported and retried on the next cycle instead of ending the watch.
- **Output:** The CLI line now shows `reused` and changed `dirs`.

Phase D (`v3.4`) ripple:

- **`vos ripple <symbol> --project P [--limit N] [--json]` / MCP `vos_ripple`:** Shows what an edit to one symbol affects:
  - its definitions;
  - its callers and callees;
  - affected tests (callers inside test files count as direct tests);
  - Git co-change partners of up to 3 definition files.
- **Ranked edit set:** Every signal is merged into one file list. Weights: defines 4, calls 3, co-change 2 × coupling ratio, test 1, callee 1. Each distinct reason counts once per file. Ties break by path, and the list is capped at 20 files. Suggested test commands are included.
- **Errors:** An unknown symbol (no definition and no call edges) returns `NotFound`. A symbol without a definition never falls back to the dirty Git files when looking up tests.

Phase D (`v3.4`) learned pack utilities:

- **Pack telemetry (migration `0014_pack_telemetry`):** Every `vos pack` logs its goal, task type and selected items (kind, paths, tokens, value) to `pack_events` / `pack_event_items`. Logging is best-effort and never fails a pack.
- **Coverage game:** A pack's outcome is the set of project files that changed within 2 hours after it was built (file events plus object modification times; deleted and noise files are excluded). An item covers a changed file when its path, or a path it mentions, matches it at a `/` boundary. Each item gets two deterministic credits. Its exact Shapley value: each changed file is worth 1/|T|, split equally among the items covering it. Its leave-one-out value: the file weight goes to an item only when no other item covers that file.
- **Learned factors in the knapsack:** For the learnable kinds (frame, neighbors, repomap, search, symbol, tests), the mean Shapley credit of a kind over the last 50 packs is shrunk toward the global mean (5 pseudo-items), divided by that mean, and clamped to [0.5, 1.5]. The packer multiplies candidate values by these factors. Factors stay inactive until at least 3 logged packs have an outcome. Fixed items (handoff, facts, frictions) are never reweighted. `ContextPack.utility_factors` lists the factors in effect, and is omitted when none apply.
- **`vos utility <project> [--limit N] [--json]` / MCP `vos_utility`:** Reports whether learning is active, per-kind credit and factor, and the top items by Shapley credit.

Phase D (`v3.4`) stable pack identity:

- **Stable item ids:** Search hits are now keyed `search:<relative path>` instead of the object UUID, so ids survive a database rebuild. Other ids were already derived from paths, symbols or fixed names.
- **`PackedItem.content_hash`:** A 16-hex-char SHA-256 prefix over kind, title and content (`vos_core::util::short_digest`). Clients can skip re-sending an item whose id and hash they already hold.
- **`PackedItem.ttl_ms`:** 3,600,000 ms for cache-stable items (rules, frames, symbols, search, unstale facts, frictions and repo map, tests other than `affected_tests:git`), and 0 for volatile ones.
- **`ContextPack.prefix_hash` / `prefix_ttl_ms`:** With the stable prefix enabled, a digest of the emitted stable items (id + content hash, in order) identifies the KV-cache prefix. It stays the same when only volatile items change. `vos pack` prints it under the header.

Phase E (`v4.0`) agent integration packs:

- **Constellation HUD as an MCP App (SEP-1865):** The new tool `vos_hud` (optional `project`, `limit`) returns `{project, portfolio, roi, frictions}` and links to the UI resource `ui://vos/constellation` through `_meta.ui.resourceUri`. The resource is served by `resources/list` / `resources/read` with mime type `text/html;profile=mcp-app`, and `initialize` advertises `capabilities.extensions["io.modelcontextprotocol/ui"]`. The HUD is self-contained HTML: no external assets and no `innerHTML`. It follows the host theme, performs the `ui/initialize` handshake, renders the tool result and refreshes through `tools/call`. Only UI tools add `structuredContent`, so other tool results do not grow. An unknown project is an error.
- **`vos init --agent <claude|cursor|copilot|codex|all>`** (repeatable, comma-separated; MCP `vos_init` takes `agents`): Scaffolds each agent in its native format. `claude` writes `.mcp.json`, the `SessionStart` → `vos continue` and `PostToolUse` hooks, and a VOS block in `CLAUDE.md`. `cursor` writes `.cursor/mcp.json` and an always-applied `.cursor/rules/vos.mdc`. `copilot` writes `.vscode/mcp.json` and `.github/instructions/vos.instructions.md` (`applyTo: "**"`). `codex` writes a `[mcp_servers.vos]` table in `.codex/config.toml` and a VOS block in `AGENTS.md`.
- **Safe re-runs:** Fully generated files carry a `generated-by: vos` marker and are never overwritten without it, even with `--force`. Shared files (`CLAUDE.md`, `AGENTS.md`, Codex `config.toml`) only get a delimited VOS block or table, and the rest of the file is kept. A second run reports every file as `unchanged`. Results are listed under `agent_configs` in the JSON report.
- **Setup time:** `vos init --agent all` on a fresh project finishes in about 0.1 s, well under the 60 s target. A CLI end-to-end test checks this.
- **`vos plugin export [--out DIR] [--project P] [--force]`:** Writes a distributable Claude Code plugin marketplace. Install it with `/plugin marketplace add <dir>` and `/plugin install vos@vos`. The `vos` plugin bundles the `vos mcp` server, a `SessionStart` hook (startup, resume, clear, compact), a `PostToolUse` hook for edit tools, and three skills: `vos-memory`, `vos-change-impact` and `vos-session-handoff`. With `--project`, the project's procedural playbooks are added as skills. Generated files carry the `generated-by: vos` marker, and user-authored files are never overwritten.
- **`vos hook <session-start|post-edit>`:** A project-agnostic hook entry point. It reads the Claude Code hook JSON on stdin and finds the most specific registered project for its `cwd`. `session-start` prints the compact `vos continue` briefing as `additionalContext`, trimmed to 9,000 characters. `post-edit` re-indexes the edited file. Unknown directories, bad input and database errors print nothing and exit 0, so a hook never breaks a session.
- **`vos ide status [PATH]`:** One call resolves the registered project that contains a path (the nearest root wins) and returns `{project, root, session, roi, frictions}`: the open work session (predicted difficulty, return point, goal), token ROI totals and the active friction count. An unregistered path returns `project: null` instead of an error.
- **VS Code extension (`editors/vscode`):** A thin, zero-dependency client over the CLI. The status bar shows project, session time, saved tokens and frictions, polling every 60 s and on editor changes. A "why is this here" hover uses `vos why` (first line by default, `vos.hover.scope: anywhere` for everywhere), with a 60 s per-file cache. Commands: Why is this file here? (opens related files in a quick pick), Start/Stop work session, Open Constellation HUD (`vos ui`), and Refresh. Settings: `vos.path`, `vos.db`, `vos.refreshIntervalSeconds`, `vos.hover.*`. The formatting code is unit-tested with `node --test`.
- **Team sync without a server (`.vos/memory.jsonl`):**
  - **Deterministic merge.** Records are keyed by (kind, id) and merged as a last-writer-wins register on `updated_at`. On a tie, archived beats stale, which beats active, which beats proposed. Friction `hits_count` takes the maximum. The merge is commutative, associative and idempotent, so archiving works as a tombstone.
  - **Export and import.** `vos sync export` now merges into the existing file and keeps records that exist only in the file; before, it overwrote them. `vos sync import` now upserts newer records; before, it only inserted. Both report changed and updated counts. Drift re-anchoring no longer revives archived facts.
  - **Git integration.** `vos sync setup <project>` adds `.vos/memory.jsonl merge=vos` to `.gitattributes` and registers the local merge driver. The hidden `vos sync merge-driver %O %A %B` resolves concurrent edits without conflict markers and refuses files that already contain conflict markers. This was verified end to end with two clones of one bare repository.
  - **Signed provenance.** Every line carries `prov {signer, content_hash, sig?}`, with SHA-256 over the canonical record. `--sign`, `--sign-key <path>` and `--signer` sign changed records with `ssh-keygen -Y sign -n vos`, and unchanged records keep their previous provenance. `vos sync verify [--allowed-signers FILE]` reports verified, unsigned and invalid records and exits non-zero on tampering.
- **Local embeddings gate (E.5), negative result, not shipped:** `bench/experiments/embeddings_gate.py` compares VOS with EmbeddingGemma-300m and nomic-embed-text-v1.5, run locally through an OpenAI-compatible `/v1/embeddings` endpoint, on the frozen gold suite. VOS scores MRR 1.000 / F1@5 0.624 / recall@5 0.967 and abstains on 16/16 negatives. Embeddings alone score MRR 0.967 / F1@5 0.365 / recall@5 1.000 with both models. An RRF hybrid with VOS is identical to VOS. The best cosine threshold rejects only 14/16 negatives. No embedding model or ONNX runtime was added.

Phase C (`v3.3`) memory taxonomy:

- **`vos_core::MemoryClass`:** Every memory kind is episodic (sessions, handoffs, frictions, leases, questions, ROI), semantic (facts, repo map, symbol graph) or procedural (rules, playbooks). The class is derived from the kind, so stored rows are unchanged. `PackedItem.memory_class` reports it in every context pack and is omitted for workspace content (code, search hits, frames, tests).
- **Playbooks from verified successful sessions (`crates/vos-store/src/playbook.rs`):** A session counts as successful when it has ended, changed at least one file and scored recovery quality >= 4. Per productive area, VOS distills deduplicated lint-clean stop notes (oldest first), active rules, active frictions as pitfalls, and co-changed areas. An area needs at least 2 evidence sessions.
- **Agent Skills export:** `vos skill export [--out DIR]` writes `<name>/SKILL.md` (default `<project root>/.claude/skills`) with `name`/`description`/`metadata` frontmatter. Files without the `generated-by: vos` marker are user-authored and never overwritten.
- **CLI and MCP:** `vos skill list|export|taxonomy` (all support `--json`; `--min-sessions`, `--min-quality`), plus the read-only MCP tool `vos_skills` (`list` returns playbooks with rendered `SKILL.md`; `taxonomy` returns per-class counts).
- **Deterministic session order:** `list_sessions` breaks `started_at` ties by insertion order.

Phase C (`v3.3`) task routing:

- **Task-type classification (`vos_core::task_route`):** each pack goal is classified, deterministically and without model calls, as `test_lookup`, `stack_trace`, `edit`, `doc_question` or `general`. `ContextPack.task_type` reports it, and the pack markdown prints a `Task:` line.
- **Stack traces:** `path:line[:col]` locations (Rust panics and backtraces, Python `File "x", line N`, compiler errors) are resolved to indexed files, including crate-relative and absolute paths when the suffix match is unambiguous. Each resolved frame contributes a `frame` item: 25 lines of source around the reported line. Frame function names are matched to indexed symbols. A resolved frame lifts abstention, because the trace is the relevance evidence.
- **Test lookups and edits:** a `tests` item lists affected tests for the goal's anchor files, with distance, reason and suggested run commands. Its value depends on the task: highest for test lookups, middle for edits, lower for stack traces. With no anchors, test lookups fall back to the dirty or recent files (`affected_tests:git`, kept out of the cache-stable prefix).
- **Doc questions:** documentation hits get a +20 value boost, and when goal search finds no doc, a doc-only search adds up to three relevant ones.
- **Edits:** ripple neighbors of the first anchor are valued higher (84, against 56 for general goals).
- **General goals:** the RepoMap is included from a 600-token pack budget at value 90. Other task types need a 1000-token budget and value it at 76, which leaves the budget to their own route.

Phase C (`v3.3`) verification gate:

- **Facts are now proposed → active → stale:** migration `0011_fact_verification` adds `facts.verification_evidence`. `FactStatus::Proposed` is new, and `ProjectFact` gains an optional `evidence` field that sync export and import carry along.
- **Agent facts start unverified:** `vos_fact add` stores a `proposed` fact unless `evidence` is given. A proposed fact needs `vos_fact verify` with `evidence` (for example `test:cargo test router` or `commit:abc123`). `vos fact add` from the CLI still records an active fact with evidence `user`. `--proposed` opts out of that, and `vos fact verify <id> --evidence <kind:detail>` defaults to `user`.
- **Only verified facts enter context packs:** packs leave out proposed and stale facts. They report the count in `ContextPack.unverified_facts` and in a markdown line. Recall leaves out proposed facts and keeps stale ones, which are flagged. When an anchor hash changes, proposed facts go stale as well.

Phase C (`v3.3`) pollution guards:

- **Memory lint on write (`vos_core::memory_lint`):** facts, rules, frictions and handoffs are checked before they are stored. Instruction-override phrases, chat transcripts (`User:` / `Assistant:` lines), shell and build output, ANSI escape codes, fenced blocks, panic and stack traces, and oversized text are rejected. The error names the reason, for example `(transcript)` or `(shell_noise)`. Limits: 600 characters and 6 lines for facts, rules and frictions; 2000 characters and 24 lines for handoffs.
- **Explicit rules:** directive text ("always…", "never…", "do not…", "from now on…") is rejected as a fact and accepted as a rule. Migration `0012_fact_kind` adds `facts.kind` (`fact` | `rule`); `vos fact add --rule` and MCP `vos_fact` with `rule: true` record one. Packs show rules as `[Rule]` with the "Verified Rule" label. Sync export and import carry the kind.
- **Scope tracking:** `ProjectFact::scope()` reports symbol, file, project or global scope, and `vos fact list` prints status, kind and scope. A fact without a file target is anchored automatically to the first indexed path its text mentions. An agent proposal with no project is rejected, because a global statement overgeneralizes.

Phase C (`v3.3`) abstention:

- **Explicit `no_relevant_memory`:** `vos_recall` / `vos recall` and `vos_pack` / `vos pack` now say so when nothing indexed is relevant, instead of returning the least-bad hits. Relevance is decided on query-term coverage: the share of the query's content words (3+ characters, not stopwords; words of 7+ characters also match by stem) found in a hit's title, path, text, tags or symbols. Below `MIN_RELEVANT_TERM_COVERAGE = 0.6` VOS abstains.
- **Calibration (2026-12-09):** On the gold corpora every gold query's top hit covers at least 0.67 of its content words, while natural negative queries (topics absent from the corpus) peak at 0.50. Raw scores do not separate the two sets: one negative query scored 68.2 against a gold minimum of 20.5.
- **Breaking: `vos recall --json`** now returns an object `{query, no_relevant_memory, best_term_coverage, hits}` instead of a bare array. The text output prints `No relevant memory for "<query>" (best query-term coverage X).`
- **`ContextPack`** gains `no_relevant_memory` and `goal_term_coverage`. When it abstains, the pack skips goal-specific symbols and search hits, keeps the general project context, and states the abstention in its markdown.
- **Semantic (vec0) hits** now measure coverage on their own title, path and snippet. Previously they reported full coverage, which would have defeated abstention, because a nearest vector neighbour always exists.
- **Gold negatives gate (`bench/gold/suite.yaml`):** 16 hand-written negative queries (8 per corpus) plus the thresholds `max_false_abstain: 0.0` and `min_negative_abstain: 0.9`, enforced by `cargo test -p vos-bench --test gold_ci`. Measured: 0/15 gold cases falsely abstained, 16/16 negatives abstained. Gold retrieval is unchanged (MRR 1.000, F1@5 0.624), and so is ranking: coverage only decides abstention.

## [3.0.0] - 2026-12-09

Sprint D (`v3.0`) Streamable HTTP MCP Transport, Constellation HUD 2.0, Zero-Friction Distribution & Website/Wiki 3.0:

- **Streamable HTTP MCP Transport (`crates/vos-mcp/src/http.rs`, `vos mcp --http <HOST:PORT> [--token <SECRET>]`):** Adds zero-dependency HTTP JSON-RPC 2.0 MCP transport (`POST /mcp` single & batch requests, `202 Accepted` notifications, `GET /health`, CORS preflight `OPTIONS`, constant-time Bearer token check with `VOS_MCP_TOKEN` fallback, and clean `POST /mcp/shutdown`) alongside classic stdio MCP.
- **Constellation HUD 2.0 (`apps/vos-cli/src/ui.rs`, `vos ui`):** Upgrades the single-binary localhost HUD with an interactive SVG Project Dependency & Blast-Radius Graph (`/api/graph`), Live Cognitive Bus & Token ROI dashboard (`/api/bus`), Architectural Guardrail & Personalized PageRank RepoMap tab (`/api/guard`), and KV-cache prefix-stable `vos pack` breakdown.
- **Zero-Friction Distribution & `npx` Bridge (`.github/workflows/release.yml`, `install/`, `npm/vos-mcp/`):** Multi-OS GitHub Actions release matrix (Windows/macOS/Linux + `SHA256SUMS.txt`), standalone one-line installers (`install/install.ps1`, `install/install.sh`), and zero-dependency `@glk-dev/vos-mcp` `npx` wrapper.
- **Interactive Website & Wiki 3.0 (`website/`):** Upgraded to `v3.0.0` (42 MCP tools, EN/RU toggle) with an interactive **KV-Cache Token Savings Calculator** and **`vos.rules.toml` Architectural Rule Builder**.

## [2.5.0] - 2026-12-09

Sprint C (`v2.5`) Tree-Sitter AST Engine, Call-Graph, SCIP Import & Opt-in Hybrid Semantic RRF:

- **Tree-Sitter AST & cAST Syntax-Boundary Chunking (`crates/vos-indexer/src/ast.rs`):** Extracts exact AST symbols, function/method call edges (`calls`), trait implementations (`implements`), and syntax-aligned chunks across Rust, TypeScript/TSX/JS/JSX, Python, Go, and C (plus Go `import` package graph resolution).
- **Symbol Call Graph & SCIP JSON Import (`vos callers` / `vos index --scip` / `vos_callers` / `vos_scip_import` / `0010_ast_calls_and_semantic.sql`):** Indexes symbol-level caller/callee/implements edges into `symbol_edges` and surfaces callers inside `vos preflight`.
- **Opt-In Local Hybrid Search (`--features semantic`, `sqlite-vec` + RRF):** Compiles zero-bloat FTS5 by default; when built with `--features semantic`, unlocks `chunks_vec` (`sqlite-vec` 384-d) via `vos index --semantic` and Reciprocal Rank Fusion via `vos search --semantic`.
## [2.2.0] - 2026-12-09

Sprint B (`v2.2`) Graph Intelligence, Negative/Friction Memory & Git-Portable Team Sync:

- **Personalized PageRank RepoMap (`vos repomap` / `vos_repomap` / `vos://project/<name>/repomap`):** Runs 25-iteration Personalized PageRank over repository `relations` weighted by dirty `GitContext` files and `--focus` query seeds, rendering symbol signature outlines strictly inside `--budget` tokens (and feeding high-signal context into `vos pack`).
- **Negative / Friction Memory (`vos friction` / `vos_friction` / `0009_friction_and_sync.sql`):** Hash-anchored `frictions` + `frictions_fts` warnings with deduplication/confidence reinforcement, automatic `[Stale]` invalidation on file edits, `vos recall` / `vos preflight` / `vos pack` integration.
- **Git-Portable Team Sync (`vos sync export|import` / `vos_sync`):** Deterministic `.vos/memory.jsonl` export and idempotent import with local file-hash staleness verification.
- **Worktree-Aware Leases (`GitContext.worktree_path` & `area_leases`):** Detects `git rev-parse --show-toplevel` worktree paths and branch names on claimed leases.
## [2.1.0] - 2026-12-09

Sprint A (`v2.1`) Zero-Waste Tokens & Zero-Effort Agent/Git Lifecycle Hooks:

- **KV-Cache Prefix-Stable `vos pack`:** Places immutable architectural rules (`vos.rules.toml`), `[Active]` facts, AST symbols, and search chunks in a canonically sorted prefix before `<!-- VOS_CACHE_BOUNDARY -->`, isolating volatile `GitContext`, active `area_leases`, `[Stale]` facts, and session pulse into the tail (`cache_stable_tokens` / `volatile_tokens`).
- **MCP 2026 Upgrade (37 tools + Resources & Prompts):** Added `resources/list`, `resources/read` (`vos://constellation`, `vos://project/<name>/pack|status|facts|guard|roi`), `prompts/list`, `prompts/get` (`vos_orient`, `vos_preflight_check`, `vos_handoff_wrap`), `--profile core` (8 core tools + `vos_discover` to slash schema token overhead), and `vos_roi`.
- **Token & Latency ROI Telemetry (`vos roi`, `0008_roi_metrics.sql`):** Tracks emitted vs full-corpus baseline tokens and execution latency across `vos pack` calls.
- **Zero-Effort Agent & Git Hooks (`vos init --hooks`):** Idempotently scaffolds `.claude/settings.json` (`SessionStart`, `PostToolUse`) and `.git/hooks/post-commit` / `post-checkout` without overwriting existing hooks.
## [2.0.0] - 2026-11-26

Official graduation of the `v1.2` -> `v2.0` innovation series from `experimental/recovery-predictor` into `main`, with **0** external AI/daemon dependencies and **35** MCP tools.

### Highlights & Added Capabilities

- **Adaptive Context Compiler (`vos pack` / `vos_pack`)**
  - Deterministic value-per-token context packing strictly bounded by `--budget <tokens>` (`128..128000`, `--raw` Markdown output).
  - Scores workspace pulse (`GitContext` + sessions/handoffs), `AreaLease`s, verified/stale `ProjectFact`s, ranked AST slices (`symbols_fts` + `slice_object`), `search_with_filters`, open questions, and 1-hop graph / `co_change` neighbors.
- **Self-Calibrating Recovery Telemetry (`vos calibrate` / `vos_calibrate`)**
  - Computes empirical `false_alarm_rate` and `missed_difficulty_rate` across completed `work_sessions` and tunes prediction weights dynamically (`CalibrationWeights` + dirty-Git penalty).
- **On-Demand Single-Binary Constellation HUD (`vos ui` / `vos_constellation`)**
  - Portfolio matrix (`vos ui --once`) and zero-daemon interactive localhost Constellation UI (`127.0.0.1:4173`) with SVG constellation map, multi-level drill-down (`Portfolio -> Project -> Hubs/Facts -> File/Symbols/Archaeology`), one-click session start/stop, and embedded `vos pack` compiler.
- **Pre-Flight Blast Simulator & Guardrails (`vos preflight`, `vos affected-tests`, `vos guard`, `vos.rules.toml`)**
  - Reverse-dependency blast simulation + historical temporal coupling + anchored facts + lease collision check.
  - Automated impacted test & minimal command discovery (`cargo test -p ...`, `pwsh`, `pytest`, `npm test`).
  - Declarative layer rules (`vos.rules.toml`) verified deterministically against code graph edges and source imports (`vos guard --strict` dogfooded on VOS itself).
- **Multi-Agent Cognitive Bus (`vos fact`, `vos claim`, `vos release`, `vos handoff`, `vos recall`)**
  - Hash-anchored engineering facts (`facts_fts`) with automatic `[Stale]` detection upon file content hash changes.
  - Time-bounded advisory `area_leases` for concurrent agents/developers, structured `agent_handoffs`, and cross-project solution recall (`vos recall`).
- **Decision Archaeology & Zero-Daemon Symbol Index (`vos archaeology`, `vos symbols`, `vos slice`)**
  - Deterministic Git commit + doc mention + `co_change` partner + session forensics.
  - SQLite `symbols_fts` index with exact AST/heuristic span slicing (`Rust`, `Python`, `TS/JS`, `C/C++`, `Markdown`).
- **Agent Native Layer & Onboarding (`vos mcp`, `vos init`, `vos watch`, `GUIL-1.0`)**
  - Stateless stdio JSON-RPC 2.0 MCP server (35 tools), global `--compact` single-line JSON mode, structured JSON errors on `stderr`.
  - One-command `vos init` (project registration, idempotent index, `.mcp.json` / `.vscode/mcp.json`), foreground `vos watch`, multi-language import/include reference extraction, deterministic `GitContext`, and project license (`LICENSE.md`, `GUIL-1.0`).

## [1.1.2] - 2026-11-24

- Stable SQLite + FTS5 project indexing, `vos start` / `vos continue` / `vos status` / `vos drift` / `vos graph` / `vos ownership` / `vos coverage` / `vos why` / `vos snapshot` / `vos session`, and string-literal-safe `TODO`/`FIXME` scanner (`5b122d6`).
