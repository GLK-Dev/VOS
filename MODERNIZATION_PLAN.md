# VOS Modernization Plan (v3.1 → v4.0)

Status: proposal · Date: 2026-12-09 · Baseline: v3.0 (`b2b2399`)

## 0. Executive summary

Research from 2026 converges on one uncomfortable finding: **most agent memory systems do not
improve coding outcomes**. On VibeMemBench, 11 of 12 memory system × solver pairings fail to
beat the memory-off baseline, and irrelevant memory costs 0.7 to 3.4 points. Paired-run studies
("One Run Is Not Enough") and the AGENTS.md ablations also find no measurable effect from naive,
always-on context injection.

The same research names what *does* work:

- verified, curated experience: frozen verified records lift Resolved by 1.1 to 4.5 points and
  cut agent steps;
- structural indexes for localization, especially multi-file edits;
- budgeted context construction: RepoMap wins budgeted yield at 8K tokens;
- selective injection with abstention.

VOS is already built on deterministic, verified, budgeted, local-first memory, which is exactly
what the evidence supports. The plan is therefore:

1. **Stay protocol-current.** MCP 2026-07-28 is a breaking, stateless revision, and `vos-mcp`
   still speaks the 2025-03-26 handshake.
2. **Prove it.** Ship the first *paired, outcome-based* memory benchmark harness, and publish
   numbers no competitor publishes.
3. **Double down on precision.** Add verification-gated memory, abstention, bounded context
   construction, and structural localization for multi-file edits.
4. **Win distribution.** Add MCP Apps for the HUD, skills and hooks packs, and one-command
   installs for every major agent.

Guardrails from `AGENTS.md` still apply: deterministic first, FTS5 before embeddings, no
mandatory daemons, no LLM calls inside the core.

## 1. Research findings → implications for VOS

| # | Finding | Source | Implication |
|---|---|---|---|
| F1 | MCP 2026-07-28 removes `initialize`, sessions, `ping`, and `logging/setLevel`. Every request carries its version and capabilities in `_meta`. `server/discover` is mandatory. List and read results need `ttlMs` and `cacheScope`. Results need `resultType`. Resource-not-found is now `-32602`. Tasks moved to an extension. Roots, Sampling and Logging are deprecated. | [Changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog), [release post](https://blog.modelcontextprotocol.io/posts/2026-07-28/) | `vos-mcp` needs a dual-version server. Today it echoes the client's `protocolVersion` and answers `ping`. |
| F2 | Servers SHOULD return `tools/list` in deterministic order so clients can cache it. | same | VOS's prefix-stable philosophy already fits. Make it a tested invariant. |
| F3 | Existing memory systems (Mem0, A-MEM, MemoryOS, SimpleMem) mostly fail to beat memory-off. Transcript-style memory causes instruction pollution; atomic memory causes overgeneralization. Verified records help. | [VibeMemBench](https://arxiv.org/html/2609.23570v1), [dataset](https://huggingface.co/datasets/Tongyi-ConvAI/VibeMemBench) | VOS facts are hash-anchored and verified. Formalize a **verification gate** and benchmark it on VibeMemBench. |
| F4 | A single run cannot measure the effect of memory, so paired evaluation is needed. | [One Run Is Not Enough](https://arxiv.org/pdf/2611.19359) | The benchmark harness must use paired ON/OFF runs with seeds and report confidence intervals. |
| F5 | No single retrieval family dominates. RepoMap has the best budgeted yield at 8K tokens. Qwen3-Embedding has the best MRR and Recall@20. Calibrated abstention fails on natural no-gold cases. Agents miss every gold file on 27 to 35% of samples. | [Agent Retrieval Bench](https://arxiv.org/abs/2607.24882) | Keep hybrid retrieval (FTS5 + PPR RepoMap, embeddings opt-in). Add task-type routing and abstention. |
| F6 | A structural index (AST call graph + BM25 + vectors, with Merkle-tree incremental updates) gives a large localization gain, biggest on edits touching three or more files. It never regresses against agentic grep and is cost-neutral or better. | [Code Isn't Memory](https://arxiv.org/pdf/2606.22417), [CodeNib](https://arxiv.org/html/2607.25431) | VOS has the call graph and SCIP. Add Merkle incremental indexing and an `edit2ripple`-style "ripple set" tool. |
| F7 | Bounded context construction should be its own pipeline stage, with Shapley-style attribution of each item's value. | [VITAL-RAG](https://arxiv.org/pdf/2607.26937) | Evolve the `vos pack` knapsack: learn item utilities from ROI telemetry (deterministic leave-one-out). |
| F8 | Always-on context files have no significant effect on correctness; selective retrieval is preferable. | [Evaluating AGENTS.md](https://arxiv.org/pdf/2602.11988), [context ablation](https://arxiv.org/pdf/2607.27250) | Default to a small, stable prefix plus on-demand tools. Measure injected tokens against outcome. |
| F9 | Cache-aware context and precomputed context selection with stable identity reduce cost. | [TokenPilot](https://arxiv.org/pdf/2606.17016), [Memorix](https://arxiv.org/pdf/2611.00060) | VOS already has the KV-cache boundary. Add stable object IDs in pack output and `ttlMs` hints. |
| F10 | The market has split into built-in memories (Claude Code MEMORY.md, Cursor, Copilot Memory) and graph or memory services (Cognee, Mem0, Letta, Zep, Supermemory). Most are cloud-first or need an LLM. | [State of agent memory 2026](https://augmentable.ai/blog/state-of-ai-agent-memory-2026), [Cognee](https://www.cognee.ai/memory-tooling-ai-coding-agents) | VOS's niche is a local, deterministic, verifiable, cross-agent memory with measured ROI. Make that the message. |
| F11 | Gold-context benchmarks exist for context retrieval. | [ContextBench](https://arxiv.org/html/2602.05892v3), [SWE-ContextBench](https://arxiv.org/pdf/2602.08316) | Add retrieval-quality CI (precision and recall of `vos pack` against gold contexts). |
| F12 | Ontology-grounded project memory is emerging. | [arXiv:2608.13662](https://arxiv.org/pdf/2608.13662) | Type the existing memory objects explicitly: episodic (sessions, friction), semantic (facts, graph), procedural (rules, playbooks). |

## 2. Gap analysis (VOS v3.0)

| Area | Current | Gap |
|---|---|---|
| MCP protocol | 2025-03-26 style: `initialize`, `ping`, echoed version, `Mcp-Session-Id` in CORS | No `server/discover`, `_meta` handling, `resultType`, `CacheableResult`, `subscriptions/listen`, or new error codes |
| Evaluation | Recovery-session benchmark (gate 20/30, user-collected), ROI telemetry | No paired outcome benchmark and no public retrieval benchmark numbers |
| Memory quality | Hash-anchored facts, friction | No explicit verification state machine (proposed → verified → stale) and no pollution/overgeneralization guards |
| Indexing | Full re-scan with mtime checks, tree-sitter cAST | No Merkle-tree incremental index or file watcher (opt-in) |
| Retrieval | FTS5 + PPR RepoMap + opt-in sqlite-vec RRF | No task-type routing, abstention ("no relevant memory"), or ripple-set tool |
| Context building | Knapsack pack with KV boundary | Static utilities that do not learn from outcomes |
| Distribution | npx wrapper, installers, website | No MCP Apps UI, no Claude Code plugin or skills pack, no VS Code extension |
| Observability | `roi` | No OpenTelemetry trace propagation (`traceparent` in `_meta`) |

## 3. Roadmap

### Phase A: v3.1 "Protocol 2026" (≈2–3 weeks, highest priority)

1. **Dual-version MCP core** in `crates/vos-mcp`:
   - Implement `server/discover` (versions, capabilities, `serverInfo`, `ttlMs`, `cacheScope`).
   - Read `io.modelcontextprotocol/protocolVersion` and `clientCapabilities` from `_meta` on each
     request. Keep `initialize` for clients on 2025-11-25 or older.
   - Negotiate the version properly: stop echoing unknown versions, and return
     `UnsupportedProtocolVersionError` (`-32022`).
   - Add `resultType: "complete"` to every result. Add `ttlMs` and `cacheScope: "private"` to
     list and read results.
   - Change resource-not-found to `-32602`. Remove `Mcp-Session-Id`. Accept `Mcp-Method` and
     `Mcp-Name` headers.
   - Replace GET SSE with `subscriptions/listen` (only `resourcesListChanged` is needed after
     `vos index`).
   - Use per-request `logLevel`, otherwise log to stderr only.
2. **Deterministic `tools/list` order** with a snapshot test. Also support `--profile core` via
   discover.
3. **Explicit handles instead of sessions**: `vos_session_start` returns a `session_handle` that
   later tools accept as an argument (SEP-2567 pattern).
4. **Tasks extension** (`io.modelcontextprotocol/tasks`) for long `vos_index` runs:
   `tasks/get` polling and progress.
5. **OTel**: propagate `traceparent` and `tracestate` from `_meta` into ROI telemetry rows. This
   needs no exporter dependency; just store the IDs.
6. Conformance tests for both protocol generations, against the official MCP Inspector and
   schema.

### Phase B: v3.2 "Proof" (≈3–4 weeks)

1. **`vos bench` harness** (`crates/vos-bench`, outside the core):
   - Paired ON/OFF runs with fixed agent, seed and budget, and bootstrap confidence intervals.
   - Adapters for **VibeMemBench** (outcome), **ContextBench** and **Agent Retrieval Bench**
     (retrieval: file F1, MRR, budgeted yield).
   - The agent runner is an external command (mini-swe-agent, Claude Code headless), so VOS
     itself makes no LLM calls.
2. **Retrieval CI**: a small frozen gold-context set in `bench/` that runs in CI, so regressions
   fail the build.
3. **Publish**: results page on the website, including negative results. Honesty is a
   differentiator.
4. Keep the **recovery-session gate** (20–30 real sessions) as the human-in-the-loop metric. Do
   not fabricate data.

### Phase C: v3.3 "Precision Memory" (≈4 weeks)

1. **Verification gate**: memory items go proposed → verified (test passed, commit landed, or
   user confirmed) → stale (anchor hash changed). Only verified items enter the pack by default.
   This directly targets the VibeMemBench failure modes.
   **Done (2026-12-09):** Facts now carry a `proposed` status and a `verification_evidence`
   (migration 0011). Facts added by an agent through `vos_fact add` start as proposed. User facts
   from `vos fact add` start active with evidence `user`. `vos fact verify <id> --evidence
   test:…|commit:…|user` promotes a fact, and MCP `verify` requires evidence. When an anchor
   changes, both proposed and active facts go stale. Packs include only active facts and report
   `unverified_facts`. Recall leaves proposed facts out. Deferred: automatic promotion when a
   test passes or a commit lands.
2. **Pollution guards**:
   - Never store raw transcripts or shell noise.
   - Lint on write: reject instruction-like text ("always…", "ignore…") unless it is explicitly
     a rule.
   - Track scope (file, module, repo) to prevent overgeneralization.

   **Done (2026-12-09):** `vos_core::memory_lint` checks every fact, rule, friction and handoff
   on write. It always rejects instruction-override phrases (injection), chat transcripts,
   shell/build output, ANSI codes, fenced blocks, panic and stack traces, and oversized text.
   Directives ("always…", "never…", "do not…") are rejected for facts and accepted for rules.
   Rules are a new fact kind (migration `0012_fact_kind`; CLI `vos fact add --rule`, MCP
   `rule: true`) and render as `[Rule]` under "Verified Rule" in packs. Scope (symbol, file,
   project, global) is computed from the anchor. A statement that names an indexed path is
   anchored to that file automatically. Agent proposals with no project are rejected as global
   overgeneralizations. `vos fact list` shows status, kind and scope.
3. **Abstention**: `vos_recall` and `vos_pack` return an explicit `no_relevant_memory` when the
   score falls below a threshold calibrated on natural no-gold samples (see F5).
   **Done (2026-12-09):** The decision uses query-term coverage, not score, because scores
   overlap: one negative scored 68.2 while the lowest gold top score was 20.5. The threshold is
   0.6: gold top hits cover at least 0.67 of their query words, negatives at most 0.50. The gold
   suite now has 16 negatives, and its CI gate measures 0/15 false abstains and 16/16 negatives
   abstained.
4. **Memory taxonomy**: tag objects as episodic, semantic or procedural. Procedural memory
   (playbooks distilled from verified successful sessions) is exported as **Agent Skills**
   (`SKILL.md`).
   **Done (2026-12-09):** `vos_core::MemoryClass::of_kind` derives the class from the object
   kind, so no migration is needed; every pack item carries `memory_class`. A session is
   successful when it ended, changed files and scored recovery quality >= 4. Playbooks are built
   per productive area from deduplicated, lint-clean stop notes, active rules and frictions, and
   need at least 2 evidence sessions. `vos skill list|export|taxonomy` and the read-only MCP tool
   `vos_skills` expose them. Export writes `.claude/skills/<name>/SKILL.md` and never overwrites
   a file whose frontmatter lacks `generated-by: vos`.
5. **Task-type routing**: test lookup → `affected-tests`; stack trace → symbol and FTS; edit →
   ripple set; doc question → FTS doc boost; otherwise RepoMap.
   **Done (2026-12-09):** `vos_core::task_route::classify_task` uses keywords and goal shape, with
   no model calls. Stack traces get `frame` slices around each resolved `path:line` plus exact
   frame-symbol matches; test lookups get an affected-tests item; edits weight ripple neighbors
   higher; doc questions boost doc hits; only general goals get the cheaper RepoMap. Not yet
   measured on the paired bench.

### Phase D: v3.4 "Structural Speed" (≈3 weeks)

1. **Merkle-tree incremental indexing**: hash chunks into directory trees, and re-index only
   changed subtrees. Also lets `.vos` sync diff fast between machines.
   **Done (2026-12-09):** `index_tree` table with stat-signature leaves and directory hashes.
   Unchanged files are reused without being read (racy-mtime guard of 2 s); structural changes
   trigger a references-only rescan. `--full` forces a re-read. Measured on this repo: a repeat
   run reuses 152/152 files, 1.95 s → 0.15 s. Per-chunk hashing is deferred, because files are
   the unit of indexing.
2. **Optional watcher** with `vos index --watch`. Opt-in, never mandatory.
   **Done (2026-12-09):** `vos index --watch` shares the `vos watch` polling loop. Each cycle
   reuses the index tree, so a single-file edit re-reads one file. Failed cycles are reported
   and retried instead of aborting. Polling stays: no OS-notify dependency, and it is deterministic.
3. **`vos_ripple`**: given an edited symbol, return the callers, callees, tests and co-change set
   (from git history) for multi-file edits (F6).
   **Done (2026-12-09):** `vos ripple` / `vos_ripple` merges the definitions, call edges,
   affected tests (test-file callers count as direct) and Git co-change partners into a ranked
   edit set: defines 4, calls 3, co-change 2 × ratio, test 1, callee 1; capped at 20 files.
4. **Learned pack utilities**: estimate each item's marginal value from ROI telemetry
   (leave-one-out and Shapley approximation, deterministic), and feed it into the knapsack (F7).
   **Done (2026-12-09):** packs are logged (migration 0014); the outcome is the set of files changed
   within 2 h. Items get exact Shapley and leave-one-out credit in that coverage game. Per-kind
   factors (shrinkage 5, clamp [0.5, 1.5]) reweight the knapsack after 3 packs with an outcome.
   `vos utility` / `vos_utility` report them.
5. Stable object IDs and `ttlMs` in pack output, for client and KV caches (F9).
   **Done (2026-12-09):** search ids are path-based; each item carries `content_hash` and `ttl_ms`
   (1 h stable, 0 volatile), and the pack reports `prefix_hash` / `prefix_ttl_ms` for the stable
   prefix. Fields use snake_case to match the rest of the pack JSON.

### Phase E: v4.0 "Everywhere" (≈4–6 weeks)

1. **MCP Apps extension**: serve the Constellation HUD as an MCP App, so the graph, session ROI
   and friction render inline in Claude, VS Code and other hosts.
   **Done (2026-12-09):** `vos_hud` links to `ui://vos/constellation` (`text/html;profile=mcp-app`);
   the HUD renders portfolio, token ROI and friction inline and falls back to JSON text in other
   hosts. The symbol graph view is left for the E.3 VS Code extension.
2. **Integration packs**: a Claude Code plugin (hooks, `SessionStart` → `vos_continue`), a skills
   pack, a Cursor/Copilot rules generator, and Codex CLI config. `vos init --agent <name>` writes
   all of them.
   **Done (2026-12-09), per-project part:** `vos init --agent claude|cursor|copilot|codex|all`
   writes MCP entries, Claude hooks, Cursor/Copilot rule files, Codex `config.toml`, and VOS
   blocks in `CLAUDE.md`/`AGENTS.md`. It is idempotent and keeps user-authored files. Setup takes
   about 0.1 s.
   **Done (2026-12-09), distributable part:** `vos plugin export` writes a Claude Code plugin
   marketplace (`/plugin marketplace add <dir>`, `/plugin install vos@vos`) with the `vos mcp`
   server, `SessionStart`/`PostToolUse` hooks and a skills pack (`vos-memory`,
   `vos-change-impact`, `vos-session-handoff`, plus optional project playbooks). The hooks call
   `vos hook session-start|post-edit`, which resolve the project from the hook `cwd`, so one
   plugin serves every registered project and never fails a session.
3. **VS Code extension** (thin): status bar for session and ROI, plus a "why is this here" hover
   powered by `vos why`.
   **Done (2026-12-09):** `editors/vscode` is a zero-dependency extension over the `vos` CLI. The
   status bar shows project, open session, saved tokens and friction count from one
   `vos ide status <path>` call. The hover (first line by default) and the "Why is this file here?"
   command use `vos why`; the command opens related files in a quick pick, which covers the symbol
   graph view deferred from E.1. Session start/stop and the HUD are commands.
4. **Team mode without a server**: Git-portable `.vos` sync with CRDT-style merge of facts and
   friction, plus signed provenance.
   **Done (2026-12-09):** `.vos/memory.jsonl` records merge as a last-writer-wins register keyed by
   (kind, id). Ties go to the higher status: archived > stale > active > proposed. Friction hits
   take the maximum. The merge is commutative, associative and idempotent. Export now merges
   instead of overwriting, and import now upserts. `vos sync setup` registers a Git merge driver
   (`vos sync merge-driver`), and concurrent edits in two clones merge without conflict markers.
   Records carry `prov {signer, content_hash, sig?}`. Signing uses `ssh-keygen -Y sign -n vos`,
   and `vos sync verify` checks hashes and signatures against `allowed_signers`.
5. **Opt-in local embeddings upgrade**: Qwen3-Embedding-0.6B or EmbeddingGemma via ONNX, behind
   `--features semantic`. Benchmark-gated: ship only if Phase B shows a gain over FTS5 + RepoMap.
   **Gate failed, not shipped (2026-12-09):** `bench/experiments/embeddings_gate.py` scored
   EmbeddingGemma-300m and nomic-embed-text-v1.5 (local, via LM Studio's `/v1/embeddings`, with
   each model's query/document prefixes) on the frozen gold suite. VOS: MRR 1.000, F1@5 0.624,
   recall@5 0.967, and 16/16 negatives abstained. Embeddings alone, both models: MRR 0.967,
   F1@5 0.365, recall@5 1.000. RRF hybrid with VOS: identical to VOS on every metric. The best
   single cosine threshold rejects 14/16 negatives with 15/15 positives kept, so it is worse than
   the current abstention. The only gain is recall (the one missing file, `docs/operations.md` in
   `ledger-compaction`), and it costs precision. The existing feature-hashed
   `--features semantic` path stays as is. Revisit only with a larger gold suite where VOS MRR
   is not saturated.

## 4. Explicitly not doing (and why)

- **LLM-based memory extraction in the core.** VibeMemBench shows it pollutes, and it breaks
  determinism.
- **Mandatory vector DB or daemon.** This violates AGENTS.md, and F5/F6 show lexical + structural
  retrieval is competitive.
- **Sampling, Roots or Logging capabilities.** They are deprecated in MCP 2026-07-28.
- **Cloud sync service.** Git-portable sync covers team needs and keeps VOS local-first.

## 5. Success metrics

| Metric | Target |
|---|---|
| MCP conformance (2025-11-25 + 2026-07-28) | 100% of the test suite |
| VibeMemBench paired ΔResolved (VOS ON vs OFF) | > 0 with a 95% CI excluding 0; a positive result where 11/12 published pairings fail |
| Irrelevant-memory penalty | ≤ 0 (abstention works) |
| Budgeted file F1 at 8K tokens (Agent Retrieval Bench subset) | ≥ RepoMap baseline |
| Incremental re-index of a 1-file change on a 100k-file repo | < 1 s |
| Recovery-session gate | 20–30 real sessions logged |
| Time to set up a new agent (`vos init --agent`) | < 60 s |

## 6. Positioning

> **VOS: the verified, local-first memory layer for every coding agent, with published,
> paired benchmark results.**

The competitors are either cloud services that call an LLM on every write (Mem0, Zep,
Supermemory), graph frameworks (Cognee, Letta), or memory built into and locked to a single
IDE (Cursor, Copilot). VOS is the only option that is deterministic, cross-agent, MCP-native,
verifiable, and measured.
