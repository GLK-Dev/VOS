//! Command-line interface for VOS (Velocity Orientation System).

mod ui;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, TimeZone};
use clap::{Parser, Subcommand, ValueEnum};
use tracing_subscriber::EnvFilter;
use vos_core::compact::{
    CompactContinue, CompactGraph, CompactSearchHit, CompactStatus, CompactWhy,
};
use vos_core::util::now_unix;
use vos_core::{GraphDirection, GraphTreeNode, ObjectKind};

static COMPACT_JSON: AtomicBool = AtomicBool::new(false);

fn is_compact_json() -> bool {
    COMPACT_JSON.load(Ordering::Relaxed)
}
use vos_indexer::{
    HookEvent, HookOutcome, IdeStatus, IndexOptions, InitOptions, PluginExportOptions, WatchEvent, WatchOptions,
    export_claude_plugin, ide_status, index_path_with_options, init_project, run_claude_hook, watch_path_with_options,
};
use vos_store::{FrictionInput, HandoffInput, PlaybookOptions, SearchFilters, Store, load_benchmark_suite, render_constellation_ascii};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliMcpProfile {
    Core,
    Full,
}

impl From<CliMcpProfile> for vos_mcp::McpProfile {
    fn from(value: CliMcpProfile) -> Self {
        match value {
            CliMcpProfile::Core => Self::Core,
            CliMcpProfile::Full => Self::Full,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "vos",
    version,
    about = "VOS — Velocity Orientation System (local index, FTS5 search, context recovery)"
)]
struct Cli {
    /// Path to the VOS SQLite database file (defaults to ~/.vos/vos.db).
    #[arg(long, env = "VOS_DB", global = true)]
    db: Option<PathBuf>,

    /// Enable experimental insight features (or set VOS_EXPERIMENTAL=1).
    #[arg(long, env = "VOS_EXPERIMENTAL", global = true, value_parser = clap::builder::BoolishValueParser::new())]
    experimental: bool,

    /// Emit machine-readable JSON instead of human-readable text.
    #[arg(long, global = true)]
    json: bool,

    /// Emit minimal single-line JSON (omits whitespace, nested trees, and verbose blobs).
    #[arg(long, global = true)]
    compact: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run the VOS MCP server over stdio or Streamable HTTP (`--http 127.0.0.1:4174`).
    Mcp {
        /// Tool schema profile exposed during `tools/list` (`full` or `core`).
        #[arg(long, value_enum, default_value_t = CliMcpProfile::Full)]
        profile: CliMcpProfile,
        /// Optional `HOST:PORT` to serve Streamable HTTP MCP (`POST /mcp`) instead of stdio.
        #[arg(long)]
        http: Option<String>,
        /// Optional Bearer token required on `POST /mcp` (falls back to `VOS_MCP_TOKEN` env var).
        #[arg(long)]
        token: Option<String>,
    },
    /// Inspect causal Git history, temporal co-change partners, doc refs, and sessions for a file.
    Archaeology {
        /// Object ID, title, or relative/suffix file path.
        target: String,
        /// Optional project scope.
        #[arg(long)]
        project: Option<String>,
        /// Max commits / co-change partners to display.
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Extract an exact symbol or line range from an indexed file, or print its symbol outline.
    Slice {
        /// Object ID, title, or relative/suffix file path.
        target: String,
        /// Optional project scope.
        #[arg(long)]
        project: Option<String>,
        /// Symbol name (function, struct, trait, impl, class, or Markdown heading) to slice.
        #[arg(long)]
        symbol: Option<String>,
        /// Line range in START:END or START-END format (e.g. 10:50).
        #[arg(long)]
        lines: Option<String>,
    },
    /// Search indexed code/doc symbols via FTS5 or list all symbols in a file.
    Symbols {
        /// Full-text symbol name/signature query (omit when using --file).
        query: Option<String>,
        /// List all symbols inside one target file.
        #[arg(long)]
        file: Option<String>,
        /// Optional project scope.
        #[arg(long)]
        project: Option<String>,
        /// Max symbols to return.
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    /// Manage hash-anchored project facts (`add`, `list`, `verify`, `archive`).
    Fact {
        #[command(subcommand)]
        action: FactCommands,
    },
    /// Claim an area lease in a project to prevent parallel-agent edit collisions.
    Claim {
        /// Registered project name.
        project: String,
        /// Directory/area path to lock.
        area: String,
        /// Agent or developer identifier.
        #[arg(long)]
        agent: String,
        /// Lease TTL in minutes.
        #[arg(long, default_value_t = 30)]
        ttl_mins: u64,
        /// Optional task note.
        #[arg(long)]
        note: Option<String>,
    },
    /// Release active area leases in a project.
    Release {
        /// Registered project name.
        project: String,
        /// Optional specific area to release (omit to release all matching --agent).
        area: Option<String>,
        /// Optional agent identifier filter.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Record a structured agent/session handoff note (releases the sender's leases by default).
    Handoff {
        /// Registered project name.
        project: String,
        /// Sender agent or developer name.
        #[arg(long)]
        from: String,
        /// Handoff summary of completed state.
        #[arg(long)]
        summary: String,
        /// Optional target recipient agent/developer.
        #[arg(long)]
        to: Option<String>,
        /// Recommended next step.
        #[arg(long)]
        next: Option<String>,
        /// Comma-separated file paths touched.
        #[arg(long, value_delimiter = ',')]
        files: Vec<String>,
        /// Keep active area leases held by `--from` instead of releasing them.
        #[arg(long)]
        keep_leases: bool,
    },
    /// Recall solutions, facts, handoffs, sessions, and commits across all registered projects.
    Recall {
        /// Problem symptom, pattern, or keyword query.
        query: String,
        /// Max hits across sources.
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// Compile a deterministic value-per-token context bundle strictly within `--budget` tokens.
    Pack {
        /// Registered project name.
        project: String,
        /// Target task or engineering goal to optimize context for.
        goal: String,
        /// Strict maximum token budget (128..128000).
        #[arg(long, default_value_t = 4000)]
        budget: usize,
        /// Output only compiled Markdown prompt (ideal for piping into LLMs or clipboards).
        #[arg(long)]
        raw: bool,
        /// Disable KV-cache-friendly ordering (place session/Git header at top instead of tail).
        #[arg(long)]
        no_prefix_stable: bool,
    },
    /// Build a Personalized PageRank RepoMap of symbol outlines strictly within `--budget` tokens.
    Repomap {
        /// Registered project name.
        project: String,
        /// Optional focus query or goal weighting PageRank teleportation.
        #[arg(long)]
        focus: Option<String>,
        /// Maximum token budget for the rendered signature outline.
        #[arg(long, default_value_t = 2048)]
        budget: usize,
        /// Output only compiled RepoMap Markdown.
        #[arg(long)]
        raw: bool,
    },
    /// Procedural memory: playbooks distilled from verified successful sessions, exported as Agent Skills (`vos skill`).
    Skill {
        #[command(subcommand)]
        action: SkillCommands,
    },
    /// Distributable Claude Code plugin (MCP server, hooks, skills) (`vos plugin`).
    Plugin {
        #[command(subcommand)]
        action: PluginCommands,
    },
    /// Claude Code hook entry point: reads the hook JSON on stdin, resolves the project from its `cwd`, never fails.
    Hook {
        #[arg(value_enum)]
        event: CliHookEvent,
    },
    /// Editor integration queries used by the VOS VS Code extension (`vos ide`).
    Ide {
        #[command(subcommand)]
        action: IdeCommands,
    },
    /// Manage hash-anchored negative/friction warnings (`vos friction`).
    Friction {
        #[command(subcommand)]
        action: FrictionCommands,
    },
    /// Share project memory through Git: `.vos/memory.jsonl` with CRDT merge and signed provenance (`vos sync`).
    Sync {
        #[command(subcommand)]
        action: SyncCommands,
    },
    /// Show observed token savings vs full-corpus baseline and execution latency (`vos roi`).
    Roi {
        /// Optional registered project name (omit for global workspace telemetry).
        project: Option<String>,
    },
    /// Learned pack utilities: per-kind Shapley / leave-one-out credit from logged packs and the files changed afterwards (`vos utility`).
    Utility {
        /// Registered project name.
        project: String,
        /// Top items to list by Shapley credit.
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Inspect empirical recovery prediction weights and error rates from completed sessions.
    Calibrate {
        /// Optional registered project name (omit for global workspace calibration).
        project: Option<String>,
    },
    /// Launch the on-demand single-binary local Constellation HUD (or print snapshot with --once).
    Ui {
        /// Port to bind on 127.0.0.1 (0 picks an available ephemeral port).
        #[arg(long, default_value_t = 4173)]
        port: u16,
        /// Do not attempt to auto-open a browser window.
        #[arg(long)]
        no_open: bool,
        /// Render the portfolio Constellation snapshot once and exit immediately.
        #[arg(long)]
        once: bool,
    },
    /// Check declarative architectural guardrails (`vos.rules.toml`) for a project.
    Guard {
        /// Registered project name.
        project: String,
        /// Optional path to `vos.rules.toml` (defaults to `<project_root>/vos.rules.toml`).
        #[arg(long)]
        rules: Option<PathBuf>,
        /// Fail with non-zero exit if any architectural rule is violated.
        #[arg(long)]
        strict: bool,
    },
    /// Detect test files and minimal verification commands impacted by modifying target files.
    AffectedTests {
        /// Registered project name.
        project: String,
        /// Target file paths (defaults to dirty or recently modified files).
        targets: Vec<String>,
    },
    /// Run a pre-edit blast simulation combining dependents, co-changes, facts, leases, and tests.
    Preflight {
        /// Registered project name.
        project: String,
        /// Target file paths (defaults to dirty or recently modified files).
        targets: Vec<String>,
    },
    /// Register a directory as a VOS project, index it, and configure MCP clients.
    Init {
        /// Project directory path (defaults to current working directory).
        path: Option<PathBuf>,
        /// Explicit project name (defaults to directory name).
        #[arg(long)]
        name: Option<String>,
        /// Optional short project description.
        #[arg(long)]
        description: Option<String>,
        /// Skip initial indexing.
        #[arg(long)]
        no_index: bool,
        /// Skip creating .mcp.json and .vscode/mcp.json.
        #[arg(long)]
        no_mcp: bool,
        /// Scaffold Claude Code hooks (.claude/settings.json) and Git post-commit/post-checkout hooks.
        #[arg(long)]
        hooks: bool,
        /// Overwrite existing 'vos' MCP entries or malformed config files.
        #[arg(long)]
        force: bool,
        /// Include files ignored by .gitignore / .vosignore.
        #[arg(long)]
        no_ignore: bool,
        /// Scaffold a coding agent: claude, cursor, copilot, codex or all (repeatable, comma-separated).
        #[arg(long = "agent", value_name = "NAME")]
        agents: Vec<String>,
    },
    /// Watch a registered project or directory in the foreground and re-index on file changes.
    Watch {
        /// Registered project name or directory path (defaults to current directory).
        target: Option<String>,
        /// Project name to associate indexed files with when watching a path.
        #[arg(long)]
        project: Option<String>,
        /// Poll interval in milliseconds.
        #[arg(long, default_value_t = 1500)]
        interval_ms: u64,
        /// Include files ignored by .gitignore / .vosignore.
        #[arg(long)]
        no_ignore: bool,
    },
    /// Manage projects.
    Project {
        #[command(subcommand)]
        action: ProjectCommands,
    },
    /// Idempotently index a file or directory (or all registered projects with --all).
    Index {
        /// File or directory path to index (required unless --all, --scip, or --semantic is specified).
        path: Option<PathBuf>,
        /// Optional project name to associate indexed objects with.
        #[arg(long)]
        project: Option<String>,
        /// Refresh all registered projects using their stored root paths.
        #[arg(long)]
        all: bool,
        /// Include files ignored by .gitignore / .vosignore.
        #[arg(long)]
        no_ignore: bool,
        /// Re-read every file instead of reusing unchanged index tree leaves.
        #[arg(long)]
        full: bool,
        /// Keep running in the foreground and re-index when files change (same as `vos watch`).
        #[arg(long, conflicts_with_all = ["all", "scip", "semantic", "full"])]
        watch: bool,
        /// Poll interval in milliseconds for --watch.
        #[arg(long, default_value_t = 1500, requires = "watch")]
        interval_ms: u64,
        /// Import compiler-accurate SCIP JSON definitions & call edges (`scip print --json`).
        #[arg(long)]
        scip: Option<PathBuf>,
        /// Compute local 384-d `sqlite-vec` chunk embeddings (requires `--features semantic`).
        #[arg(long)]
        semantic: bool,
    },
    /// Query AST or SCIP symbol callers/implementors (or outgoing callees) for a symbol.
    Callers {
        /// Target symbol name (function, struct, trait, class).
        symbol: String,
        /// Registered project name.
        #[arg(long)]
        project: String,
        /// Show outgoing calls/implementations made by `symbol` instead of incoming callers.
        #[arg(long)]
        callees: bool,
        /// Maximum number of edges to display.
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    /// Edit ripple of a symbol: definitions, callers, callees, tests and Git co-change, ranked into an edit set.
    Ripple {
        /// Symbol about to be edited (function, struct, trait, class).
        symbol: String,
        /// Registered project name.
        #[arg(long)]
        project: String,
        /// Maximum number of callers and callees to collect.
        #[arg(long, default_value_t = 25)]
        limit: usize,
    },
    /// Full-text search across indexed objects and chunks (optionally filtered by --tag, --kind, or --since).
    Search {
        /// Search query string (optional when --tag, --kind, or --since is specified).
        query: Option<String>,
        /// Restrict results to a specific project.
        #[arg(long)]
        project: Option<String>,
        /// Filter results by attached tag (works alone or combined with query).
        #[arg(long)]
        tag: Option<String>,
        /// Filter results by object kind (`code`, `note`, `doc`, `config`, `model`, `media`, `other`).
        #[arg(long)]
        kind: Option<CliObjectKind>,
        /// Only return objects modified since `YYYY-MM-DD`, `Nh`, `Nd`, `Nw`, `today`, or `yesterday`.
        #[arg(long)]
        since: Option<String>,
        /// Maximum number of results to display.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Show scoring signals explaining why each hit ranked where it did.
        #[arg(long)]
        explain: bool,
        /// Do not penalize internal search/benchmark configs (e.g. config/*.yaml, tests/*.yaml).
        #[arg(long)]
        include_internal: bool,
        /// Fuse FTS5 BM25 with `sqlite-vec` KNN via Reciprocal Rank Fusion (requires `--features semantic`).
        #[arg(long)]
        semantic: bool,
    },
    /// Show detailed metadata and tags for an object.
    Show {
        /// Object ID, path, or unique title.
        target: String,
        /// Optional project name to disambiguate shared filenames.
        #[arg(long)]
        project: Option<String>,
    },
    /// Attach manual tags to an object.
    Tag {
        /// Object ID, path, or unique title.
        target: String,
        /// Optional project name to disambiguate shared filenames.
        #[arg(long)]
        project: Option<String>,
        /// One or more tags to attach.
        #[arg(required = true)]
        tags: Vec<String>,
    },
    /// Remove manual tags from an object.
    Untag {
        /// Object ID, path, or unique title.
        target: String,
        /// Optional project name to disambiguate shared filenames.
        #[arg(long)]
        project: Option<String>,
        /// One or more tags to remove.
        #[arg(required = true)]
        tags: Vec<String>,
    },
    /// List tags across indexed objects with object counts.
    Tags {
        /// Optional project filter.
        #[arg(long)]
        project: Option<String>,
        /// Maximum number of tags to show.
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Recover current project context (prioritized files, breakdown, recent timeline).
    Context {
        /// Project name.
        project: String,
        /// Maximum number of recent objects and events to show.
        #[arg(long, default_value_t = 8)]
        limit: usize,
        /// Include lockfiles and VCS/editor housekeeping files in recent activity.
        #[arg(long)]
        include_noise: bool,
    },
    /// Show chronological project events grouped by day and event type.
    Timeline {
        /// Project name.
        project: String,
        /// Maximum number of events to show.
        #[arg(long, default_value_t = 30)]
        limit: usize,
        /// Show flat timestamped lines instead of grouping by day.
        #[arg(long)]
        flat: bool,
    },
    /// Show project activity over the last N days grouped by event type.
    Activity {
        /// Project name.
        project: String,
        /// Trailing window in days.
        #[arg(long, default_value_t = 7)]
        days: u32,
        /// Include lockfiles and VCS/editor housekeeping files.
        #[arg(long)]
        include_noise: bool,
    },
    /// Summarize how a project evolved since a given date or relative window (default: 30d).
    Evolution {
        /// Project name.
        project: String,
        /// Cutoff date (`YYYY-MM-DD`) or relative time (`12h`, `30d`, `2w`, `today`, `yesterday`).
        #[arg(long, default_value = "30d")]
        since: String,
    },
    /// Detect documentation drift and roadmap-vs-implementation drift.
    Drift {
        /// Project name (required unless --all is specified).
        project: Option<String>,
        /// Audit drift across all registered projects.
        #[arg(long)]
        all: bool,
    },
    /// Decision-support health, pending work, and risk summary for a project (or all projects with --all).
    Status {
        /// Project name (required unless --all is specified).
        project: Option<String>,
        /// Summarize health, risks, and coverage across all registered projects.
        #[arg(long)]
        all: bool,
    },
    /// Explain a concept deterministically using project docs, code, and `config/concepts.yaml`.
    Explain {
        /// Concept or topic to explain.
        concept: String,
        /// Optional project scope.
        #[arg(long)]
        project: Option<String>,
    },
    /// Show objects modified, added, or deleted since YYYY-MM-DD (or Nd, e.g. 7d).
    ChangedSince {
        /// Cutoff date (`YYYY-MM-DD`) or relative time (`12h`, `7d`, `2w`, `today`, `yesterday`).
        since: String,
        /// Optional project name (positional).
        project: Option<String>,
    },
    /// Unified project kickoff view (resume + recent activity + open questions).
    Start {
        /// Project name.
        project: String,
    },
    /// Actionable continuation briefing combining resume, activity, and why.
    Continue {
        /// Project name.
        project: String,
    },
    /// Summarize where work stopped and suggest starting points to resume a project.
    Resume {
        /// Project name.
        project: String,
    },
    /// Find related files using FTS5 overlap, shared tags, directory proximity, and session timing.
    Related {
        /// Object ID, path, unique title, or topic keyword.
        target: String,
        /// Restrict related results to a specific project.
        #[arg(long)]
        project: Option<String>,
        /// Maximum number of related objects to display.
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Explain why an object matters within its project context.
    Why {
        /// Object ID, path, or title.
        target: String,
        /// Optional project name to disambiguate shared file names.
        #[arg(long)]
        project: Option<String>,
    },
    /// Show non-git activity ownership hotspots and stable areas for a project.
    Ownership {
        /// Project name.
        project: String,
        /// Recency window in days for `Recently Active`.
        #[arg(long, default_value_t = 14)]
        days: u32,
        /// Maximum number of areas to show per section.
        #[arg(long, default_value_t = 8)]
        limit: usize,
    },
    /// Analyze documentation coverage ratio and per-area coverage using relations.
    Coverage {
        /// Project name.
        project: String,
    },
    /// Display deterministic file dependency graph for a project or file.
    Graph {
        /// Project name.
        project: String,
        /// Optional target file (ID, path, or unique title) to root the graph on.
        #[arg(long)]
        target: Option<String>,
        /// Traversal direction (`out`, `in`, or `both`).
        #[arg(long, value_enum, default_value_t = CliGraphDirection::Out)]
        direction: CliGraphDirection,
        /// Maximum traversal depth (1..=5).
        #[arg(long, default_value_t = 2)]
        depth: usize,
        /// Maximum number of top hub nodes when `--target` is omitted.
        #[arg(long, default_value_t = 8)]
        limit: usize,
    },
    /// Capture a point-in-time snapshot of project status, coverage, and risks.
    Snapshot {
        /// Project name (required unless --all is specified).
        project: Option<String>,
        /// Capture snapshots for all registered projects.
        #[arg(long)]
        all: bool,
        /// Optional human-readable snapshot label.
        #[arg(long)]
        label: Option<String>,
    },
    /// List saved project snapshots.
    Snapshots {
        /// Optional project name filter.
        project: Option<String>,
        /// Maximum number of snapshots to display.
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// Compare two saved snapshots, or compare a saved snapshot against live state with --live.
    CompareSnapshot {
        /// Baseline snapshot numeric ID.
        from_id: Option<i64>,
        /// Target snapshot numeric ID (omit when passing --live).
        to_id: Option<i64>,
        /// Compare baseline (or latest snapshot of --project) against live project state.
        #[arg(long)]
        live: bool,
        /// Project name for --live comparison (defaults to baseline snapshot project).
        #[arg(long)]
        project: Option<String>,
    },
    /// Track recovery & work sessions (`start`, `stop`, `list`, `stats`).
    Session {
        #[command(subcommand)]
        action: SessionCommands,
    },
    /// Verify SQLite integrity, FTS5 index parity, relation hygiene, and project root paths.
    Doctor {
        /// Rebuild FTS5 indexes and prune stale relations pointing to deleted objects.
        #[arg(long)]
        repair: bool,
    },
    /// Run quality benchmarks against the current database.
    Benchmark {
        #[command(subcommand)]
        action: BenchmarkCommands,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliObjectKind {
    Code,
    Note,
    Doc,
    Config,
    Model,
    Media,
    Other,
}

impl From<CliObjectKind> for ObjectKind {
    fn from(value: CliObjectKind) -> Self {
        match value {
            CliObjectKind::Code => Self::Code,
            CliObjectKind::Note => Self::Note,
            CliObjectKind::Doc => Self::Doc,
            CliObjectKind::Config => Self::Config,
            CliObjectKind::Model => Self::Model,
            CliObjectKind::Media => Self::Media,
            CliObjectKind::Other => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliGraphDirection {
    Out,
    In,
    Both,
}

impl From<CliGraphDirection> for GraphDirection {
    fn from(value: CliGraphDirection) -> Self {
        match value {
            CliGraphDirection::Out => Self::Outgoing,
            CliGraphDirection::In => Self::Incoming,
            CliGraphDirection::Both => Self::Both,
        }
    }
}

/// Options for appending a Recovery League Log row when stopping a session.
#[derive(Debug, clap::Args)]
struct SessionLogArgs {
    /// Append a Recovery League Log row to this markdown file (requires --quality).
    #[arg(long = "log", requires = "quality")]
    log: Option<PathBuf>,
    /// First command used during recovery (for --log).
    #[arg(long, default_value = "-")]
    first_command: String,
    /// Days the project was paused (for --log); computed automatically when omitted.
    #[arg(long)]
    days_away: Option<String>,
    /// Helpful signals, comma-separated (for --log).
    #[arg(long, default_value = "-")]
    helpful: String,
    /// Ignored or noisy signals, comma-separated (for --log).
    #[arg(long, default_value = "-")]
    ignored: String,
}

#[derive(Debug, Subcommand)]
enum SessionCommands {
    /// Start tracking a recovery/work session for a project (refreshes index by default).
    Start {
        /// Project name.
        project: String,
        /// Optional session kickoff note.
        #[arg(long)]
        note: Option<String>,
        /// Skip automatic re-indexing of the project root before starting the session.
        #[arg(long)]
        no_index: bool,
    },
    /// Stop the currently open work session and summarize modified areas (refreshes index by default).
    Stop {
        /// Optional project name to close a specific project's open session.
        project: Option<String>,
        /// Optional self-reported Recovery Quality score (1..=5).
        #[arg(long)]
        quality: Option<u8>,
        /// Optional closing summary note.
        #[arg(long)]
        note: Option<String>,
        /// Skip automatic re-indexing before closing the session.
        #[arg(long)]
        no_index: bool,
        #[command(flatten)]
        log_opts: Box<SessionLogArgs>,
    },
    /// List recorded work sessions.
    List {
        /// Optional project filter.
        project: Option<String>,
        /// Maximum number of sessions to show.
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// Aggregate session durations, return points, productive areas, and Predicted-vs-Actual stats.
    Stats {
        /// Optional project filter.
        project: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum BenchmarkCommands {
    /// Evaluate Top-1/Top-3/Top-5 search accuracy from a YAML suite.
    Search {
        /// Path to YAML benchmark file.
        #[arg(long, default_value = "tests/search_live.yaml")]
        config: PathBuf,
        /// Persist this run into `benchmark_runs` for regression tracking.
        #[arg(long)]
        save: bool,
        /// Fail with non-zero exit if Top-5 accuracy (%) falls below this threshold.
        #[arg(long)]
        min_top5: Option<f64>,
        /// Fail with non-zero exit if MRR falls below this threshold.
        #[arg(long)]
        min_mrr: Option<f64>,
    },
    /// Show saved benchmark runs over time.
    History {
        /// Maximum number of recent runs to display.
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// Run the frozen gold-context suite; exits non-zero below its thresholds.
    Gold {
        /// Path to the gold suite YAML.
        #[arg(long, default_value = "bench/gold/suite.yaml")]
        suite: PathBuf,
    },
    /// Score VOS against a lexical baseline on an external retrieval dataset
    /// (ContextBench, Agent Retrieval Bench, or native JSONL).
    Retrieval {
        /// Dataset file (JSONL, JSON array, or an object with a records array).
        dataset: PathBuf,
        /// Dataset family: contextbench, agent-retrieval-bench, vibemembench, native.
        #[arg(long, default_value = "native")]
        kind: String,
        /// Registered VOS project whose index answers the queries.
        #[arg(long)]
        project: String,
        /// Repository root (defaults to the project's registered root).
        #[arg(long)]
        root: Option<PathBuf>,
        /// Only keep tasks whose repo field equals this value.
        #[arg(long)]
        repo: Option<String>,
        #[command(flatten)]
        fields: BenchFieldArgs,
        /// Files considered for precision/recall.
        #[arg(long, default_value_t = 5)]
        k: usize,
        /// Token budget for budgeted yield.
        #[arg(long, default_value_t = 4000)]
        budget: usize,
        #[command(flatten)]
        bootstrap: BootstrapArgs,
    },
    /// Run every task with memory ON and OFF through an external agent command.
    /// VOS makes no LLM calls; the command reports each outcome.
    Run {
        /// Task file (JSONL, JSON array, or an object with a records array).
        tasks: PathBuf,
        /// External agent command line. Placeholders: {task_id} {workdir}
        /// {seed} {budget} {memory} {prompt_file}.
        #[arg(long)]
        agent: String,
        /// Dataset family: vibemembench, contextbench, agent-retrieval-bench, native.
        #[arg(long, default_value = "vibemembench")]
        kind: String,
        #[command(flatten)]
        fields: BenchFieldArgs,
        /// Seed passed to both arms.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Token budget passed to both arms.
        #[arg(long, default_value_t = 200_000)]
        budget: u64,
        /// Base working directory (each task uses <workdir>/<task_id> if it exists).
        #[arg(long, default_value = ".")]
        workdir: PathBuf,
        /// Output directory for prompts and on.jsonl / off.jsonl.
        #[arg(long, default_value = "bench/out")]
        out: PathBuf,
        /// Run at most this many tasks.
        #[arg(long)]
        limit: Option<usize>,
        #[command(flatten)]
        bootstrap: BootstrapArgs,
    },
    /// Compare recorded ON and OFF outcome files with a paired bootstrap CI.
    Paired {
        /// Outcomes with memory ON (JSONL or JSON array of {task_id, resolved, score?}).
        #[arg(long)]
        on: PathBuf,
        /// Outcomes with memory OFF.
        #[arg(long)]
        off: PathBuf,
        /// Agent label recorded in the report.
        #[arg(long, default_value = "unspecified")]
        agent: String,
        /// Seed both arms used.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Token budget both arms used.
        #[arg(long, default_value_t = 0)]
        budget: u64,
        #[command(flatten)]
        bootstrap: BootstrapArgs,
    },
}

#[derive(Debug, clap::Args)]
struct BenchFieldArgs {
    /// Override the record field used as the task id.
    #[arg(long)]
    id_field: Option<String>,
    /// Override the record field used as the query / instruction.
    #[arg(long)]
    query_field: Option<String>,
    /// Override the record field holding gold files.
    #[arg(long)]
    gold_field: Option<String>,
    /// Override the record field holding the repository name.
    #[arg(long)]
    repo_field: Option<String>,
}

#[derive(Debug, clap::Args)]
struct BootstrapArgs {
    /// Bootstrap resamples.
    #[arg(long, default_value_t = 10_000)]
    resamples: usize,
    /// Confidence level for the interval.
    #[arg(long, default_value_t = 0.95)]
    confidence: f64,
    /// Bootstrap seed.
    #[arg(long, default_value_t = 0x5EED_0B05)]
    bootstrap_seed: u64,
}

impl BenchFieldArgs {
    fn into_overrides(self) -> vos_bench::dataset::FieldOverrides {
        vos_bench::dataset::FieldOverrides {
            id: self.id_field,
            query: self.query_field,
            gold: self.gold_field,
            repo: self.repo_field,
        }
    }
}

impl BootstrapArgs {
    fn into_config(self) -> vos_bench::stats::BootstrapConfig {
        vos_bench::stats::BootstrapConfig {
            resamples: self.resamples,
            confidence: self.confidence,
            seed: self.bootstrap_seed,
        }
    }
}

#[derive(Debug, Subcommand)]
enum FactCommands {
    /// Add an engineering fact (optionally anchored to a file hash and symbol).
    /// User-added facts are verified; `--proposed` records an unverified agent claim.
    Add {
        /// Fact statement to remember.
        text: String,
        /// Optional registered project name.
        #[arg(long)]
        project: Option<String>,
        /// Optional file target to anchor with its current SHA-256 content_hash.
        #[arg(long)]
        file: Option<String>,
        /// Optional symbol name inside `--file`.
        #[arg(long)]
        symbol: Option<String>,
        /// Author or agent name.
        #[arg(long)]
        author: Option<String>,
        /// Record as proposed: kept out of context packs until `vos fact verify`.
        #[arg(long)]
        proposed: bool,
        /// Record an explicit rule; rules may be phrased as directives ("never ...").
        #[arg(long)]
        rule: bool,
    },
    /// List stale, proposed, and active project facts.
    List {
        /// Optional project filter.
        project: Option<String>,
        /// Include archived facts.
        #[arg(long)]
        all: bool,
        /// Max facts to display.
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Verify a proposed or stale fact, refreshing its anchored file hash.
    Verify {
        /// Fact ID (e.g. fact_...).
        id: String,
        /// What verified it, e.g. `test:cargo test -p core`, `commit:<sha>`, `user`.
        #[arg(long, default_value = vos_store::USER_EVIDENCE)]
        evidence: String,
    },
    /// Archive a fact cleanly.
    Archive {
        /// Fact ID (e.g. fact_...).
        id: String,
    },
}

#[derive(Debug, Subcommand)]
enum SkillCommands {
    /// List playbooks distilled from sessions that ended with changes and quality >= `--min-quality`.
    List {
        /// Registered project name.
        project: String,
        /// Successful sessions an area needs before it gets a playbook.
        #[arg(long, default_value_t = 2)]
        min_sessions: usize,
        /// Minimum session recovery quality (1-5).
        #[arg(long, default_value_t = 4)]
        min_quality: u8,
    },
    /// Write playbooks as `<out>/<name>/SKILL.md` (default `<project root>/.claude/skills`); user-authored files are never overwritten.
    Export {
        /// Registered project name.
        project: String,
        /// Output directory.
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = 2)]
        min_sessions: usize,
        #[arg(long, default_value_t = 4)]
        min_quality: u8,
    },
    /// Count stored memory per class (episodic, semantic, procedural).
    Taxonomy {
        /// Registered project name.
        project: String,
    },
}

#[derive(Debug, Subcommand)]
enum IdeCommands {
    /// Status-bar summary for the registered project containing PATH: open session, token ROI, friction count.
    Status {
        /// File or folder inside a registered project (defaults to the current directory).
        path: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum PluginCommands {
    /// Write a Claude Code plugin marketplace (`vos` plugin: MCP, SessionStart/PostToolUse hooks, skills).
    Export {
        /// Marketplace output directory.
        #[arg(long, default_value = "vos-plugin")]
        out: PathBuf,
        /// Also bundle this project's procedural playbooks as plugin skills.
        #[arg(long)]
        project: Option<String>,
        /// Refresh files previously generated by VOS (user-authored files are never touched).
        #[arg(long)]
        force: bool,
        #[arg(long, default_value_t = 2)]
        min_sessions: usize,
        #[arg(long, default_value_t = 4)]
        min_quality: u8,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliHookEvent {
    /// `SessionStart`: print the `vos continue` briefing as additional context.
    SessionStart,
    /// `PostToolUse` on edit tools: re-index the edited file.
    PostEdit,
}

#[derive(Debug, Subcommand)]
enum FrictionCommands {
    /// Record or reinforce a friction warning against a recurring bug/anti-pattern.
    Add {
        /// Registered project name.
        project: String,
        /// Observed bug symptom or failure mode.
        #[arg(long)]
        symptom: String,
        /// Action or pattern to avoid.
        #[arg(long)]
        avoid: String,
        /// Recommended workaround or fix.
        #[arg(long)]
        resolution: Option<String>,
        /// Optional file path to SHA-256 anchor this warning.
        #[arg(long)]
        file: Option<String>,
        /// Optional symbol name inside `--file`.
        #[arg(long)]
        symbol: Option<String>,
    },
    /// List friction warnings ordered by confidence.
    List {
        /// Filter by project name.
        #[arg(long)]
        project: Option<String>,
        /// Include dismissed/archived entries.
        #[arg(long)]
        all: bool,
        /// Max entries to show.
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
    /// Confirm an active or stale friction warning and raise its confidence.
    Confirm {
        /// Friction ID (`fric_...`).
        id: String,
    },
    /// Dismiss and archive a friction warning.
    Dismiss {
        /// Friction ID (`fric_...`).
        id: String,
    },
}

#[derive(Debug, Subcommand)]
enum SyncCommands {
    /// Merge project facts, frictions, and handoffs into `.vos/memory.jsonl` (archived records become tombstones).
    Export {
        /// Registered project name.
        project: String,
        /// Optional output JSONL path (defaults to `<root>/.vos/memory.jsonl`).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Sign changed records with Git's SSH signing key (`gpg.format=ssh`, `user.signingkey`).
        #[arg(long)]
        sign: bool,
        /// Sign changed records with this SSH key (private key path, or public key held by ssh-agent).
        #[arg(long, value_name = "KEY")]
        sign_key: Option<String>,
        /// Signer identity recorded in provenance (defaults to Git `user.email`).
        #[arg(long)]
        signer: Option<String>,
    },
    /// CRDT-merge `.vos/memory.jsonl` into the local VOS database (newer versions win).
    Import {
        /// Registered project name.
        project: String,
        /// Optional source JSONL path (defaults to `<root>/.vos/memory.jsonl`).
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Check content hashes and SSH signatures of every record in `.vos/memory.jsonl`.
    Verify {
        /// Registered project name.
        project: String,
        /// Optional sync file path (defaults to `<root>/.vos/memory.jsonl`).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Git-style allowed_signers file (defaults to `allowed_signers` next to the sync file).
        #[arg(long)]
        allowed_signers: Option<PathBuf>,
    },
    /// Register the `vos` Git merge driver for `.vos/memory.jsonl` in the project repository.
    Setup {
        /// Registered project name.
        project: String,
    },
    /// Git merge driver entry point (`%O %A %B`); merges THEIRS into OURS in place.
    #[command(hide = true)]
    MergeDriver {
        /// Common ancestor (unused: the merge is a join).
        base: PathBuf,
        /// Our version; receives the merged result.
        ours: PathBuf,
        /// Their version.
        theirs: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum ProjectCommands {
    /// Create a new project bound to a root directory.
    Create {
        /// Unique project name.
        name: String,
        /// Root directory path on disk.
        path: PathBuf,
        /// Optional short description.
        #[arg(long)]
        description: Option<String>,
    },
    /// List all projects.
    List,
    /// Update a project's name, root directory, or description while preserving history.
    Update {
        /// Current registered project name.
        name: String,
        /// New project name.
        #[arg(long)]
        rename: Option<String>,
        /// New root directory path on disk.
        #[arg(long)]
        path: Option<PathBuf>,
        /// New description (pass empty string to clear).
        #[arg(long)]
        description: Option<String>,
    },
    /// Remove a project and all its indexed objects, snapshots, and sessions from the database.
    Remove {
        /// Registered project name.
        name: String,
    },
}

fn main() -> Result<()> {
    // The derived clap command tree is large; debug builds exceed the default 1 MiB
    // Windows main-thread stack, so run the CLI on a thread with an explicit stack size.
    std::thread::Builder::new()
        .name("vos-main".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(run)
        .context("failed to spawn the CLI thread")?
        .join()
        .map_err(|_| anyhow::anyhow!("CLI thread panicked"))?
}

fn run() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    COMPACT_JSON.store(cli.compact, Ordering::Relaxed);
    let json_errors = cli.json && !matches!(cli.command, Commands::Mcp { .. });
    if let Err(err) = execute_cli(cli) {
        if json_errors {
            let payload = serde_json::json!({ "error": format!("{err:#}") });
            let _ = eprint_json(&payload);
            std::process::exit(1);
        }
        return Err(err);
    }
    Ok(())
}

fn handle_sync(store: &mut Store, action: SyncCommands, json: bool) -> Result<()> {
    match action {
        SyncCommands::Export {
            project,
            path,
            sign,
            sign_key,
            signer,
        } => {
            let root = store.project_sync_root(&project).ok();
            let signer = vos_store::SyncSigner::resolve(root.as_deref(), signer.as_deref(), sign_key.as_deref(), sign)?;
            let rep = store.export_project_sync_with(&project, path.as_deref(), &signer)?;
            if json {
                return print_json(&rep);
            }
            println!(
                "Exported {} fact(s), {} friction(s), {} handoff(s) -> {} ({} changed, {} signed by {})",
                rep.facts_count,
                rep.frictions_count,
                rep.handoffs_count,
                rep.sync_path,
                rep.updated_count,
                rep.signed_count,
                signer.signer
            );
        }
        SyncCommands::Import { project, path } => {
            let rep = store.import_project_sync(&project, path.as_deref())?;
            if json {
                return print_json(&rep);
            }
            println!(
                "Imported {} new, {} updated, {} unchanged record(s) from {}",
                rep.imported_count, rep.updated_count, rep.skipped_count, rep.sync_path
            );
        }
        SyncCommands::Verify {
            project,
            path,
            allowed_signers,
        } => {
            let rep = store.verify_project_sync(&project, path.as_deref(), allowed_signers.as_deref())?;
            if json {
                print_json(&rep)?;
            } else {
                println!(
                    "{}: {} record(s), {} verified, {} unsigned, {} invalid (allowed_signers: {})",
                    rep.sync_path,
                    rep.records,
                    rep.verified,
                    rep.unsigned,
                    rep.invalid,
                    rep.allowed_signers.as_deref().unwrap_or("none")
                );
                for issue in &rep.issues {
                    println!("  {} {}: {}", issue.kind, issue.id, issue.problem);
                }
            }
            if rep.invalid > 0 {
                anyhow::bail!("{} sync record(s) failed verification", rep.invalid);
            }
        }
        SyncCommands::Setup { project } => {
            let root = store.project_sync_root(&project)?;
            let exe = std::env::current_exe()?;
            let rep = vos_store::setup_sync_git(&root, &exe)?;
            if json {
                return print_json(&rep);
            }
            println!(
                "{} .gitattributes; merge.vos.driver = {}",
                if rep.gitattributes_updated { "Updated" } else { "Kept" },
                rep.merge_driver
            );
            if let Some(w) = &rep.warning {
                println!("Warning: {w}");
            }
        }
        SyncCommands::MergeDriver { ours, theirs, .. } => {
            let rep = vos_store::merge_sync_files(&ours, &theirs)?;
            if json {
                return print_json(&rep);
            }
        }
    }
    Ok(())
}

fn execute_cli(cli: Cli) -> Result<()> {
    let db_path = cli.db.unwrap_or_else(default_db_path);
    if let Commands::Hook { event } = cli.command {
        run_hook(&db_path, event, cli.json);
        return Ok(());
    }
    if let Commands::Sync {
        action: SyncCommands::MergeDriver { ours, theirs, .. },
    } = &cli.command
    {
        let report = vos_store::merge_sync_files(ours, theirs)?;
        if cli.json {
            return print_json(&report);
        }
        return Ok(());
    }
    let mut store = Store::open(&db_path)?;

    let experimental = cli.experimental;
    let json = cli.json;
    match cli.command {
        Commands::Mcp {
            profile,
            http,
            token,
        } => {
            if let Some(bind_addr) = http {
                let effective_token = token
                    .or_else(|| std::env::var("VOS_MCP_TOKEN").ok())
                    .filter(|v| !v.trim().is_empty());
                vos_mcp::serve_http(
                    &mut store,
                    vos_mcp::HttpMcpOptions {
                        bind_addr: &bind_addr,
                        profile: profile.into(),
                        bearer_token: effective_token.as_deref(),
                    },
                )?;
            } else {
                vos_mcp::serve_stdio_with_profile(&mut store, profile.into())?;
            }
        }
        Commands::Fact { action } => handle_fact(&mut store, action, json)?,
        Commands::Claim {
            project,
            area,
            agent,
            ttl_mins,
            note,
        } => {
            let lease = store.claim_area(&project, &area, &agent, ttl_mins, note.as_deref())?;
            if json {
                return print_json(&lease);
            }
            println!(
                "Claimed area '{}' in {} by {} until {} ({})",
                lease.area,
                lease.project_name,
                lease.agent_id,
                format_day(lease.expires_at),
                lease.id
            );
        }
        Commands::Release {
            project,
            area,
            agent,
        } => {
            let released = store.release_area(&project, area.as_deref(), agent.as_deref())?;
            if json {
                return print_json(&serde_json::json!({ "released": released }));
            }
            println!("Released {released} lease(s) in {project}.");
        }
        Commands::Handoff {
            project,
            from,
            summary,
            to,
            next,
            files,
            keep_leases,
        } => {
            let hoff = store.record_handoff(HandoffInput {
                project_name: &project,
                from_agent: &from,
                to_agent: to.as_deref(),
                summary: &summary,
                next_step: next.as_deref(),
                files: &files,
                release_leases: !keep_leases,
            })?;
            if json {
                return print_json(&hoff);
            }
            println!(
                "Recorded handoff {} ({} -> {}) for {}",
                hoff.id,
                hoff.from_agent,
                hoff.to_agent.as_deref().unwrap_or("anyone"),
                hoff.project_name
            );
        }
        Commands::Recall { query, limit } => {
            let recall = store.recall_solutions(&query, limit)?;
            if json {
                return print_json(&recall);
            }
            if recall.no_relevant_memory {
                println!(
                    "No relevant memory for \"{query}\" (best query-term coverage {:.2}).",
                    recall.best_term_coverage
                );
            } else {
                for (idx, hit) in recall.hits.iter().enumerate() {
                    let stale = if hit.is_stale == Some(true) { " [STALE]" } else { "" };
                    println!(
                        "{}. [{} | {}]{stale} {} ({})",
                        idx + 1,
                        hit.source,
                        hit.project_name.as_deref().unwrap_or("-"),
                        hit.title,
                        hit.ref_id
                    );
                    println!("   {}", hit.excerpt);
                }
            }
        }
        Commands::Pack {
            project,
            goal,
            budget,
            raw,
            no_prefix_stable,
        } => {
            let pack = store.compile_context_pack_with_options(
                &project,
                &goal,
                budget,
                !no_prefix_stable,
            )?;
            if json {
                return print_json(&pack);
            }
            if raw {
                print!("{}", pack.rendered_markdown);
            } else {
                println!(
                    "Context Pack `{}` | {}/{} tokens ({:.1}%, stable={}t, volatile={}t) | {} item(s) ({} omitted)",
                    pack.project_name,
                    pack.used_tokens,
                    pack.token_budget,
                    pack.utilization_ratio * 100.0,
                    pack.cache_stable_tokens,
                    pack.volatile_tokens,
                    pack.items_selected,
                    pack.omitted_count
                );
                if let Some(hash) = &pack.prefix_hash {
                    println!(
                        "Stable prefix: {hash} (cache for {}s)",
                        pack.prefix_ttl_ms / 1000
                    );
                }
                println!("{}", pack.rendered_markdown);
            }
        }
        Commands::Repomap {
            project,
            focus,
            budget,
            raw,
        } => {
            let map = store.build_repomap(&project, focus.as_deref(), budget)?;
            if json {
                return print_json(&map);
            }
            if raw {
                print!("{}", map.rendered_markdown);
            } else {
                println!(
                    "RepoMap `{}` | {}/{} tokens | {} file(s) across {} nodes",
                    map.project_name,
                    map.used_tokens,
                    map.token_budget,
                    map.entries.len(),
                    map.total_nodes
                );
                print!("{}", map.rendered_markdown);
            }
        }
        Commands::Skill { action } => handle_skill(&store, action, json)?,
        Commands::Plugin { action } => handle_plugin(&store, action, json)?,
        Commands::Hook { .. } => {}
        Commands::Ide { action } => handle_ide(&store, action, json)?,
        Commands::Friction { action } => handle_friction(&mut store, action, json)?,
        Commands::Sync { action } => handle_sync(&mut store, action, json)?,
        Commands::Utility { project, limit } => {
            let report = store.pack_utility_report(&project, limit)?;
            if json {
                return print_json(&report);
            }
            println!(
                "VOS pack utilities ({}): {} pack(s) logged, {} with an outcome (window {}s) | factors {}",
                report.project_name,
                report.packs_logged,
                report.packs_with_outcome,
                report.outcome_window_secs,
                if report.active {
                    "active".to_string()
                } else {
                    format!("inactive (need {} packs with an outcome)", report.min_packs)
                }
            );
            for k in &report.kinds {
                println!(
                    "  {:<12} items {:>4} | shapley {:>7.3} (mean {:.3}) | loo {:>7.3} | factor {:.3}{}",
                    k.kind,
                    k.items,
                    k.shapley_total,
                    k.mean_shapley,
                    k.loo_total,
                    k.factor,
                    if k.learnable { "" } else { " (fixed)" }
                );
            }
            if !report.items.is_empty() {
                println!("Top items:");
                for i in &report.items {
                    println!(
                        "  {} [{}] packs {} | shapley {:.3} | loo {:.3}",
                        i.item_id, i.kind, i.packs, i.shapley_total, i.loo_total
                    );
                }
            }
        }
        Commands::Roi { project } => {
            let report = store.roi_report(project.as_deref())?;
            if json {
                return print_json(&report);
            }
            println!(
                "VOS Token & Latency ROI ({}): {} call(s) | saved {} / {} tokens ({:.1}%) | avg {:.1}ms",
                report.project_filter.as_deref().unwrap_or("global"),
                report.total_calls,
                report.total_saved_tokens,
                report.total_baseline_tokens,
                report.savings_ratio * 100.0,
                report.avg_latency_ms
            );
            for row in &report.by_command {
                println!(
                    "  - {:<12} calls:{:>3} | saved:{:>7}t | emitted:{:>6}t | avg {:.1}ms",
                    row.command, row.calls, row.saved_tokens, row.emitted_tokens, row.avg_latency_ms
                );
            }
        }
        Commands::Calibrate { project } => {
            let report = store.calibrate_recovery(project.as_deref())?;
            if json {
                return print_json(&report);
            }
            println!(
                "Recovery Calibration ({}): {} scored session(s) | avg_dur: {:.1}s | avg_quality: {:.2}/5.0",
                report.project_filter.as_deref().unwrap_or("global"),
                report.total_scored_sessions,
                report.avg_duration_secs,
                report.avg_quality
            );
            println!(
                "  False alarms: {:.0}% | Missed difficulty: {:.0}%",
                report.false_alarm_rate * 100.0,
                report.missed_difficulty_rate * 100.0
            );
            println!(
                "  Weights: inact={:.2}x cov={:.2}x risk={:.2}x q={:.2}x size={:.2}x dirty=+{}",
                report.weights.inactivity_multiplier,
                report.weights.coverage_multiplier,
                report.weights.risk_multiplier,
                report.weights.open_questions_multiplier,
                report.weights.size_multiplier,
                report.weights.dirty_git_bonus
            );
            for note in &report.notes {
                println!("  - {note}");
            }
        }
        Commands::Ui {
            port,
            no_open,
            once,
        } => {
            if once {
                let portfolio = store.constellation_portfolio()?;
                if json {
                    return print_json(&portfolio);
                }
                print!("{}", render_constellation_ascii(&portfolio));
            } else {
                ui::run_constellation_server(&mut store, port, !no_open)?;
            }
        }
        Commands::Guard {
            project,
            rules,
            strict,
        } => {
            let report = store.check_guard_rules(&project, rules.as_deref())?;
            if json {
                print_json(&report)?;
            } else if report.passed {
                println!(
                    "PASS: {} ({} rule(s) checked via {}, 0 violations)",
                    report.project_name, report.rules_checked, report.rules_path
                );
            } else {
                println!(
                    "FAIL: {} ({} violation(s) across {} rule(s) via {}):",
                    report.project_name,
                    report.violations.len(),
                    report.rules_checked,
                    report.rules_path
                );
                for v in &report.violations {
                    println!("  - [{}] {} ({}): {}", v.rule, v.from_path, v.kind, v.violation);
                    if let Some(reason) = &v.reason {
                        println!("      reason: {reason}");
                    }
                }
            }
            if strict && !report.passed {
                anyhow::bail!(
                    "guard check failed for `{}` with {} violation(s)",
                    report.project_name,
                    report.violations.len()
                );
            }
        }
        Commands::AffectedTests { project, targets } => {
            let report = store.affected_tests(&project, &targets)?;
            if json {
                return print_json(&report);
            }
            println!(
                "Affected tests for {} (targets: {}):",
                report.project_name,
                if report.targets.is_empty() {
                    "none".to_string()
                } else {
                    report.targets.join(", ")
                }
            );
            if report.affected_tests.is_empty() {
                println!("  No impacted test files detected.");
            } else {
                for t in &report.affected_tests {
                    println!("  - [depth {}] {} -- {}", t.distance, t.path, t.reason);
                }
            }
            if !report.suggested_commands.is_empty() {
                println!("Suggested commands:");
                for cmd in &report.suggested_commands {
                    println!("  {cmd}");
                }
            }
        }
        Commands::Preflight { project, targets } => {
            let report = store.preflight(&project, &targets)?;
            if json {
                return print_json(&report);
            }
            println!(
                "Preflight for {} (targets: {}):",
                report.project_name,
                if report.targets.is_empty() {
                    "none".to_string()
                } else {
                    report.targets.join(", ")
                }
            );
            println!(
                "  Blast: {} direct dependent(s), {} transitive dependent(s)",
                report.direct_dependents.len(),
                report.transitive_dependents.len()
            );
            for d in report.direct_dependents.iter().take(12) {
                println!("    <- {d}");
            }
            if !report.co_change_partners.is_empty() {
                println!("  Co-change partners:");
                for p in &report.co_change_partners {
                    println!(
                        "    - {} ({} commits, ratio {:.2})",
                        p.path, p.co_commits, p.coupling_ratio
                    );
                }
            }
            if !report.anchored_facts.is_empty() {
                println!("  Anchored facts:");
                for f in &report.anchored_facts {
                    println!("    - [{:?}] {}", f.status, f.fact_text);
                }
            }
            if !report.symbol_callers.is_empty() {
                println!("  Symbol callers / implementors:");
                for sc in report.symbol_callers.iter().take(12) {
                    println!(
                        "    - {}:{} `{}` --({})--> `{}`",
                        sc.from_path, sc.line_no, sc.from_symbol, sc.edge_kind, sc.to_symbol
                    );
                }
            }
            if !report.frictions.is_empty() {
                println!("  Friction warnings (avoid):");
                for fr in &report.frictions {
                    println!(
                        "    - [{:?} c={:.2}] {} (symptom: {})",
                        fr.status, fr.confidence, fr.avoid_pattern, fr.symptom
                    );
                }
            }
            if !report.active_leases.is_empty() {
                println!("  Active leases (warning):");
                for l in &report.active_leases {
                    println!("    - {} held by {}", l.area, l.agent_id);
                }
            }
            if !report.open_questions.is_empty() {
                println!("  Open questions:");
                for q in &report.open_questions {
                    println!("    - {q}");
                }
            }
            if !report.affected_tests.is_empty() {
                println!("  Affected tests: {}", report.affected_tests.len());
                for t in report.affected_tests.iter().take(10) {
                    println!("    - [d{}] {} ({})", t.distance, t.path, t.reason);
                }
            }
            if !report.suggested_commands.is_empty() {
                println!("  Suggested commands:");
                for cmd in &report.suggested_commands {
                    println!("    {cmd}");
                }
            }
        }
        Commands::Archaeology {
            target,
            project,
            limit,
        } => {
            let report = store.project_archaeology(&target, project.as_deref(), limit)?;
            if json {
                return print_json(&report);
            }
            println!(
                "Archaeology: {} ({})",
                report.path,
                report.project_name.as_deref().unwrap_or("-")
            );
            println!("\nCommits ({} sampled):", report.total_commits_sampled);
            if report.commits.is_empty() {
                println!("  (none)");
            } else {
                for c in &report.commits {
                    println!(
                        "  - {} {} ({}) — {}",
                        c.hash,
                        format_day(c.timestamp),
                        c.author,
                        c.subject
                    );
                }
            }
            println!("\nTemporal co-change partners:");
            if report.co_change_partners.is_empty() {
                println!("  (none)");
            } else {
                for p in &report.co_change_partners {
                    let link_state = if p.has_static_relation {
                        "static-linked"
                    } else {
                        "HIDDEN COUPLING"
                    };
                    println!(
                        "  - {} [{}] ({}/{} commits, {:.0}% | {})",
                        p.path,
                        p.kind,
                        p.co_commits,
                        p.target_commits,
                        p.coupling_ratio * 100.0,
                        link_state
                    );
                }
            }
            if !report.doc_references.is_empty() {
                println!("\nReferenced in docs:");
                for d in &report.doc_references {
                    println!("  - {d}");
                }
            }
            if !report.related_sessions.is_empty() {
                println!("\nRelated work sessions:");
                for s in &report.related_sessions {
                    println!(
                        "  - {} | note: {}",
                        s.id,
                        s.stop_note.as_deref().or(s.start_note.as_deref()).unwrap_or("-")
                    );
                }
            }
        }
        Commands::Slice {
            target,
            project,
            symbol,
            lines,
        } => {
            let (start_line, end_line) = parse_line_range_arg(lines.as_deref())?;
            let slice = store.slice_object(
                &target,
                project.as_deref(),
                symbol.as_deref(),
                start_line,
                end_line,
            )?;
            if json {
                return print_json(&slice);
            }
            println!(
                "Slice: {} ({} lines | range: {}..={}{})",
                slice.path,
                slice.total_lines,
                slice.start_line,
                slice.end_line,
                slice
                    .matched_symbol
                    .as_deref()
                    .map(|s| format!(" | symbol: {s}"))
                    .unwrap_or_default()
            );
            if let Some(ref content) = slice.content {
                println!("\n{content}");
            } else {
                println!("\nSymbols ({}):", slice.symbols.len());
                for sym in &slice.symbols {
                    println!(
                        "  {:>4}..={:<4} [{}] {} — {}",
                        sym.start_line, sym.end_line, sym.kind, sym.name, sym.signature
                    );
                }
            }
        }
        Commands::Symbols {
            query,
            file,
            project,
            limit,
        } => {
            let syms = if let Some(ref target_file) = file {
                store.list_file_symbols(target_file, project.as_deref())?
            } else if let Some(ref q) = query {
                store.search_symbols(q, project.as_deref(), limit)?
            } else {
                return Err(anyhow::anyhow!("provide a symbol <QUERY> or --file <TARGET>"));
            };
            if json {
                return print_json(&syms);
            }
            if syms.is_empty() {
                println!("No matching symbols found.");
            } else {
                for sym in &syms {
                    println!(
                        "{}:{}-{} [{}] {} — {}",
                        sym.path, sym.start_line, sym.end_line, sym.kind, sym.name, sym.signature
                    );
                }
            }
        }
        Commands::Watch {
            target,
            project,
            interval_ms,
            no_ignore,
        } => {
            let (watch_root, proj_name) = resolve_watch_target(&store, target.as_deref(), project)?;
            run_watch(&mut store, &watch_root, proj_name.as_deref(), interval_ms, no_ignore, json)?;
        }
        Commands::Init {
            path,
            name,
            description,
            no_index,
            no_mcp,
            hooks,
            force,
            no_ignore,
            agents,
        } => {
            let agents = vos_indexer::AgentTarget::parse_list(&agents)?;
            let target_dir = path.unwrap_or_else(|| PathBuf::from("."));
            let report = init_project(
                &mut store,
                InitOptions {
                    path: &target_dir,
                    name: name.as_deref(),
                    description: description.as_deref(),
                    index: !no_index,
                    no_ignore,
                    setup_mcp: !no_mcp,
                    install_hooks: hooks,
                    force,
                    agents,
                },
            )?;
            let json_report = JsonInitReport {
                project: &report.project,
                project_created: report.project_created,
                index_report: report.index_report.as_ref().map(JsonIndexReport::from),
                mcp_configs: &report.mcp_configs,
                hook_configs: &report.hook_configs,
                agent_configs: &report.agent_configs,
            };
            if json {
                return print_json(&json_report);
            }
            let status_label = if report.project_created {
                "created"
            } else {
                "existing"
            };
            println!(
                "Project:   {} ({status_label})",
                report.project.name
            );
            if let Some(root) = report.project.root_path.as_deref() {
                println!("Root:      {root}");
            }
            if let Some(idx) = report.index_report {
                println!(
                    "Indexed:   {} scanned (added: {}, modified: {}, unchanged: {}, relations: {})",
                    idx.scanned, idx.added, idx.modified, idx.unchanged, idx.relations
                );
            }
            if !report.mcp_configs.is_empty() {
                println!("MCP setup:");
                for cfg in &report.mcp_configs {
                    println!("  - {} [{}]", cfg.path, cfg.status);
                }
            }
            if !report.hook_configs.is_empty() {
                println!("Hook setup:");
                for cfg in &report.hook_configs {
                    println!("  - {} [{}]", cfg.path, cfg.status);
                }
            }
            if !report.agent_configs.is_empty() {
                println!("Agent setup:");
                for cfg in &report.agent_configs {
                    println!("  - {} [{}]", cfg.path, cfg.status);
                }
            }
        }
        Commands::Project { action } => handle_project(&mut store, action, json)?,
        Commands::Index {
            path,
            project,
            all,
            no_ignore,
            full,
            watch,
            interval_ms,
            scip,
            semantic,
        } => {
            if watch {
                let target = path.unwrap_or_else(|| PathBuf::from("."));
                run_watch(&mut store, &target, project.as_deref(), interval_ms, no_ignore, json)?;
            } else if let Some(scip_path) = scip {
                let proj_name = project
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("--scip requires --project <NAME>"))?;
                let rep = store.import_scip_json(proj_name, &scip_path)?;
                if json {
                    return print_json(&rep);
                }
                println!(
                    "Imported SCIP `{}` into {}: {} doc(s), {} symbol(s), {} edge(s)",
                    rep.scip_path, rep.project_name, rep.documents_scanned, rep.symbols_upserted, rep.edges_upserted
                );
            } else if all {
                let batch = index_all_projects(&mut store, IndexOptions { no_ignore, full })?;
                if semantic {
                    let sem = store.index_semantic_vectors(None)?;
                    if json {
                        return print_json(&serde_json::json!({ "index": batch, "semantic": sem }));
                    }
                    print_all_index_report(&batch);
                    println!(
                        "Semantic:  {} chunk(s) embedded via {} ({}d)",
                        sem.chunks_embedded, sem.backend, sem.dims
                    );
                    return Ok(());
                }
                if json {
                    return print_json(&batch);
                }
                print_all_index_report(&batch);
            } else if semantic && path.is_none() {
                let sem = store.index_semantic_vectors(project.as_deref())?;
                if json {
                    return print_json(&sem);
                }
                println!(
                    "Semantic: {} chunk(s) embedded via {} ({}d)",
                    sem.chunks_embedded, sem.backend, sem.dims
                );
            } else {
                let target_path =
                    path.ok_or_else(|| anyhow::anyhow!("provide a path to index or pass --all"))?;
                let report = index_path_with_options(
                    &mut store,
                    &target_path,
                    project.as_deref(),
                    IndexOptions { no_ignore, full },
                )?;
                if semantic {
                    let sem = store.index_semantic_vectors(project.as_deref())?;
                    if json {
                        return print_json(&serde_json::json!({
                            "index": JsonIndexReport::from(&report),
                            "semantic": sem,
                        }));
                    }
                    println!("Scanned:   {}", report.scanned);
                    println!(
                        "Semantic:  {} chunk(s) embedded via {} ({}d)",
                        sem.chunks_embedded, sem.backend, sem.dims
                    );
                    return Ok(());
                }
                if json {
                    return print_json(&JsonIndexReport::from(&report));
                }
                println!("Scanned:   {}", report.scanned);
                println!(
                    "Updated:   {} (added: {}, modified: {}, restored: {})",
                    report.added + report.modified + report.restored,
                    report.added,
                    report.modified,
                    report.restored
                );
                println!(
                    "Unchanged: {} (reused without reading: {})",
                    report.unchanged, report.reused
                );
                println!("Deleted:   {}", report.deleted);
                println!("Relations: {}", report.relations);
                if report.skipped > 0 {
                    println!("Skipped:   {}", report.skipped);
                }
                println!("Dirs:      {} changed", report.changed_dirs);
                if !report.root_hash.is_empty() {
                    println!("Root hash: {}", report.root_hash);
                }
                println!("Elapsed:   {:.2}s", report.elapsed.as_secs_f64());
            }
        }
        Commands::Callers {
            symbol,
            project,
            callees,
            limit,
        } => {
            let edges = if callees {
                store.symbol_callees(&project, &symbol, limit)?
            } else {
                store.symbol_callers(&project, &symbol, limit)?
            };
            if json {
                return print_json(&edges);
            }
            if edges.is_empty() {
                println!("No symbol edges found for `{symbol}` in `{project}`.");
            } else {
                for e in edges {
                    println!(
                        "{}:{} [{}] {} --({})--> {}",
                        e.from_path, e.line_no, e.source, e.from_symbol, e.edge_kind, e.to_symbol
                    );
                }
            }
        }
        Commands::Ripple {
            symbol,
            project,
            limit,
        } => {
            let report = store.symbol_ripple(&project, &symbol, limit)?;
            if json {
                return print_json(&report);
            }
            println!("Ripple of `{}` in `{}`", report.symbol, report.project_name);
            for d in &report.definitions {
                println!("  defined: {}:{} [{}] {}", d.path, d.start_line, d.kind.as_str(), d.signature);
            }
            println!(
                "  callers: {}  callees: {}  tests: {}  co-change: {}",
                report.callers.len(),
                report.callees.len(),
                report.tests.len(),
                report.co_change.len()
            );
            if !report.edit_set.is_empty() {
                println!("Edit set:");
                for f in &report.edit_set {
                    println!("  {:>5.2}  {}  ({})", f.score, f.path, f.reasons.join(", "));
                }
            }
            for cmd in &report.suggested_commands {
                println!("Run: {cmd}");
            }
        }
        Commands::Search {
            query,
            project,
            tag,
            kind,
            since,
            limit,
            explain,
            include_internal,
            semantic,
        } => handle_search(
            &store,
            query,
            project,
            tag,
            kind,
            since,
            limit,
            explain,
            include_internal,
            semantic,
            json,
        )?,
        Commands::Show { target, project } => {
            let details = store.show_object_scoped(&target, project.as_deref())?;
            if json {
                return print_json(&details);
            }
            let obj = &details.object;
            println!("Object: {} ({})", obj.title, obj.id);
            println!("Path:   {}", obj.path);
            println!(
                "Kind:   {}{}",
                obj.kind,
                if obj.is_noise { " (noise)" } else { "" }
            );
            println!(
                "Project: {}",
                details.project_name.as_deref().unwrap_or("-")
            );
            println!(
                "Status: {}",
                if obj.is_deleted { "deleted" } else { "active" }
            );
            println!(
                "Size:   {} bytes | Chunks: {}",
                obj.size_bytes, details.chunk_count
            );
            println!("Hash:   {}", obj.content_hash);
            println!("Modified: {}", format_ts(obj.modified_at));
            println!("Indexed:  {}", format_ts(obj.indexed_at));
            if !details.tags.is_empty() {
                let tag_list: Vec<String> = details
                    .tags
                    .iter()
                    .map(|(t, src)| format!("{t} ({src})"))
                    .collect();
                println!("Tags:   {}", tag_list.join(", "));
            }
            if let Some(ref summary) = obj.summary {
                println!("\nSummary:\n{summary}");
            }
        }
        Commands::Tag {
            target,
            project,
            tags,
        } => {
            let obj = store.add_tags_scoped(&target, project.as_deref(), &tags)?;
            if json {
                return print_json(&obj);
            }
            println!(
                "Tagged '{}' ({}) with: {}",
                obj.title,
                obj.id,
                tags.join(", ")
            );
        }
        Commands::Untag {
            target,
            project,
            tags,
        } => {
            let obj = store.remove_tags_scoped(&target, project.as_deref(), &tags)?;
            if json {
                return print_json(&obj);
            }
            println!(
                "Untagged '{}' ({}) of: {}",
                obj.title,
                obj.id,
                tags.join(", ")
            );
        }
        Commands::Tags { project, limit } => {
            let items = store.list_tags(project.as_deref(), limit)?;
            if json {
                return print_json(&items);
            }
            if items.is_empty() {
                println!("No tags recorded.");
            } else {
                for item in items {
                    println!("  {:<20} ({})", item.tag, item.object_count);
                }
            }
        }
        Commands::Context {
            project,
            limit,
            include_noise,
        } => {
            let ctx = store.project_context(&project, limit, include_noise)?;
            if json {
                return print_json(&ctx);
            }
            let root_prefix = ctx.project.root_path.as_deref().unwrap_or("");
            println!("Project: {} ({})", ctx.project.name, ctx.project.id);
            if let Some(ref desc) = ctx.project.description {
                println!("About:   {desc}");
            }
            if !root_prefix.is_empty() {
                println!("Root:    {root_prefix}");
            }
            println!(
                "Objects: {} active, {} deleted, {} noise | Updated: {}",
                ctx.active_objects,
                ctx.deleted_objects,
                ctx.noise_objects,
                format_ts(ctx.project.updated_at)
            );
            if !ctx.counts_by_kind.is_empty() {
                let breakdown: Vec<String> = ctx
                    .counts_by_kind
                    .iter()
                    .map(|(k, c)| format!("{k}: {c}"))
                    .collect();
                println!("Kinds:   {}", breakdown.join(", "));
            }

            println!("\nImportant recent files:");
            if ctx.recent_objects.is_empty() {
                println!("  (none)");
            } else {
                for obj in &ctx.recent_objects {
                    let display_path = display_relative(&obj.path, root_prefix);
                    let noise_tag = if obj.is_noise { " [noise]" } else { "" };
                    println!(
                        "  - [{}] {}{} ({})",
                        obj.kind,
                        display_path,
                        noise_tag,
                        format_ts(obj.modified_at)
                    );
                }
            }

            if !include_noise && ctx.noise_objects > 0 {
                let sample: Vec<&str> = ctx
                    .noise_sample
                    .iter()
                    .take(4)
                    .map(|o| o.title.as_str())
                    .collect();
                println!(
                    "\nHidden noise: {} file(s) ({})",
                    ctx.noise_objects,
                    sample.join(", ")
                );
            }

            println!("\nRecent activity:");
            if ctx.recent_events.is_empty() {
                println!("  (none)");
            } else {
                for ev in &ctx.recent_events {
                    let display_path = display_relative(&ev.path, root_prefix);
                    println!(
                        "  - {} | {:8} | {}",
                        format_ts(ev.created_at),
                        ev.event_type,
                        display_path
                    );
                }
            }
        }
        Commands::Timeline {
            project,
            limit,
            flat,
        } => {
            let proj = store.get_project_by_name(&project)?;
            let root_prefix = proj
                .as_ref()
                .and_then(|p| p.root_path.as_deref())
                .unwrap_or("");
            let events = store.project_timeline(&project, limit)?;
            if json {
                return print_json(&events);
            }

            if events.is_empty() {
                println!("No events recorded for project '{project}'.");
            } else if flat {
                for ev in events {
                    let display_path = display_relative(&ev.path, root_prefix);
                    println!(
                        "{} | {:8} | {}",
                        format_ts(ev.created_at),
                        ev.event_type,
                        display_path
                    );
                }
            } else {
                let mut grouped: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
                for ev in events {
                    let day = format_day(ev.created_at);
                    let kind = ev.event_type.as_str().to_string();
                    let rel = display_relative(&ev.path, root_prefix);
                    let entry = match ev.detail {
                        Some(ref d) => format!("{rel} [{d}]"),
                        None => rel.to_string(),
                    };
                    let list = grouped.entry(day).or_default().entry(kind).or_default();
                    if !list.contains(&entry) {
                        list.push(entry);
                    }
                }

                for (day, by_type) in grouped.into_iter().rev() {
                    println!("{day}");
                    for (kind, items) in by_type {
                        println!("\n{kind}:");
                        for item in items {
                            println!("  - {item}");
                        }
                    }
                    println!();
                }
            }
        }
        Commands::Activity {
            project,
            days,
            include_noise,
        } => {
            let activity = store.project_activity(&project, days, include_noise)?;
            if json {
                return print_json(&activity);
            }
            let root_prefix = activity.project.root_path.as_deref().unwrap_or("");
            println!(
                "Project: {} | Last {} day(s) (since {})",
                activity.project.name,
                activity.days,
                format_day(activity.since_ts)
            );
            if activity.events.is_empty() {
                println!("No events in the last {} day(s).", activity.days);
            } else {
                let mut by_type: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for ev in &activity.events {
                    let rel = display_relative(&ev.path, root_prefix);
                    let entry = match ev.detail {
                        Some(ref d) => format!("{rel} [{d}]"),
                        None => rel.to_string(),
                    };
                    let list = by_type
                        .entry(ev.event_type.as_str().to_string())
                        .or_default();
                    if !list.contains(&entry) {
                        list.push(entry);
                    }
                }
                for (kind, items) in by_type {
                    println!("\n{kind} ({}):", items.len());
                    for item in items.iter().take(15) {
                        println!("  - {item}");
                    }
                    if items.len() > 15 {
                        println!("  ... and {} more", items.len() - 15);
                    }
                }
            }
        }
        Commands::Evolution { project, since } => {
            let since_ts = parse_since_arg(&since)?;
            let evo = store.project_evolution(&project, since_ts, &since)?;
            if json {
                return print_json(&evo);
            }
            println!(
                "Evolution: {} (since {} / {})",
                evo.project.name,
                evo.since_label,
                format_day(evo.since_ts)
            );
            println!(
                "\nChanges:\n  Added:    {}\n  Modified: {}\n  Deleted:  {}",
                evo.added_count, evo.modified_count, evo.deleted_count
            );

            println!("\nActive areas since {}:", evo.since_label);
            if evo.new_active_areas.is_empty() {
                println!("  (none)");
            } else {
                for a in &evo.new_active_areas {
                    println!("  - {a}");
                }
            }

            println!("\nInactive areas:");
            if evo.inactive_areas.is_empty() {
                println!("  (none)");
            } else {
                for a in &evo.inactive_areas {
                    println!("  - {a}");
                }
            }

            println!("\nEmerging concepts:");
            if evo.emerging_concepts.is_empty() {
                println!("  (none)");
            } else {
                println!("  {}", evo.emerging_concepts.join(", "));
            }

            println!(
                "\nDocumentation coverage:\n  {}",
                evo.documentation_coverage
            );
            println!(
                "\nSignals:\n  Open questions: {}\n  Pending work:   {}",
                evo.open_questions_count, evo.pending_work_count
            );
        }
        Commands::Drift { project, all } => handle_drift(&store, project, all, json)?,
        Commands::Status { project, all } => {
            if all {
                let rows = collect_all_statuses(&store, experimental)?;
                if json {
                    if is_compact_json() {
                        let payload: Vec<CompactStatus> = rows
                            .iter()
                            .map(|(st, pred)| CompactStatus::from_status(st, pred.clone()))
                            .collect();
                        return print_json(&payload);
                    }
                    let payload: Vec<JsonStatusWithExperimental<'_>> = rows
                        .iter()
                        .map(|(st, pred)| JsonStatusWithExperimental {
                            status: st,
                            recovery_prediction: pred.clone(),
                        })
                        .collect();
                    return print_json(&payload);
                }
                print_all_statuses(&rows);
                return Ok(());
            }
            let project =
                project.ok_or_else(|| anyhow::anyhow!("provide a project name or pass --all"))?;
            let st = store.project_status(&project)?;
            let prediction = if experimental {
                Some(store.predict_recovery_difficulty(&st))
            } else {
                None
            };
            if json {
                if is_compact_json() {
                    return print_json(&CompactStatus::from_status(&st, prediction));
                }
                return print_json(&JsonStatusWithExperimental {
                    status: &st,
                    recovery_prediction: prediction,
                });
            }
            let root_prefix = st.project.root_path.as_deref().unwrap_or("");
            println!(
                "Project: {} ({} active, {} deleted)",
                st.project.name, st.active_objects, st.deleted_objects
            );
            println!("\nHealth: {}", st.health);
            println!("Critical Risks: {}", st.critical_risk_count);
            println!("High Risks: {}", st.high_risk_count);
            println!("Coverage: {:.1}%", st.coverage_ratio);
            println!("Documentation Health: {}", st.documentation_health);
            if let Some(ref git) = st.git {
                print_git_context(git);
            }
            print_cognitive_summary(st.stale_facts_count, &st.active_leases, st.latest_handoff.as_ref());

            println!("\nLast change:");
            match st.last_change_at {
                Some(ts) => println!("  {} ({})", format_relative(ts), format_day(ts)),
                None => println!("  never"),
            }

            println!("\nKey documents:");
            if st.key_documents.is_empty() {
                println!("  (none)");
            } else {
                for doc in &st.key_documents {
                    println!("  - {}", display_relative(&doc.path, root_prefix));
                }
            }

            println!("\nOpen questions:");
            if st.open_questions.is_empty() {
                println!("  (none tracked)");
            } else {
                for q in &st.open_questions {
                    println!("  - {q}");
                }
            }

            println!("\nPending work:");
            if st.pending_work.is_empty() {
                println!("  (none tracked)");
            } else {
                for item in &st.pending_work {
                    println!("  - {item}");
                }
            }

            println!("\nActive areas:");
            if st.active_areas.is_empty() {
                println!("  (none)");
            } else {
                for area in &st.active_areas {
                    println!("  - {} ({} recent files)", area.area, area.object_count);
                }
            }

            if !st.critical_areas.is_empty() {
                println!("\nCritical Areas:");
                for (idx, crit) in st.critical_areas.iter().enumerate() {
                    println!("  {}. {}", idx + 1, crit.area);
                    println!(
                        "     Relations: {} | Coverage: Low | TODOs: {}",
                        crit.relation_count, crit.open_todos
                    );
                    println!("     Reason: {}", crit.reason);
                }
            }

            if !st.dependency_hubs.is_empty() {
                println!("\nDependency hubs:");
                for hub in &st.dependency_hubs {
                    println!("  - {hub}");
                }
            }

            println!("\nRisk areas:");
            if st.risk_areas.is_empty() {
                println!("  (none detected)");
            } else {
                for risk in &st.risk_areas {
                    println!("  - {risk}");
                }
            }

            if let Some(ref pred) = prediction {
                print_recovery_prediction(pred);
            }
        }
        Commands::Explain { concept, project } => {
            let exp = store.explain_concept(&concept, project.as_deref())?;
            if json {
                return print_json(&exp);
            }
            println!("Concept: {}", exp.concept);

            println!("\nFiles contributing:");
            if exp.files_contributing.is_empty() {
                println!("  (none)");
            } else {
                for hit in &exp.files_contributing {
                    let proj = hit.project_name.as_deref().unwrap_or("-");
                    println!("  - {} [{}] ({})", hit.title, proj, hit.path);
                }
            }

            println!("\nDefinition (extracted):");
            match exp.definition {
                Some(ref def) => println!("  {def}"),
                None => println!("  (no documentation excerpt found)"),
            }

            println!("\nRelated concepts:");
            if exp.related_concepts.is_empty() {
                println!("  (none)");
            } else {
                for rel in &exp.related_concepts {
                    println!("  - {rel}");
                }
            }

            println!("\nRelevant code:");
            if exp.relevant_code.is_empty() {
                println!("  (none)");
            } else {
                for hit in &exp.relevant_code {
                    let proj = hit.project_name.as_deref().unwrap_or("-");
                    println!("  - {} [{}] ({})", hit.title, proj, hit.path);
                }
            }
        }
        Commands::ChangedSince { since, project } => {
            let since_ts = parse_since_arg(&since)?;
            let report = store.changed_since(since_ts, &since, project.as_deref())?;
            if json {
                return print_json(&report);
            }
            let root_prefix = report.project_root.as_deref().unwrap_or("");
            let scope = report.project_name.as_deref().unwrap_or("all projects");

            println!(
                "Changes in {} since {} ({}):",
                scope,
                report.since_label,
                format_day(report.since_ts)
            );

            println!("\nModified ({}):", report.modified.len());
            if report.modified.is_empty() {
                println!("  (none)");
            } else {
                for obj in report.modified.iter().take(25) {
                    println!(
                        "  - {} ({})",
                        display_relative(&obj.path, root_prefix),
                        format_day(obj.modified_at)
                    );
                }
                if report.modified.len() > 25 {
                    println!("  ... and {} more", report.modified.len() - 25);
                }
            }

            println!("\nAdded ({}):", report.added.len());
            if report.added.is_empty() {
                println!("  (none)");
            } else {
                for obj in report.added.iter().take(25) {
                    println!("  - {}", display_relative(&obj.path, root_prefix));
                }
                if report.added.len() > 25 {
                    println!("  ... and {} more", report.added.len() - 25);
                }
            }

            println!("\nDeleted ({}):", report.deleted.len());
            if report.deleted.is_empty() {
                println!("  (none)");
            } else {
                for obj in report.deleted.iter().take(25) {
                    println!("  - {}", display_relative(&obj.path, root_prefix));
                }
                if report.deleted.len() > 25 {
                    println!("  ... and {} more", report.deleted.len() - 25);
                }
            }
        }
        Commands::Continue { project } => {
            let cont = store.project_continue(&project)?;
            let prediction = if experimental {
                let st = store.project_status(&project)?;
                Some(store.predict_recovery_difficulty(&st))
            } else {
                None
            };
            if json {
                if is_compact_json() {
                    return print_json(&CompactContinue::from_continue(&cont, prediction));
                }
                return print_json(&JsonContinueReport::from_continue(&cont, prediction));
            }
            let res = &cont.resume;
            let root_prefix = res.project.root_path.as_deref().unwrap_or("");
            println!(
                "Project: {} ({} active objects)",
                res.project.name, res.active_objects
            );

            println!("\nLast activity:");
            match res.last_activity_at {
                Some(ts) => println!("  {} ({})", format_relative(ts), format_day(ts)),
                None => println!("  never"),
            }

            if let Some(ref git) = cont.git {
                print_git_context(git);
            }
            print_cognitive_summary(cont.stale_facts_count, &cont.active_leases, cont.latest_handoff.as_ref());
            if let Some(ref sess) = cont.last_session {
                print_last_session(sess);
            }

            println!("\nContinue from:");
            if cont.continue_from.is_empty() {
                println!("  (none)");
            } else {
                for (idx, item) in cont.continue_from.iter().enumerate() {
                    println!(
                        "  {}. {} — {}",
                        idx + 1,
                        display_relative(&item.object.path, root_prefix),
                        item.reason
                    );
                }
            }

            println!("\nRecent changes:");
            if res.recently_modified.is_empty() {
                println!("  (none)");
            } else {
                for obj in &res.recently_modified {
                    println!(
                        "  - [{}] {} ({})",
                        obj.kind,
                        display_relative(&obj.path, root_prefix),
                        format_day(obj.modified_at)
                    );
                }
            }

            println!("\nMost active areas:");
            if res.most_active_areas.is_empty() {
                println!("  (none)");
            } else {
                for area in &res.most_active_areas {
                    println!(
                        "  - {} ({} recent files, last {})",
                        area.area,
                        area.object_count,
                        format_day(area.latest_modified_at)
                    );
                }
            }

            if !cont.ownership_areas.is_empty() {
                println!("\nOwnership hotspots (events):");
                for area in cont.ownership_areas.iter().take(4) {
                    println!(
                        "  - {} ({} files, {} events)",
                        area.area, area.file_count, area.event_count
                    );
                }
            }

            if !cont.coverage_warnings.is_empty() {
                println!("\nCoverage warnings (underdocumented):");
                for cov in cont.coverage_warnings.iter().take(4) {
                    println!(
                        "  - {} ({} code files, 0 docs/refs)",
                        cov.area, cov.code_files
                    );
                }
            }

            if !cont.dependency_hubs.is_empty() {
                println!("\nDependency hubs:");
                for hub in cont.dependency_hubs.iter().take(4) {
                    let rel = display_relative(&hub.object.path, root_prefix);
                    println!(
                        "  - {} ({} relations: {} out, {} in)",
                        rel,
                        hub.outgoing_count + hub.incoming_count,
                        hub.outgoing_count,
                        hub.incoming_count
                    );
                }
            }

            println!("\nOpen questions:");
            if cont.open_questions.is_empty() {
                println!("  (none tracked)");
            } else {
                for q in &cont.open_questions {
                    println!("  - {q}");
                }
            }

            if let Some(ref pred) = prediction {
                print_recovery_prediction(pred);
            }
        }
        Commands::Start { project } => handle_start(&store, &project, experimental, json)?,
        Commands::Resume { project } => {
            let res = store.project_resume(&project)?;
            if json {
                return print_json(&res);
            }
            let root_prefix = res.project.root_path.as_deref().unwrap_or("");
            println!(
                "Project: {} ({} active objects)",
                res.project.name, res.active_objects
            );

            println!("\nLast activity:");
            match res.last_activity_at {
                Some(ts) => println!("  {} ({})", format_relative(ts), format_day(ts)),
                None => println!("  never"),
            }

            println!("\nRecently modified:");
            if res.recently_modified.is_empty() {
                println!("  (none)");
            } else {
                for obj in &res.recently_modified {
                    println!(
                        "  - [{}] {} ({})",
                        obj.kind,
                        display_relative(&obj.path, root_prefix),
                        format_day(obj.modified_at)
                    );
                }
            }

            println!("\nRecent additions:");
            if res.recent_additions.is_empty() {
                println!("  (none)");
            } else {
                for obj in &res.recent_additions {
                    println!("  - {}", display_relative(&obj.path, root_prefix));
                }
            }

            println!("\nMost active areas:");
            if res.most_active_areas.is_empty() {
                println!("  (none)");
            } else {
                for area in &res.most_active_areas {
                    println!(
                        "  - {} ({} recent files, last {})",
                        area.area,
                        area.object_count,
                        format_day(area.latest_modified_at)
                    );
                }
            }

            println!("\nSuggested starting points:");
            if res.starting_points.is_empty() {
                println!("  (none)");
            } else {
                for obj in &res.starting_points {
                    println!("  - {}", display_relative(&obj.path, root_prefix));
                }
            }
        }
        Commands::Related {
            target,
            project,
            limit,
        } => {
            let hits = store.find_related(&target, project.as_deref(), limit)?;
            if json {
                return print_json(&hits);
            }
            if hits.is_empty() {
                println!("No related objects found for \"{target}\".");
            } else {
                for (idx, hit) in hits.iter().enumerate() {
                    let proj = hit.project_name.as_deref().unwrap_or("-");
                    println!(
                        "{}. {} [{} | {}] (score: {})",
                        idx + 1,
                        hit.title,
                        hit.kind,
                        proj,
                        hit.score
                    );
                    println!("   {}", hit.path);
                    println!("   signals: {}", hit.reasons.join(", "));
                }
            }
        }
        Commands::Why { target, project } => {
            let why = store.why_object(&target, project.as_deref())?;
            let impact = if experimental {
                Some(store.experimental_why_impact(&why.object.id)?)
            } else {
                None
            };
            if json {
                if is_compact_json() {
                    return print_json(&CompactWhy::from_why(&why, 12, impact));
                }
                return print_json(&JsonWhyWithExperimental {
                    why: &why,
                    experimental_impact: impact,
                });
            }
            let root_prefix = why.project_root.as_deref().unwrap_or("");
            let rel_path = display_relative(&why.object.path, root_prefix);

            println!("Object:\n  {} ({})", why.object.title, rel_path);
            println!(
                "\nProject:\n  {}",
                why.project_name.as_deref().unwrap_or("(unassigned)")
            );

            println!("\nWhy it matters:");
            println!(
                "  • Modified {} ({})",
                format_relative(why.object.modified_at),
                format_day(why.object.modified_at)
            );
            if why.is_starting_point {
                println!("  • Key project starting point");
            }
            if why.is_active_area {
                println!("  • Located in active area: {}", why.area);
            } else {
                println!("  • Located in area: {}", why.area);
            }
            if !why.tags.is_empty() {
                let tag_names: Vec<&str> = why.tags.iter().map(|(t, _)| t.as_str()).collect();
                println!("  • Tags: {}", tag_names.join(", "));
            }
            if !why.outgoing_relations.is_empty() {
                println!("  • Dependencies:");
                for edge in why.outgoing_relations.iter().take(6) {
                    println!(
                        "    - {} [{}]",
                        display_relative(&edge.to_path, root_prefix),
                        edge.relation_type
                    );
                }
                if why.outgoing_relations.len() > 6 {
                    println!("    ... and {} more", why.outgoing_relations.len() - 6);
                }
            }
            if !why.incoming_relations.is_empty() {
                println!("  • Referenced by:");
                for edge in why.incoming_relations.iter().take(6) {
                    println!(
                        "    - {} [{}]",
                        display_relative(&edge.from_path, root_prefix),
                        edge.relation_type
                    );
                }
                if why.incoming_relations.len() > 6 {
                    println!("    ... and {} more", why.incoming_relations.len() - 6);
                }
            }
            if !why.related.is_empty() {
                println!("  • Related files:");
                for rel in &why.related {
                    println!(
                        "    - {} (score: {} | {})",
                        display_relative(&rel.path, root_prefix),
                        rel.score,
                        rel.reasons.join(", ")
                    );
                }
            }
            if !why.recent_events.is_empty() {
                println!("  • Recent events:");
                for ev in &why.recent_events {
                    let detail = ev
                        .detail
                        .as_deref()
                        .map(|d| format!(" [{d}]"))
                        .unwrap_or_default();
                    println!(
                        "    - {}{} ({})",
                        ev.event_type,
                        detail,
                        format_day(ev.created_at)
                    );
                }
            }
            if let Some(imp) = impact {
                println!("\nExperimental Blast Radius:");
                if let (Some(score), Some(role)) = (imp.hub_score, imp.role.as_deref()) {
                    println!("  Hub Score: {:.2} ({role})", score);
                }
                println!(
                    "  Dependents: {} direct / {} transitive",
                    imp.direct_dependents, imp.transitive_dependents
                );
                if !imp.sample_dependents.is_empty() {
                    println!("  Affected objects:");
                    for dep in &imp.sample_dependents {
                        println!("    - {dep}");
                    }
                }
            }
        }
        Commands::Graph {
            project,
            target,
            direction,
            depth,
            limit,
        } => {
            let graph =
                store.project_graph(&project, target.as_deref(), direction.into(), depth, limit)?;
            let hub_importance = if experimental {
                Some(store.experimental_hub_importance(&project, limit)?)
            } else {
                None
            };
            if json {
                if is_compact_json() {
                    return print_json(&CompactGraph::from_graph(&graph, hub_importance));
                }
                return print_json(&JsonGraphWithExperimental {
                    graph: &graph,
                    hub_importance,
                });
            }
            let root_prefix = graph.project.root_path.as_deref().unwrap_or("");

            if let Some(ref target_obj) = graph.target {
                let target_rel = display_relative(&target_obj.path, root_prefix);
                let hub = &graph.hubs[0];
                println!(
                    "Graph: {} | {} (out: {}, in: {}, depth: {})",
                    graph.project.name,
                    target_rel,
                    hub.outgoing_count,
                    hub.incoming_count,
                    graph.depth
                );
            } else {
                println!(
                    "Graph: {} ({} relations across {} files, direction: {})",
                    graph.project.name,
                    graph.total_relations,
                    graph.connected_objects,
                    graph.direction
                );
            }

            if graph.hubs.is_empty() {
                println!("\n(no deterministic relations indexed; run `vos index` on the project)");
            } else {
                for hub in &graph.hubs {
                    let hub_rel = display_relative(&hub.object.path, root_prefix);
                    println!(
                        "\n{} (out: {}, in: {})",
                        hub_rel, hub.outgoing_count, hub.incoming_count
                    );
                    if !hub.outgoing.is_empty() {
                        if matches!(graph.direction, GraphDirection::Both) {
                            println!("  [outgoing]");
                        }
                        render_graph_tree(&hub.outgoing, root_prefix, "", false);
                    }
                    if !hub.incoming.is_empty() {
                        if matches!(graph.direction, GraphDirection::Both) {
                            println!("  [incoming]");
                        }
                        render_graph_tree(&hub.incoming, root_prefix, "", true);
                    }
                    if hub.outgoing.is_empty() && hub.incoming.is_empty() {
                        println!("  (no edges in selected direction)");
                    }
                }
            }

            if let Some(hubs) = hub_importance
                && !hubs.is_empty()
            {
                println!("\nExperimental Hub Importance:");
                for (idx, h) in hubs.iter().enumerate() {
                    println!(
                        "  {:>2}. {} | Hub Score: {:.2} | {} rels (out: {}, in: {}) | {}",
                        idx + 1,
                        h.path,
                        h.hub_score,
                        h.total_relations,
                        h.out_degree,
                        h.in_degree,
                        h.role
                    );
                }
            }
        }
        Commands::Ownership {
            project,
            days,
            limit,
        } => {
            let own = store.project_ownership(&project, days, limit)?;
            if json {
                return print_json(&own);
            }
            println!(
                "Ownership: {} (areas: {}, window: {}d)",
                own.project.name, own.total_areas, own.days
            );

            println!("\nMost Active Areas");
            if own.most_active_areas.is_empty() {
                println!("  (none)");
            } else {
                for (idx, area) in own.most_active_areas.iter().enumerate() {
                    println!(
                        "  {:>2}. {:<24} {:>3} files (events: {}, recent: {}, last: {})",
                        idx + 1,
                        area.area,
                        area.file_count,
                        area.event_count,
                        area.recent_modified_count,
                        format_day(area.latest_modified_at)
                    );
                }
            }

            println!("\nRecently Active ({}d)", own.days);
            if own.recently_active_areas.is_empty() {
                println!("  (none in window)");
            } else {
                for area in &own.recently_active_areas {
                    println!(
                        "  - {:<24} {} recently modified ({})",
                        area.area,
                        area.recent_modified_count,
                        format_day(area.latest_modified_at)
                    );
                }
            }

            println!("\nMost Stable Areas");
            if own.most_stable_areas.is_empty() {
                println!("  (none)");
            } else {
                for area in &own.most_stable_areas {
                    println!(
                        "  - {:<24} {} files (last modified: {})",
                        area.area,
                        area.file_count,
                        format_day(area.latest_modified_at)
                    );
                }
            }
        }
        Commands::Coverage { project } => {
            let cov = store.project_coverage(&project)?;
            let doc_quality = if experimental {
                Some(store.experimental_doc_quality(&project)?)
            } else {
                None
            };
            if json {
                return print_json(&JsonCoverageWithExperimental {
                    coverage: &cov,
                    doc_quality,
                });
            }
            println!("Coverage: {}", cov.project.name);
            println!("\nCode Files: {}", cov.code_files);
            println!("Docs Files: {}", cov.doc_files);
            println!("Coverage:   {:.1}%", cov.coverage_ratio);

            println!("\nWell Covered");
            if cov.well_covered.is_empty() {
                println!("  (none)");
            } else {
                for area in &cov.well_covered {
                    let refs = area.md_link_refs + area.path_ref_refs;
                    println!(
                        "  - {:<24} code: {}, docs: {}, doc-refs: {}, score: {:.1}",
                        area.area, area.code_files, area.local_docs, refs, area.weighted_score
                    );
                }
            }

            println!("\nPartially Covered");
            if cov.partially_covered.is_empty() {
                println!("  (none)");
            } else {
                for area in &cov.partially_covered {
                    let refs = area.md_link_refs + area.path_ref_refs;
                    println!(
                        "  - {:<24} code: {}, docs: {}, doc-refs: {}, score: {:.1}",
                        area.area, area.code_files, area.local_docs, refs, area.weighted_score
                    );
                }
            }

            println!("\nUnderdocumented");
            if cov.underdocumented.is_empty() {
                println!("  (none)");
            } else {
                for area in cov.underdocumented.iter().take(15) {
                    println!(
                        "  - {:<24} code: {}, docs: 0, doc-refs: 0",
                        area.area, area.code_files
                    );
                }
                if cov.underdocumented.len() > 15 {
                    println!("  ... and {} more", cov.underdocumented.len() - 15);
                }
            }

            if let Some(dq) = doc_quality {
                println!("\nExperimental Documentation Quality:");
                println!(
                    "  Docs Analyzed: {} | Mean Quality Score: {:.1} / 100",
                    dq.total_docs, dq.mean_score
                );
                println!(
                    "  Tiers: Rich: {} | Solid: {} | Stub: {}",
                    dq.rich_count, dq.solid_count, dq.stub_count
                );
                if !dq.docs.is_empty() {
                    println!("  Top Docs:");
                    for doc in dq.docs.iter().take(5) {
                        println!(
                            "    - {} | Score: {}/100 [{}] (md_links: {}, path_refs: {})",
                            doc.path, doc.quality_score, doc.tier, doc.md_links, doc.path_refs
                        );
                    }
                }
            }
        }
        Commands::Snapshot {
            project,
            all,
            label,
        } => handle_snapshot(&store, project, all, label, json)?,
        Commands::Snapshots { project, limit } => {
            let snaps = store.list_snapshots(project.as_deref(), limit)?;
            if json {
                return print_json(&snaps);
            }
            if snaps.is_empty() {
                println!("No snapshots saved yet.");
            } else {
                for s in snaps {
                    let lbl = s
                        .label
                        .as_deref()
                        .map(|l| format!(" [{l}]"))
                        .unwrap_or_default();
                    println!(
                        "#{:<3} | {:<12} | {} | {} | files: {} | rels: {} | cov: {:.1}% | crit: {} high: {}{}",
                        s.id,
                        s.project_name,
                        format_ts(s.created_at),
                        s.health,
                        s.active_objects,
                        s.relations_count,
                        s.coverage_ratio,
                        s.critical_risks,
                        s.high_risks,
                        lbl
                    );
                }
            }
        }
        Commands::CompareSnapshot {
            from_id,
            to_id,
            live,
            project,
        } => {
            let diff = resolve_snapshot_diff(&store, from_id, to_id, live, project)?;
            if json {
                return print_json(&diff);
            }
            let target_label = if diff.to.id == 0 {
                format!(
                    "LIVE ({}, {})",
                    diff.to.project_name,
                    format_ts(diff.to.created_at)
                )
            } else {
                format!(
                    "#{} ({}, {})",
                    diff.to.id,
                    diff.to.project_name,
                    format_ts(diff.to.created_at)
                )
            };
            println!(
                "Snapshot Diff: #{} ({}, {}) -> {}",
                diff.from.id,
                diff.from.project_name,
                format_ts(diff.from.created_at),
                target_label
            );
            println!("\nMetrics Delta:");
            println!(
                "  Health:         {} -> {}",
                diff.from.health, diff.to.health
            );
            println!(
                "  Active Files:   {} ({:+})",
                diff.to.active_objects, diff.active_delta
            );
            println!(
                "  Deleted Files:  {} ({:+})",
                diff.to.deleted_objects, diff.deleted_delta
            );
            println!(
                "  Relations:      {} ({:+})",
                diff.to.relations_count, diff.relations_delta
            );
            println!(
                "  Coverage Ratio: {:.1}% ({:+.1}%)",
                diff.to.coverage_ratio, diff.coverage_delta
            );
            println!(
                "  Critical Risks: {} ({:+})",
                diff.to.critical_risks, diff.critical_risks_delta
            );
            println!(
                "  High Risks:     {} ({:+})",
                diff.to.high_risks, diff.high_risks_delta
            );

            if !diff.added_pending_work.is_empty() {
                println!("\nNew pending work ({}):", diff.added_pending_work.len());
                for item in &diff.added_pending_work {
                    println!("  + {item}");
                }
            }
            if !diff.resolved_pending_work.is_empty() {
                println!(
                    "\nResolved pending work ({}):",
                    diff.resolved_pending_work.len()
                );
                for item in &diff.resolved_pending_work {
                    println!("  - {item}");
                }
            }
            if !diff.added_risks.is_empty() {
                println!("\nNew risk areas ({}):", diff.added_risks.len());
                for item in &diff.added_risks {
                    println!("  + {item}");
                }
            }
            if !diff.resolved_risks.is_empty() {
                println!("\nResolved risk areas ({}):", diff.resolved_risks.len());
                for item in &diff.resolved_risks {
                    println!("  - {item}");
                }
            }
            if !diff.new_active_areas.is_empty() {
                println!("\nNew active areas:");
                for item in &diff.new_active_areas {
                    println!("  + {item}");
                }
            }
        }
        Commands::Session { action } => handle_session(&mut store, action, json)?,
        Commands::Doctor { repair } => {
            let report = store.doctor(repair)?;
            if json {
                return print_json(&report);
            }
            println!(
                "VOS Doctor: {}",
                if report.healthy {
                    "HEALTHY"
                } else {
                    "ISSUES DETECTED"
                }
            );
            println!(
                "  SQLite check:       {} ({})",
                report.sqlite_ok, report.sqlite_detail
            );
            println!(
                "  Objects FTS5 parity: {} / {}",
                report.objects_fts_count, report.objects_count
            );
            println!(
                "  Chunks FTS5 parity:  {} / {}",
                report.chunks_fts_count, report.chunks_count
            );
            println!("  Orphaned objects:    {}", report.orphaned_objects);
            println!("  Stale deleted rels:  {}", report.stale_deleted_relations);
            println!("  Active sessions:     {}", report.active_sessions);
            if !report.missing_project_roots.is_empty() {
                println!("  Missing project roots:");
                for m in &report.missing_project_roots {
                    println!("    - {m}");
                }
            }
            if report.repaired {
                println!("  Repair applied:      FTS5 rebuilt & stale deleted relations pruned");
            }
        }
        Commands::Benchmark { action } => handle_benchmark(&store, action, json)?,
    }

    Ok(())
}

#[inline(never)]
fn handle_project(store: &mut Store, action: ProjectCommands, json: bool) -> Result<()> {
    match action {
        ProjectCommands::Create {
            name,
            path,
            description,
        } => {
            let project = store.create_project(&name, Some(&path), description.as_deref())?;
            if json {
                return print_json(&project);
            }
            println!("Created project '{}' ({})", project.name, project.id);
            if let Some(root) = project.root_path {
                println!("Root: {root}");
            }
        }
        ProjectCommands::List => {
            let projects = store.list_projects()?;
            if json {
                return print_json(&projects);
            }
            if projects.is_empty() {
                println!("No projects yet. Create one with `vos project create <name> <path>`.");
            } else {
                for item in projects {
                    let last = item
                        .last_indexed_at
                        .map(format_ts)
                        .unwrap_or_else(|| "never".to_string());
                    println!(
                        "{} ({}) | active: {} | deleted: {} | last_indexed: {}",
                        item.project.name,
                        item.project.id,
                        item.active_objects,
                        item.deleted_objects,
                        last
                    );
                    if let Some(root) = item.project.root_path {
                        println!("  root: {root}");
                    }
                }
            }
        }
        ProjectCommands::Update {
            name,
            rename,
            path,
            description,
        } => {
            let path_changed = path.is_some();
            let project = store.update_project(
                &name,
                rename.as_deref(),
                path.as_deref(),
                description.as_deref(),
            )?;
            if json {
                return print_json(&project);
            }
            println!("Updated project '{}' ({})", project.name, project.id);
            if let Some(ref root) = project.root_path {
                println!("Root: {root}");
            }
            if let Some(ref desc) = project.description {
                println!("Description: {desc}");
            }
            if path_changed {
                println!(
                    "Hint: run `vos index --all` to re-index files under the updated root path."
                );
            }
        }
        ProjectCommands::Remove { name } => {
            let removed_objects = store.delete_project(&name)?;
            if json {
                return print_json(&JsonProjectRemoveReport {
                    project: name,
                    removed_objects,
                });
            }
            println!(
                "Removed project '{}' ({} indexed object(s) purged).",
                name, removed_objects
            );
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn handle_search(
    store: &Store,
    query: Option<String>,
    project: Option<String>,
    tag: Option<String>,
    kind: Option<CliObjectKind>,
    since: Option<String>,
    limit: usize,
    explain: bool,
    include_internal: bool,
    semantic: bool,
    json: bool,
) -> Result<()> {
    let mapped_kind = kind.map(Into::into);
    let since_ts = since.as_deref().map(parse_since_arg).transpose()?;
    let filters = SearchFilters {
        project: project.as_deref(),
        tag: tag.as_deref(),
        kind: mapped_kind,
        since: since_ts,
        limit,
        include_internal,
    };
    let hits = if semantic {
        let q = query
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("--semantic search requires a <QUERY> string"))?;
        store.search_semantic_rrf(q, filters)?
    } else {
        store.search_with_filters(query.as_deref(), filters)?
    };
    if json {
        if is_compact_json() {
            let compact_hits: Vec<CompactSearchHit> = hits
                .iter()
                .map(|h| CompactSearchHit::from_hit(h, None, explain))
                .collect();
            return print_json(&compact_hits);
        }
        return print_json(&hits);
    }
    if hits.is_empty() {
        let target = query
            .as_deref()
            .map(|q| format!("\"{q}\""))
            .or_else(|| tag.as_deref().map(|t| format!("tag '{t}'")))
            .or_else(|| mapped_kind.map(|k| format!("kind '{k}'")))
            .or_else(|| since.as_deref().map(|s| format!("since '{s}'")))
            .unwrap_or_else(|| "(empty)".to_string());
        println!("No matches found for {target}.");
        return Ok(());
    }
    for (idx, hit) in hits.iter().enumerate() {
        let proj = hit.project_name.as_deref().unwrap_or("-");
        if explain {
            println!(
                "{}. {} [{} | project: {} | intent: {} | score: {:.2}]",
                idx + 1,
                hit.title,
                hit.kind,
                proj,
                hit.intent,
                hit.score
            );
        } else {
            println!(
                "{}. {} [{} | project: {}]",
                idx + 1,
                hit.title,
                hit.kind,
                proj
            );
        }
        println!("   {}", hit.path);
        let compact_snippet = hit.snippet.replace('\n', " ");
        if !compact_snippet.trim().is_empty() {
            println!("   {compact_snippet}");
        }
        if explain && !hit.signals.is_empty() {
            println!("   signals:");
            for sig in &hit.signals {
                println!("     {:+.2} {}", sig.delta, sig.label);
            }
        }
    }
    Ok(())
}

#[inline(never)]
fn handle_start(store: &Store, project: &str, experimental: bool, json: bool) -> Result<()> {
    let start = store.project_start(project)?;
    let prediction = if experimental {
        let st = store.project_status(project)?;
        Some(store.predict_recovery_difficulty(&st))
    } else {
        None
    };
    if json {
        return print_json(&JsonStartWithExperimental {
            start: &start,
            recovery_prediction: prediction,
        });
    }
    let res = &start.resume;
    let root_prefix = res.project.root_path.as_deref().unwrap_or("");
    println!(
        "Project: {} ({} active objects)",
        res.project.name, res.active_objects
    );

    println!("\nLast active:");
    match res.last_activity_at {
        Some(ts) => println!("  {} ({})", format_relative(ts), format_day(ts)),
        None => println!("  never"),
    }

    println!("\nSuggested reading:");
    if res.starting_points.is_empty() {
        println!("  (none)");
    } else {
        for (idx, obj) in res.starting_points.iter().enumerate() {
            println!(
                "  {}. {}",
                idx + 1,
                display_relative(&obj.path, root_prefix)
            );
        }
    }

    println!("\nRecent activity:");
    if res.recently_modified.is_empty() {
        println!("  (none)");
    } else {
        for obj in &res.recently_modified {
            println!(
                "  - [{}] {} ({})",
                obj.kind,
                display_relative(&obj.path, root_prefix),
                format_day(obj.modified_at)
            );
        }
    }

    println!("\nMost active areas:");
    if res.most_active_areas.is_empty() {
        println!("  (none)");
    } else {
        for area in &res.most_active_areas {
            println!(
                "  - {} ({} recent files, last {})",
                area.area,
                area.object_count,
                format_day(area.latest_modified_at)
            );
        }
    }

    println!("\nOpen questions:");
    if start.open_questions.is_empty() {
        println!("  (none tracked)");
    } else {
        for q in &start.open_questions {
            println!("  - {q}");
        }
    }

    if let Some(ref pred) = prediction {
        print_recovery_prediction(pred);
    }
    Ok(())
}

#[inline(never)]
fn handle_drift(store: &Store, project: Option<String>, all: bool, json: bool) -> Result<()> {
    if all && project.is_some() {
        anyhow::bail!("pass either a project name or --all, not both");
    }
    if all {
        let reports = store.all_project_drifts()?;
        if json {
            return print_json(&reports);
        }
        if reports.is_empty() {
            println!("No projects registered yet.");
        } else {
            let mut total_findings = 0_usize;
            for drift in &reports {
                let count = drift.findings.len();
                total_findings += count;
                println!("{:<14} | {} finding(s)", drift.project.name, count);
                for finding in &drift.findings {
                    println!("  - [{}] {}", finding.kind, finding.summary);
                }
            }
            println!(
                "\nChecked {} project(s): {} total drift finding(s).",
                reports.len(),
                total_findings
            );
        }
        return Ok(());
    }
    let project = project.ok_or_else(|| anyhow::anyhow!("provide a project name or pass --all"))?;
    let drift = store.project_drift(&project)?;
    if json {
        return print_json(&drift);
    }
    println!("Drift report: {}", drift.project.name);
    if drift.findings.is_empty() {
        println!("  No documentation or roadmap drift detected.");
    } else {
        for finding in &drift.findings {
            println!("\n[{}] {}", finding.kind, finding.summary);
            for ev in &finding.evidence {
                println!("  - {ev}");
            }
        }
    }
    Ok(())
}

#[inline(never)]
fn handle_snapshot(
    store: &Store,
    project: Option<String>,
    all: bool,
    label: Option<String>,
    json: bool,
) -> Result<()> {
    if all && project.is_some() {
        anyhow::bail!("pass either a project name or --all, not both");
    }
    if all {
        let snaps = store.save_all_snapshots(label.as_deref())?;
        if json {
            return print_json(&snaps);
        }
        if snaps.is_empty() {
            println!("No projects registered.");
        } else {
            for s in &snaps {
                let lbl = s
                    .label
                    .as_deref()
                    .map(|l| format!(" [{l}]"))
                    .unwrap_or_default();
                println!(
                    "#{:<3} | {:<12} | {} | files: {} | rels: {} | cov: {:.1}% | crit: {} high: {}{}",
                    s.id,
                    s.project_name,
                    s.health,
                    s.active_objects,
                    s.relations_count,
                    s.coverage_ratio,
                    s.critical_risks,
                    s.high_risks,
                    lbl
                );
            }
            println!("Saved {} snapshot(s).", snaps.len());
        }
        return Ok(());
    }
    let project = project.ok_or_else(|| anyhow::anyhow!("provide a project name or pass --all"))?;
    let snap = store.save_snapshot(&project, label.as_deref())?;
    if json {
        return print_json(&snap);
    }
    let lbl = snap
        .label
        .as_deref()
        .map(|l| format!(" [{l}]"))
        .unwrap_or_default();
    println!(
        "Saved snapshot #{}{} for '{}' at {}",
        snap.id,
        lbl,
        snap.project_name,
        format_ts(snap.created_at)
    );
    println!(
        "  Health: {} | Files: {} | Relations: {} | Coverage: {:.1}% ({}) | Crit: {} | High: {}",
        snap.health,
        snap.active_objects,
        snap.relations_count,
        snap.coverage_ratio,
        snap.documentation_health,
        snap.critical_risks,
        snap.high_risks
    );
    Ok(())
}

#[inline(never)]
fn handle_session(store: &mut Store, action: SessionCommands, json: bool) -> Result<()> {
    match action {
        SessionCommands::Start {
            project,
            note,
            no_index,
        } => {
            if !no_index {
                refresh_project_index_if_present(store, &project)?;
            }
            let s = store.start_session(&project, note.as_deref())?;
            if json {
                return print_json(&s);
            }
            println!(
                "Started session {} for '{}' at {}",
                s.id,
                s.project_name,
                format_ts(s.started_at)
            );
            println!(
                "  Predicted Difficulty: {} (score: {})",
                s.predicted_difficulty, s.predicted_score
            );
            if let Some(ref rp) = s.return_point {
                println!("  Suggested return point: {rp}");
            }
        }
        SessionCommands::Stop {
            project,
            quality,
            note,
            no_index,
            log_opts,
        } => {
            if !no_index {
                let target_project = match project.as_deref() {
                    Some(name) => Some(name.to_string()),
                    None => store
                        .list_sessions(None, 20)?
                        .into_iter()
                        .find(|s| s.ended_at.is_none())
                        .map(|s| s.project_name),
                };
                if let Some(proj_name) = target_project {
                    refresh_project_index_if_present(store, &proj_name)?;
                }
            }
            let s = store.stop_session(project.as_deref(), quality, note.as_deref())?;
            if let Some(log_path) = log_opts.log.as_deref() {
                let date = chrono::Local::now().format("%Y-%m-%d").to_string();
                let days_away = match log_opts.days_away.clone() {
                    Some(v) => v,
                    None => store
                        .session_days_away(&s)?
                        .map_or_else(|| "-".to_string(), |d| d.to_string()),
                };
                let row = vos_store::format_recovery_log_row(
                    &s,
                    &date,
                    &days_away,
                    &log_opts.first_command,
                    &log_opts.helpful,
                    &log_opts.ignored,
                )?;
                append_log_row(log_path, &row)?;
                eprintln!("Logged: {row}");
            }
            if json {
                return print_json(&s);
            }
            let dur = s.duration_secs.unwrap_or(0);
            println!(
                "Stopped session {} for '{}' (duration: {}s)",
                s.id, s.project_name, dur
            );
            println!(
                "  Predicted: {} (score: {}) | Actual Quality: {}",
                s.predicted_difficulty,
                s.predicted_score,
                s.recovery_quality
                    .map(|q| format!("{q}/5"))
                    .unwrap_or_else(|| "-".to_string())
            );
            println!("  Files touched: {}", s.files_changed_count);
            if !s.productive_areas.is_empty() {
                println!("  Productive areas: {}", s.productive_areas.join(", "));
            }
        }
        SessionCommands::List { project, limit } => {
            let sessions = store.list_sessions(project.as_deref(), limit)?;
            if json {
                return print_json(&sessions);
            }
            if sessions.is_empty() {
                println!("No work sessions recorded.");
            } else {
                for s in sessions {
                    let status = match s.duration_secs {
                        Some(d) => format!("{d}s"),
                        None => "active".to_string(),
                    };
                    let qual = s
                        .recovery_quality
                        .map(|q| format!("{q}/5"))
                        .unwrap_or_else(|| "-".to_string());
                    println!(
                        "{} | {:<12} | {} | {:<8} | pred: {:<6} | qual: {} | files: {} | return: {}",
                        s.id,
                        s.project_name,
                        format_ts(s.started_at),
                        status,
                        s.predicted_difficulty,
                        qual,
                        s.files_changed_count,
                        s.return_point.as_deref().unwrap_or("-")
                    );
                }
            }
        }
        SessionCommands::Stats { project } => {
            let stats = store.session_stats(project.as_deref())?;
            if json {
                return print_json(&stats);
            }
            let scope = stats.project_name.as_deref().unwrap_or("all projects");
            println!(
                "Session Stats ({}): total={} completed={} active={}",
                scope, stats.total_sessions, stats.completed_sessions, stats.active_sessions
            );
            if let Some(med) = stats.median_duration_secs {
                println!(
                    "  Duration: median {}s | mean {}s",
                    med,
                    stats.avg_duration_secs.unwrap_or(med)
                );
            }
            if let Some(avg_q) = stats.avg_quality {
                println!("  Mean Recovery Quality: {:.2} / 5.0", avg_q);
            }
            if !stats.frequent_return_points.is_empty() {
                println!("\nMost frequent return points:");
                for (rp, cnt) in &stats.frequent_return_points {
                    println!("  - {rp} ({cnt}x)");
                }
            }
            if !stats.most_productive_areas.is_empty() {
                println!("\nMost productive areas:");
                for (area, cnt) in &stats.most_productive_areas {
                    println!("  - {area} ({cnt} sessions)");
                }
            }
            println!(
                "\nBenchmark progress: {} / {} scored sessions (v1.1 semantic-layer gate: 20-30)",
                stats.scored_sessions, RECOVERY_GATE_SESSIONS
            );
            if !stats.by_predicted_difficulty.is_empty() {
                println!("\nPredicted vs Actual:");
                for row in &stats.by_predicted_difficulty {
                    let avg_d = row
                        .avg_duration_secs
                        .map(|d| format!("{d}s"))
                        .unwrap_or_else(|| "-".to_string());
                    let avg_q = row
                        .avg_quality
                        .map(|q| format!("{q:.1}/5"))
                        .unwrap_or_else(|| "-".to_string());
                    println!(
                        "  - {:<6} | sessions: {} | avg duration: {} | avg quality: {}",
                        row.difficulty, row.sessions, avg_d, avg_q
                    );
                }
                if stats.hard_scored_sessions > 0 {
                    println!(
                        "  False Alarms (Hard -> fast & quality >= 4): {} / {}",
                        stats.false_alarms, stats.hard_scored_sessions
                    );
                }
                if stats.easy_scored_sessions > 0 {
                    println!(
                        "  Missed Difficulty (Easy -> slow or quality <= 2): {} / {}",
                        stats.missed_difficulty, stats.easy_scored_sessions
                    );
                }
            }
        }
    }
    Ok(())
}

/// Appends one markdown table row, starting a new line if the file lacks a trailing newline.
const RECOVERY_GATE_SESSIONS: usize = 20;

fn append_log_row(path: &std::path::Path, row: &str) -> Result<()> {
    use std::io::Write;
    let needs_newline = std::fs::read(path)
        .map(|b| !b.is_empty() && !b.ends_with(b"\n"))
        .unwrap_or(false);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("failed to open log file {}", path.display()))?;
    if needs_newline {
        writeln!(f)?;
    }
    writeln!(f, "{row}")?;
    Ok(())
}

#[inline(never)]
fn handle_benchmark(store: &Store, action: BenchmarkCommands, json: bool) -> Result<()> {
    match action {
        BenchmarkCommands::Search {
            config,
            save,
            min_top5,
            min_mrr,
        } => {
            let suite = load_benchmark_suite(&config)?;
            let report = store.run_search_benchmark_suite(&suite)?;
            let saved_run_id = if save {
                let suite_name = config
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| config.display().to_string());
                Some((store.save_benchmark_run(&suite_name, &report)?, suite_name))
            } else {
                None
            };
            if json {
                print_json(&JsonBenchmarkSaveResult {
                    report: &report,
                    saved_run_id: saved_run_id.as_ref().map(|(id, _)| *id),
                })?;
                return check_benchmark_thresholds(&report, min_top5, min_mrr);
            }

            for case in &report.cases {
                let t1 = case.top1_hit.map(fmt_hit).unwrap_or("-");
                let t3 = case.top3_hit.map(fmt_hit).unwrap_or("-");
                let t5 = case.top5_hit.map(fmt_hit).unwrap_or("-");
                let cp = if case.cross_project_total > 0 {
                    format!(
                        " | proj: {}/{}",
                        case.cross_project_matched, case.cross_project_total
                    )
                } else {
                    String::new()
                };
                println!(
                    "[{:15}] {:24} | T1:{:4} T3:{:4} T5:{:4}{}",
                    case.category, case.query, t1, t3, t5, cp
                );
                let failed_file = case.top1_hit == Some(false)
                    || case.top3_hit == Some(false)
                    || case.top5_hit == Some(false);
                let failed_proj = case.cross_project_matched < case.cross_project_total;
                if failed_file || failed_proj {
                    println!("  actual: {}", case.actual_top5.join(", "));
                }
            }

            println!("\nBenchmark Results (Queries: {}):", report.total_cases);
            if report.top1_total > 0 {
                println!(
                    "  Top-1: {}/{} ({:.1}%)",
                    report.top1_passed,
                    report.top1_total,
                    pct(report.top1_passed, report.top1_total)
                );
            }
            if report.top3_total > 0 {
                println!(
                    "  Top-3: {}/{} ({:.1}%)",
                    report.top3_passed,
                    report.top3_total,
                    pct(report.top3_passed, report.top3_total)
                );
            }
            if report.top5_total > 0 {
                println!(
                    "  Top-5: {}/{} ({:.1}%)",
                    report.top5_passed,
                    report.top5_total,
                    pct(report.top5_passed, report.top5_total)
                );
            }
            println!("  MRR:   {:.3}", report.mrr);
            println!(
                "  Noise Hits: {} / {} ({:.1}%)",
                report.noise_hits,
                report.total_returned_hits,
                pct(report.noise_hits, report.total_returned_hits)
            );
            if report.cross_project_total > 0 {
                println!(
                    "  Cross-Project Recall: {}/{} ({:.1}%)",
                    report.cross_project_matched,
                    report.cross_project_total,
                    pct(report.cross_project_matched, report.cross_project_total)
                );
            }

            if report.categories.len() > 1 {
                println!("\nBy Category:");
                for cat in &report.categories {
                    let t3_str = if cat.top3_total > 0 {
                        format!("{}/{}", cat.top3_passed, cat.top3_total)
                    } else {
                        "-".to_string()
                    };
                    let t5_str = if cat.top5_total > 0 {
                        format!("{}/{}", cat.top5_passed, cat.top5_total)
                    } else {
                        "-".to_string()
                    };
                    println!(
                        "  {:18} | cases: {:2} | Top-3: {:5} | Top-5: {:5}",
                        cat.category, cat.cases, t3_str, t5_str
                    );
                }
            }

            if let Some((run_id, suite_name)) = saved_run_id {
                println!("\nSaved benchmark run #{run_id} ({suite_name}).");
            }
            check_benchmark_thresholds(&report, min_top5, min_mrr)?;
        }
        BenchmarkCommands::History { limit } => {
            let runs = store.list_benchmark_runs(limit)?;
            if json {
                return print_json(&runs);
            }
            if runs.is_empty() {
                println!("No benchmark runs saved yet. Run `vos benchmark search --save`.");
            } else {
                for (idx, run) in runs.iter().enumerate() {
                    let prev = runs[idx + 1..]
                        .iter()
                        .find(|r| r.suite_name == run.suite_name);

                    let t1 = if run.top1_total > 0 {
                        format!("{:.1}%", pct(run.top1_passed, run.top1_total))
                    } else {
                        "-".to_string()
                    };
                    let t3 = if run.top3_total > 0 {
                        format!("{:.1}%", pct(run.top3_passed, run.top3_total))
                    } else {
                        "-".to_string()
                    };
                    let t5_val = pct(run.top5_passed, run.top5_total);
                    let t5_delta = prev
                        .filter(|p| p.top5_total > 0 && run.top5_total > 0)
                        .map(|p| {
                            let d = t5_val - pct(p.top5_passed, p.top5_total);
                            format!(" ({d:+.1}%)")
                        })
                        .unwrap_or_default();
                    let t5 = if run.top5_total > 0 {
                        format!("{t5_val:.1}%{t5_delta}")
                    } else {
                        "-".to_string()
                    };
                    let mrr_delta = prev
                        .map(|p| format!(" ({:+.3})", run.mrr - p.mrr))
                        .unwrap_or_default();
                    let noise = pct(run.noise_hits, run.total_returned_hits);
                    let cp = if run.cross_project_total > 0 {
                        format!(
                            "{:.1}%",
                            pct(run.cross_project_matched, run.cross_project_total)
                        )
                    } else {
                        "-".to_string()
                    };
                    println!(
                        "#{} {} | {} ({} q) | T1: {} | T3: {} | T5: {} | MRR: {:.3}{} | Noise: {:.1}% | Cross: {}",
                        run.id,
                        format_ts(run.created_at),
                        run.suite_name,
                        run.total_cases,
                        t1,
                        t3,
                        t5,
                        run.mrr,
                        mrr_delta,
                        noise,
                        cp
                    );
                }
            }
        }
        BenchmarkCommands::Gold { suite } => {
            let report = vos_bench::gold::run_gold_suite_file(&suite)?;
            if json {
                print_json(&report)?;
            } else {
                println!("Gold suite: {}", suite.display());
                print_run_summary("VOS", report.settings.k, &report.vos);
                print_run_summary("baseline", report.settings.k, &report.baseline);
                println!(
                    "Thresholds: MRR >= {:.3}, F1@{} >= {:.3}, yield >= {:.3}",
                    report.thresholds.min_mrr,
                    report.settings.k,
                    report.thresholds.min_f1,
                    report.thresholds.min_yield
                );
                for failure in &report.failures {
                    println!("FAIL: {failure}");
                }
                if report.passed {
                    println!("PASS");
                }
            }
            if !report.passed {
                anyhow::bail!("gold suite below thresholds: {}", report.failures.join("; "));
            }
        }
        BenchmarkCommands::Retrieval {
            dataset,
            kind,
            project,
            root,
            repo,
            fields,
            k,
            budget,
            bootstrap,
        } => {
            let cfg = vos_bench::driver::RetrievalDatasetConfig {
                dataset,
                kind: vos_bench::dataset::DatasetKind::parse(&kind)?,
                overrides: fields.into_overrides(),
                project,
                root,
                repo_filter: repo,
                settings: vos_bench::retrieval::EvalSettings { k, budget_tokens: budget },
                bootstrap: bootstrap.into_config(),
            };
            let report = vos_bench::driver::run_retrieval_dataset(store, &cfg)?;
            if json {
                return print_json(&report);
            }
            println!(
                "Dataset: {} ({:?}) | project {} | root {}",
                report.dataset, report.kind, report.project, report.root
            );
            println!(
                "Tasks: {} | skipped records: {} | filtered by repo: {} | without gold: {}",
                report.tasks, report.skipped_records, report.filtered_out, report.no_gold
            );
            print_run_summary("VOS", cfg.settings.k, &report.vos.summary);
            print_run_summary("baseline", cfg.settings.k, &report.baseline.summary);
            print_paired_report("RR delta (VOS - baseline)", &report.paired);
        }
        BenchmarkCommands::Run {
            tasks,
            agent,
            kind,
            fields,
            seed,
            budget,
            workdir,
            out,
            limit,
            bootstrap,
        } => {
            let cfg = vos_bench::driver::OutcomeRunConfig {
                tasks,
                kind: vos_bench::dataset::DatasetKind::parse(&kind)?,
                overrides: fields.into_overrides(),
                agent_command: agent,
                seed,
                budget_tokens: budget,
                workdir,
                out_dir: out,
                limit,
                bootstrap: bootstrap.into_config(),
            };
            let result = vos_bench::driver::run_outcome_dataset(&cfg)?;
            if json {
                return print_json(&result);
            }
            println!(
                "Tasks: {} | skipped records: {}",
                result.tasks_file, result.skipped_records
            );
            println!("ON outcomes:  {}", result.on_outcomes);
            println!("OFF outcomes: {}", result.off_outcomes);
            print_paired_report("Outcome delta (ON - OFF)", &result.report);
        }
        BenchmarkCommands::Paired {
            on,
            off,
            agent,
            seed,
            budget,
            bootstrap,
        } => {
            let conditions = vos_bench::paired::RunConditions {
                agent,
                seed,
                budget_tokens: budget,
            };
            let report = vos_bench::driver::compare_outcome_files(
                &on,
                &off,
                conditions,
                &bootstrap.into_config(),
            )?;
            if json {
                return print_json(&report);
            }
            print_paired_report("Outcome delta (ON - OFF)", &report);
        }
    }
    Ok(())
}

fn print_run_summary(label: &str, k: usize, summary: &vos_bench::retrieval::RunSummary) {
    println!(
        "{label:<8} MRR {:.3} | F1@{k} {:.3} | recall@{k} {:.3} | yield {:.3} | cases {}",
        summary.mrr,
        summary.mean_f1_at_k,
        summary.mean_recall_at_k,
        summary.mean_budgeted_yield,
        summary.cases
    );
}

fn print_paired_report(label: &str, report: &vos_bench::paired::PairedReport) {
    let d = &report.delta;
    println!(
        "{label}: {:+.3} [{:+.3}, {:+.3}] at {:.0}% ({} resamples) -> {}",
        d.estimate,
        d.lower,
        d.upper,
        d.confidence * 100.0,
        d.resamples,
        report.verdict
    );
    println!(
        "Paired tasks: {} | means {:.3} vs {:.3} | wins {} / losses {} / ties {}",
        report.paired_tasks, report.on_mean, report.off_mean, report.wins, report.losses, report.ties
    );
    if !report.unpaired_task_ids.is_empty() {
        println!(
            "Unpaired (excluded): {}",
            report.unpaired_task_ids.join(", ")
        );
    }
    if !report.conditions.agent.is_empty() {
        println!(
            "Conditions: agent `{}` | seed {} | budget {}",
            report.conditions.agent, report.conditions.seed, report.conditions.budget_tokens
        );
    }
}

fn check_benchmark_thresholds(
    report: &vos_core::SearchBenchmarkReport,
    min_top5: Option<f64>,
    min_mrr: Option<f64>,
) -> Result<()> {
    if let Some(req_top5) = min_top5
        && report.top5_total > 0
    {
        let actual_top5 = pct(report.top5_passed, report.top5_total);
        if actual_top5 + f64::EPSILON < req_top5 {
            anyhow::bail!(
                "benchmark Top-5 {:.1}% fell below required --min-top5 {:.1}%",
                actual_top5,
                req_top5
            );
        }
    }
    if let Some(req_mrr) = min_mrr
        && report.mrr + f64::EPSILON < req_mrr
    {
        anyhow::bail!(
            "benchmark MRR {:.3} fell below required --min-mrr {:.3}",
            report.mrr,
            req_mrr
        );
    }
    Ok(())
}

fn fmt_hit(ok: bool) -> &'static str {
    if ok { "PASS" } else { "FAIL" }
}

fn pct(passed: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        (passed as f64 / total as f64) * 100.0
    }
}

fn parse_line_range_arg(raw: Option<&str>) -> Result<(Option<usize>, Option<usize>)> {
    let Some(spec) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((None, None));
    };
    let sep = if spec.contains(':') { ':' } else { '-' };
    if let Some((a, b)) = spec.split_once(sep) {
        let start = a
            .trim()
            .parse::<usize>()
            .with_context(|| format!("invalid start line in '{spec}'"))?;
        let end = if b.trim().is_empty() {
            None
        } else {
            Some(
                b.trim()
                    .parse::<usize>()
                    .with_context(|| format!("invalid end line in '{spec}'"))?,
            )
        };
        Ok((Some(start), end))
    } else {
        let single = spec
            .parse::<usize>()
            .with_context(|| format!("invalid line number '{spec}'"))?;
        Ok((Some(single), Some(single)))
    }
}

/// Foreground watch loop shared by `vos watch` and `vos index --watch`.
fn run_watch(
    store: &mut Store,
    root: &Path,
    project: Option<&str>,
    interval_ms: u64,
    no_ignore: bool,
    json: bool,
) -> Result<()> {
    let interval = std::time::Duration::from_millis(interval_ms.max(100));
    if !json {
        println!(
            "Watching {} ({}) every {}ms (Ctrl+C to stop)...",
            root.display(),
            project.unwrap_or("unassigned"),
            interval.as_millis()
        );
    }
    watch_path_with_options(
        store,
        root,
        project,
        WatchOptions {
            interval,
            no_ignore,
            max_iterations: None,
        },
        |event| {
            let ts = Local::now().format("%H:%M:%S");
            match event {
                WatchEvent::Synced(report) if json => {
                    let _ = print_json(&JsonIndexReport::from(report));
                }
                WatchEvent::Synced(report) => println!(
                    "[{ts}] scanned: {} | reused: {} | updated: {} (+{} ~{} ^{}) | deleted: {} | dirs: {} | rels: {} ({}ms)",
                    report.scanned,
                    report.reused,
                    report.added + report.modified + report.restored,
                    report.added,
                    report.modified,
                    report.restored,
                    report.deleted,
                    report.changed_dirs,
                    report.relations,
                    report.elapsed.as_millis()
                ),
                WatchEvent::Failed(err) if json => {
                    let _ = print_json(&serde_json::json!({ "error": err.to_string(), "retrying": true }));
                }
                WatchEvent::Failed(err) => eprintln!("[{ts}] index failed, retrying next cycle: {err}"),
            }
        },
    )?;
    Ok(())
}

fn resolve_watch_target(
    store: &Store,
    target: Option<&str>,
    explicit_project: Option<String>,
) -> Result<(PathBuf, Option<String>)> {
    if let Some(raw) = target
        && let Some(proj) = store.get_project_by_name(raw)?
    {
        let root = proj.root_path.ok_or_else(|| {
            anyhow::anyhow!("project '{raw}' has no root_path; pass a filesystem path")
        })?;
        return Ok((PathBuf::from(root), Some(proj.name)));
    }
    let path = target.map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    Ok((path, explicit_project))
}

fn default_db_path() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    match home {
        Some(dir) => PathBuf::from(dir).join(".vos").join("vos.db"),
        None => PathBuf::from(".vos").join("vos.db"),
    }
}

fn format_ts(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|dt| {
            dt.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| ts.to_string())
}

fn format_day(ts: i64) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| ts.to_string())
}

fn format_relative(ts: i64) -> String {
    let diff = now_unix().saturating_sub(ts);
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{} minute(s) ago", diff / 60)
    } else if diff < 86_400 {
        format!("{} hour(s) ago", diff / 3600)
    } else {
        format!("{} day(s) ago", diff / 86_400)
    }
}

fn display_relative<'a>(path: &'a str, root: &str) -> &'a str {
    if root.is_empty() {
        return path;
    }
    let trimmed = root.trim_end_matches(['/', '\\']);
    path.strip_prefix(trimmed)
        .map(|rest| rest.trim_start_matches(['/', '\\']))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(path)
}

fn parse_since_arg(raw: &str) -> Result<i64> {
    parse_since_arg_at(raw, now_unix(), Local::now().date_naive())
}

fn parse_since_arg_at(raw: &str, reference_now: i64, today: NaiveDate) -> Result<i64> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();

    match lower.as_str() {
        "today" => return local_midnight_timestamp(today, trimmed),
        "yesterday" => {
            let yday = today
                .pred_opt()
                .ok_or_else(|| anyhow::anyhow!("cannot resolve date before {today}"))?;
            return local_midnight_timestamp(yday, trimmed);
        }
        _ => {}
    }

    for (suffix, unit_secs) in [('h', 3_600_i64), ('d', 86_400_i64), ('w', 604_800_i64)] {
        if let Some(num_str) = lower.strip_suffix(suffix)
            && let Ok(amount) = num_str.parse::<i64>()
            && amount >= 0
        {
            return Ok(reference_now.saturating_sub(amount.saturating_mul(unit_secs)));
        }
    }

    let date = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|e| {
        anyhow::anyhow!(
            "invalid since '{trimmed}' (expected YYYY-MM-DD, Nh, Nd, Nw, today, or yesterday): {e}"
        )
    })?;
    local_midnight_timestamp(date, trimmed)
}

fn local_midnight_timestamp(date: NaiveDate, label: &str) -> Result<i64> {
    let naive_dt = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| anyhow::anyhow!("invalid midnight for {label}"))?;
    let local_dt = Local
        .from_local_datetime(&naive_dt)
        .earliest()
        .ok_or_else(|| anyhow::anyhow!("cannot resolve local time for {label}"))?;
    Ok(local_dt.timestamp())
}

fn render_graph_tree(nodes: &[GraphTreeNode], root_prefix: &str, prefix: &str, is_incoming: bool) {
    for (idx, node) in nodes.iter().enumerate() {
        let is_last = idx + 1 == nodes.len();
        let branch = if is_last { "└─" } else { "├─" };
        let rel_path = display_relative(&node.object.path, root_prefix);
        let arrow = if is_incoming { "<- " } else { "" };
        println!(
            "{prefix}{branch} {arrow}{rel_path} [{}]",
            node.relation_type
        );
        if !node.children.is_empty() {
            let child_prefix = if is_last {
                format!("{prefix}   ")
            } else {
                format!("{prefix}│  ")
            };
            render_graph_tree(&node.children, root_prefix, &child_prefix, is_incoming);
        }
    }
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    if is_compact_json() {
        println!("{}", serde_json::to_string(value)?);
    } else {
        println!("{}", serde_json::to_string_pretty(value)?);
    }
    Ok(())
}

fn eprint_json<T: serde::Serialize>(value: &T) -> Result<()> {
    if is_compact_json() {
        eprintln!("{}", serde_json::to_string(value)?);
    } else {
        eprintln!("{}", serde_json::to_string_pretty(value)?);
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct JsonInitReport<'a> {
    project: &'a vos_core::Project,
    project_created: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_report: Option<JsonIndexReport>,
    mcp_configs: &'a [vos_indexer::McpConfigStatus],
    #[serde(skip_serializing_if = "<[vos_indexer::McpConfigStatus]>::is_empty")]
    hook_configs: &'a [vos_indexer::McpConfigStatus],
    #[serde(skip_serializing_if = "<[vos_indexer::McpConfigStatus]>::is_empty")]
    agent_configs: &'a [vos_indexer::McpConfigStatus],
}

#[derive(serde::Serialize)]
struct JsonIndexReport {
    scanned: usize,
    added: usize,
    modified: usize,
    restored: usize,
    unchanged: usize,
    deleted: usize,
    skipped: usize,
    relations: usize,
    reused: usize,
    changed_dirs: usize,
    root_hash: String,
    elapsed_ms: u128,
}

#[derive(serde::Serialize)]
struct JsonStatusWithExperimental<'a> {
    #[serde(flatten)]
    status: &'a vos_core::ProjectStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_prediction: Option<vos_core::RecoveryPrediction>,
}

#[derive(serde::Serialize)]
struct JsonGraphWithExperimental<'a> {
    #[serde(flatten)]
    graph: &'a vos_core::ProjectGraph,
    #[serde(skip_serializing_if = "Option::is_none")]
    hub_importance: Option<Vec<vos_core::HubImportance>>,
}

#[derive(serde::Serialize)]
struct JsonCoverageWithExperimental<'a> {
    #[serde(flatten)]
    coverage: &'a vos_core::ProjectCoverage,
    #[serde(skip_serializing_if = "Option::is_none")]
    doc_quality: Option<vos_core::DocQualityReport>,
}

#[derive(serde::Serialize)]
struct JsonWhyWithExperimental<'a> {
    #[serde(flatten)]
    why: &'a vos_core::ObjectWhy,
    #[serde(skip_serializing_if = "Option::is_none")]
    experimental_impact: Option<vos_core::ObjectImpact>,
}

#[derive(serde::Serialize)]
struct JsonBenchmarkSaveResult<'a> {
    #[serde(flatten)]
    report: &'a vos_core::SearchBenchmarkReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved_run_id: Option<i64>,
}

#[derive(serde::Serialize)]
struct JsonStartWithExperimental<'a> {
    #[serde(flatten)]
    start: &'a vos_core::ProjectStart,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_prediction: Option<vos_core::RecoveryPrediction>,
}

#[derive(serde::Serialize)]
struct JsonContinueHub<'a> {
    object: &'a vos_core::ObjectRecord,
    outgoing_count: usize,
    incoming_count: usize,
}

#[derive(serde::Serialize)]
struct JsonContinueReport<'a> {
    resume: &'a vos_core::ProjectResume,
    continue_from: &'a [vos_core::ContinueSuggestion],
    recent_events: &'a [vos_core::EventRecord],
    open_questions: &'a [String],
    ownership_areas: &'a [vos_core::AreaOwnership],
    coverage_warnings: &'a [vos_core::AreaCoverage],
    dependency_hubs: Vec<JsonContinueHub<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_session: Option<&'a vos_core::WorkSession>,
    #[serde(skip_serializing_if = "Option::is_none")]
    git: Option<&'a vos_core::GitContext>,
    #[serde(skip_serializing_if = "is_zero_usize")]
    stale_facts_count: usize,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    active_leases: &'a [vos_core::AreaLease],
    #[serde(skip_serializing_if = "Option::is_none")]
    latest_handoff: Option<&'a vos_core::AgentHandoff>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_prediction: Option<vos_core::RecoveryPrediction>,
}

impl<'a> JsonContinueReport<'a> {
    fn from_continue(
        cont: &'a vos_core::ProjectContinue,
        recovery_prediction: Option<vos_core::RecoveryPrediction>,
    ) -> Self {
        Self {
            resume: &cont.resume,
            continue_from: &cont.continue_from,
            recent_events: &cont.recent_events,
            open_questions: &cont.open_questions,
            ownership_areas: &cont.ownership_areas,
            coverage_warnings: &cont.coverage_warnings,
            dependency_hubs: cont
                .dependency_hubs
                .iter()
                .map(|hub| JsonContinueHub {
                    object: &hub.object,
                    outgoing_count: hub.outgoing_count,
                    incoming_count: hub.incoming_count,
                })
                .collect(),
            last_session: cont.last_session.as_ref(),
            git: cont.git.as_ref(),
            stale_facts_count: cont.stale_facts_count,
            active_leases: &cont.active_leases,
            latest_handoff: cont.latest_handoff.as_ref(),
            recovery_prediction,
        }
    }
}

const fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

fn print_cognitive_summary(
    stale_facts: usize,
    leases: &[vos_core::AreaLease],
    handoff: Option<&vos_core::AgentHandoff>,
) {
    if stale_facts == 0 && leases.is_empty() && handoff.is_none() {
        return;
    }
    println!("\nCognitive Bus:");
    if stale_facts > 0 {
        println!("  Stale facts needing re-check: {stale_facts} (run `vos fact list`)");
    }
    for lease in leases {
        println!(
            "  Lease: {} claimed by {} (until {})",
            lease.area,
            lease.agent_id,
            format_day(lease.expires_at)
        );
    }
    if let Some(h) = handoff {
        println!(
            "  Latest handoff ({} -> {}): {}",
            h.from_agent,
            h.to_agent.as_deref().unwrap_or("anyone"),
            h.summary
        );
    }
}

/// Runs a Claude Code hook. Hooks must never break a session, so every failure is
/// swallowed: only a successful `Output` is printed, and the process exits 0.
fn run_hook(db_path: &Path, event: CliHookEvent, json: bool) {
    let mut stdin = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut stdin);
    let fallback_cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let event = match event {
        CliHookEvent::SessionStart => HookEvent::SessionStart,
        CliHookEvent::PostEdit => HookEvent::PostEdit,
    };
    let outcome = Store::open(db_path)
        .map_err(anyhow::Error::from)
        .and_then(|mut store| Ok(run_claude_hook(&mut store, event, &stdin, &fallback_cwd)?));
    match outcome {
        Ok(HookOutcome::Output(text)) => println!("{text}"),
        Ok(HookOutcome::Indexed { project, path }) if json => {
            let _ = print_json(&serde_json::json!({ "indexed": path, "project": project }));
        }
        Ok(_) => {}
        Err(err) => tracing::debug!("vos hook skipped: {err:#}"),
    }
}

fn handle_ide(store: &Store, action: IdeCommands, json: bool) -> Result<()> {
    match action {
        IdeCommands::Status { path } => {
            let path = match path {
                Some(path) => path,
                None => std::env::current_dir()?,
            };
            let status = ide_status(store, &path)?;
            if json {
                return print_json(&status);
            }
            print_ide_status(&status);
        }
    }
    Ok(())
}

fn print_ide_status(status: &IdeStatus) {
    let Some(project) = status.project.as_deref() else {
        println!("Not inside a registered VOS project.");
        return;
    };
    println!("Project: {project}");
    match &status.session {
        Some(s) => println!(
            "Session: open since {} ({:?}, score {})",
            s.started_at, s.predicted_difficulty, s.predicted_score
        ),
        None => println!("Session: none open"),
    }
    if let Some(roi) = &status.roi {
        println!(
            "Token ROI: {} saved over {} call(s) ({:.1}%)",
            roi.saved_tokens,
            roi.calls,
            roi.savings_ratio * 100.0
        );
    }
    println!("Friction warnings: {}", status.frictions);
}

fn handle_plugin(store: &Store, action: PluginCommands, json: bool) -> Result<()> {
    match action {
        PluginCommands::Export { out, project, force, min_sessions, min_quality } => {
            let options = PluginExportOptions {
                force,
                playbooks_project: project,
                playbook_options: PlaybookOptions { min_sessions, min_quality },
            };
            let report = export_claude_plugin(store, &out, &options)?;
            if json {
                return print_json(&report);
            }
            println!("Claude Code plugin marketplace: {}", report.root);
            for file in &report.files {
                println!("  - {} [{}]", file.path, file.status);
            }
            for path in &report.playbook_skills {
                println!("  - {path} [playbook]");
            }
            println!("Install inside Claude Code:");
            for command in &report.install_commands {
                println!("  {command}");
            }
        }
    }
    Ok(())
}

fn handle_skill(store: &Store, action: SkillCommands, json: bool) -> Result<()> {
    match action {
        SkillCommands::List { project, min_sessions, min_quality } => {
            let opts = PlaybookOptions { min_sessions, min_quality };
            let playbooks = store.distill_playbooks(&project, opts)?;
            if json {
                return print_json(&playbooks);
            }
            if playbooks.is_empty() {
                println!(
                    "No playbooks yet: an area needs {min_sessions} ended session(s) with changes and quality >= {min_quality}."
                );
            }
            for pb in playbooks {
                println!(
                    "{} [{}] sessions={} quality={:.1} steps={} rules={} pitfalls={}",
                    pb.name,
                    pb.area,
                    pb.evidence_sessions.len(),
                    pb.mean_quality,
                    pb.steps.len(),
                    pb.rules.len(),
                    pb.pitfalls.len()
                );
            }
        }
        SkillCommands::Export { project, out, min_sessions, min_quality } => {
            let opts = PlaybookOptions { min_sessions, min_quality };
            let out = match out {
                Some(dir) => dir,
                None => store.default_skills_dir(&project)?,
            };
            let export = store.export_skills(&project, &out, opts)?;
            if json {
                return print_json(&export);
            }
            for path in &export.written {
                println!("wrote {path}");
            }
            for path in &export.skipped_user_authored {
                println!("skipped {path} (not generated by VOS)");
            }
            if export.playbooks.is_empty() {
                println!("No playbooks to export.");
            }
        }
        SkillCommands::Taxonomy { project } => {
            let t = store.memory_taxonomy(&project)?;
            if json {
                return print_json(&t);
            }
            println!(
                "{}: episodic={} semantic={} procedural={}",
                t.project_name, t.episodic, t.semantic, t.procedural
            );
            for k in t.kinds {
                println!("  {:<10} {:<9} {}", k.class, k.kind, k.count);
            }
        }
    }
    Ok(())
}

fn handle_friction(store: &mut Store, action: FrictionCommands, json: bool) -> Result<()> {
    match action {
        FrictionCommands::Add {
            project,
            symptom,
            avoid,
            resolution,
            file,
            symbol,
        } => {
            let fr = store.add_friction(FrictionInput {
                project_name: &project,
                symptom: &symptom,
                avoid_pattern: &avoid,
                resolution: resolution.as_deref(),
                path: file.as_deref(),
                symbol: symbol.as_deref(),
            })?;
            if json {
                return print_json(&fr);
            }
            println!(
                "Friction [{}] ({:?}, c={:.2}, hits={}): avoid '{}' (symptom: {})",
                fr.id, fr.status, fr.confidence, fr.hits_count, fr.avoid_pattern, fr.symptom
            );
        }
        FrictionCommands::List {
            project,
            all,
            limit,
        } => {
            let items = store.list_frictions(project.as_deref(), all, limit)?;
            if json {
                return print_json(&items);
            }
            if items.is_empty() {
                println!("No friction warnings recorded.");
            } else {
                for fr in items {
                    println!(
                        "{} [{:?} c={:.2} x{}] avoid '{}' | symptom: {}",
                        fr.id, fr.status, fr.confidence, fr.hits_count, fr.avoid_pattern, fr.symptom
                    );
                }
            }
        }
        FrictionCommands::Confirm { id } => {
            let fr = store.confirm_friction(&id)?;
            if json {
                return print_json(&fr);
            }
            println!("Confirmed friction [{}] ({:?}, c={:.2})", fr.id, fr.status, fr.confidence);
        }
        FrictionCommands::Dismiss { id } => {
            let fr = store.dismiss_friction(&id)?;
            if json {
                return print_json(&fr);
            }
            println!("Dismissed friction [{}] ({:?})", fr.id, fr.status);
        }
    }
    Ok(())
}

fn handle_fact(store: &mut Store, action: FactCommands, json: bool) -> Result<()> {
    match action {
        FactCommands::Add {
            text,
            project,
            file,
            symbol,
            author,
            proposed,
            rule,
        } => {
            let add = match (proposed, rule) {
                (true, true) => Store::propose_rule,
                (true, false) => Store::propose_fact,
                (false, true) => Store::add_rule,
                (false, false) => Store::add_fact,
            };
            let fact = add(
                store,
                project.as_deref(),
                &text,
                file.as_deref(),
                symbol.as_deref(),
                author.as_deref(),
            )?;
            if json {
                return print_json(&fact);
            }
            println!(
                "{} saved: {} ({}{})",
                if fact.kind == vos_core::FactKind::Rule { "Rule" } else { "Fact" },
                fact.id,
                fact.status,
                fact.path
                    .as_deref()
                    .map(|p| format!(" @ {p}"))
                    .unwrap_or_default()
            );
        }
        FactCommands::List {
            project,
            all,
            limit,
        } => {
            let facts = store.list_facts(project.as_deref(), all, limit)?;
            if json {
                return print_json(&facts);
            }
            if facts.is_empty() {
                println!("No facts recorded.");
            } else {
                for f in facts {
                    println!(
                        "- [{} | {} | {} | {}] {} ({})",
                        f.status,
                        f.kind,
                        f.scope(),
                        f.id,
                        f.fact_text,
                        f.path.as_deref().unwrap_or("no file anchor")
                    );
                }
            }
        }
        FactCommands::Verify { id, evidence } => {
            let fact = store.verify_fact(&id, &evidence)?;
            if json {
                return print_json(&fact);
            }
            println!(
                "Verified fact {} ({}; evidence: {})",
                fact.id,
                fact.status,
                fact.evidence.as_deref().unwrap_or("-")
            );
        }
        FactCommands::Archive { id } => {
            store.archive_fact(&id)?;
            if json {
                return print_json(&serde_json::json!({ "archived": id }));
            }
            println!("Archived fact {id}.");
        }
    }
    Ok(())
}

fn print_git_context(git: &vos_core::GitContext) {
    println!("\nGit:");
    if git.is_dirty {
        println!(
            "  branch: {} | dirty (modified: {}, staged: {}, untracked: {})",
            git.branch, git.modified_count, git.staged_count, git.untracked_count
        );
    } else {
        println!("  branch: {} | clean", git.branch);
    }
    for entry in git.changed_files.iter().take(6) {
        println!("    - {entry}");
    }
    let total_dirty = git.modified_count + git.staged_count + git.untracked_count;
    if total_dirty > git.changed_files.iter().take(6).count() {
        let shown = git.changed_files.iter().take(6).count();
        println!("    ... and {} more", total_dirty - shown);
    }
    if let Some(ref hash) = git.last_commit_hash {
        let subj = git.last_commit_subject.as_deref().unwrap_or("");
        match git.last_commit_at {
            Some(ts) => println!("  last commit: {hash} — {subj} ({})", format_relative(ts)),
            None => println!("  last commit: {hash} — {subj}"),
        }
    }
}

fn print_recovery_prediction(pred: &vos_core::RecoveryPrediction) {
    println!("\nExperimental Insights:");
    println!(
        "  Recovery Difficulty: {} (score: {})",
        pred.difficulty, pred.score
    );
    println!("  Factors:");
    for factor in &pred.factors {
        println!("    + {factor}");
    }
}

fn print_last_session(sess: &vos_core::WorkSession) {
    println!("\nLast work session:");
    if let Some(ended) = sess.ended_at {
        let dur = sess.duration_secs.unwrap_or(0);
        println!(
            "  Ended {} ({}) | Duration: {} | Files touched: {}",
            format_relative(ended),
            format_day(ended),
            format_duration(dur),
            sess.files_changed_count
        );
    } else {
        println!(
            "  Active since {} ({}) | Predicted: {} (score: {})",
            format_relative(sess.started_at),
            format_day(sess.started_at),
            sess.predicted_difficulty,
            sess.predicted_score
        );
    }
    if let Some(ref rp) = sess.return_point {
        println!("  Return point: {rp}");
    }
    if let Some(q) = sess.recovery_quality {
        println!("  Quality: {q}/5");
    }
    if !sess.productive_areas.is_empty() {
        println!("  Productive areas: {}", sess.productive_areas.join(", "));
    }
    if let Some(ref note) = sess.stop_note {
        println!("  Note: {note}");
    } else if let Some(ref note) = sess.start_note {
        println!("  Start note: {note}");
    }
}

fn format_duration(secs: i64) -> String {
    let s = secs.max(0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

impl From<&vos_indexer::IndexReport> for JsonIndexReport {
    fn from(report: &vos_indexer::IndexReport) -> Self {
        Self {
            scanned: report.scanned,
            added: report.added,
            modified: report.modified,
            restored: report.restored,
            unchanged: report.unchanged,
            deleted: report.deleted,
            skipped: report.skipped,
            relations: report.relations,
            reused: report.reused,
            changed_dirs: report.changed_dirs,
            root_hash: report.root_hash.clone(),
            elapsed_ms: report.elapsed.as_millis(),
        }
    }
}

#[derive(serde::Serialize)]
struct JsonAllIndexEntry {
    project: String,
    #[serde(flatten)]
    report: JsonIndexReport,
}

#[derive(serde::Serialize)]
struct JsonAllIndexReport {
    projects: Vec<JsonAllIndexEntry>,
    skipped_projects: Vec<String>,
    total_scanned: usize,
    total_added: usize,
    total_modified: usize,
    total_restored: usize,
    total_unchanged: usize,
    total_deleted: usize,
    total_relations: usize,
}

fn index_all_projects(store: &mut Store, options: IndexOptions) -> Result<JsonAllIndexReport> {
    let projects = store.list_projects()?;
    let mut entries = Vec::new();
    let mut skipped_projects = Vec::new();
    let mut total_scanned = 0_usize;
    let mut total_added = 0_usize;
    let mut total_modified = 0_usize;
    let mut total_restored = 0_usize;
    let mut total_unchanged = 0_usize;
    let mut total_deleted = 0_usize;
    let mut total_relations = 0_usize;

    for item in projects {
        let Some(root) = item.project.root_path.as_deref() else {
            skipped_projects.push(format!("{} (no root_path)", item.project.name));
            continue;
        };
        let root_path = Path::new(root);
        if !root_path.exists() {
            skipped_projects.push(format!("{} (missing: {root})", item.project.name));
            continue;
        }
        let report = index_path_with_options(
            store,
            root_path,
            Some(&item.project.name),
            options,
        )?;
        total_scanned += report.scanned;
        total_added += report.added;
        total_modified += report.modified;
        total_restored += report.restored;
        total_unchanged += report.unchanged;
        total_deleted += report.deleted;
        total_relations += report.relations;
        entries.push(JsonAllIndexEntry {
            project: item.project.name,
            report: JsonIndexReport::from(&report),
        });
    }

    Ok(JsonAllIndexReport {
        projects: entries,
        skipped_projects,
        total_scanned,
        total_added,
        total_modified,
        total_restored,
        total_unchanged,
        total_deleted,
        total_relations,
    })
}

fn print_all_index_report(batch: &JsonAllIndexReport) {
    if batch.projects.is_empty() {
        println!("No registered projects with accessible paths to index.");
    } else {
        for entry in &batch.projects {
            let upd = entry.report.added + entry.report.modified + entry.report.restored;
            println!(
                "{:<14} | scanned: {:>4} | updated: {:>3} | unchanged: {:>4} | deleted: {:>2} | rels: {:>4} | {}ms",
                entry.project,
                entry.report.scanned,
                upd,
                entry.report.unchanged,
                entry.report.deleted,
                entry.report.relations,
                entry.report.elapsed_ms
            );
        }
        println!(
            "\nTotal ({} projects): scanned={} updated={} unchanged={} deleted={} relations={}",
            batch.projects.len(),
            batch.total_scanned,
            batch.total_added + batch.total_modified + batch.total_restored,
            batch.total_unchanged,
            batch.total_deleted,
            batch.total_relations
        );
    }
    for skipped in &batch.skipped_projects {
        println!("Skipped: {skipped}");
    }
}

fn collect_all_statuses(
    store: &Store,
    experimental: bool,
) -> Result<
    Vec<(
        vos_core::ProjectStatus,
        Option<vos_core::RecoveryPrediction>,
    )>,
> {
    let projects = store.list_projects()?;
    let mut rows = Vec::with_capacity(projects.len());
    for item in projects {
        let st = store.project_status(&item.project.name)?;
        let pred = if experimental {
            Some(store.predict_recovery_difficulty(&st))
        } else {
            None
        };
        rows.push((st, pred));
    }
    rows.sort_by(|a, b| {
        b.0.critical_risk_count
            .cmp(&a.0.critical_risk_count)
            .then_with(|| b.0.high_risk_count.cmp(&a.0.high_risk_count))
            .then_with(|| b.0.last_change_at.cmp(&a.0.last_change_at))
            .then_with(|| a.0.project.name.cmp(&b.0.project.name))
    });
    Ok(rows)
}

fn print_all_statuses(
    rows: &[(
        vos_core::ProjectStatus,
        Option<vos_core::RecoveryPrediction>,
    )],
) {
    if rows.is_empty() {
        println!("No projects registered yet.");
        return;
    }
    for (st, pred) in rows {
        let last = st
            .last_change_at
            .map(format_day)
            .unwrap_or_else(|| "never".to_string());
        let exp_col = match pred {
            Some(p) => format!(" | diff: {:<6} ({})", p.difficulty.as_str(), p.score),
            None => String::new(),
        };
        println!(
            "{:<14} | {:<7} | crit: {:>2} | high: {:>2} | cov: {:>5.1}% ({:<7}) | files: {:>3} | last: {}{}",
            st.project.name,
            st.health.as_str(),
            st.critical_risk_count,
            st.high_risk_count,
            st.coverage_ratio,
            st.documentation_health.as_str(),
            st.active_objects,
            last,
            exp_col
        );
    }
}

fn resolve_snapshot_diff(
    store: &Store,
    from_id: Option<i64>,
    to_id: Option<i64>,
    live: bool,
    project: Option<String>,
) -> Result<vos_core::SnapshotDiff> {
    if live {
        let target_project = match project {
            Some(name) => name,
            None => {
                let id = from_id.ok_or_else(|| {
                    anyhow::anyhow!("provide --project <name> or baseline snapshot ID with --live")
                })?;
                store.get_snapshot(id)?.project_name
            }
        };
        Ok(store.compare_snapshot_to_live(&target_project, from_id)?)
    } else {
        let from =
            from_id.ok_or_else(|| anyhow::anyhow!("provide <FROM_ID> <TO_ID>, or use --live"))?;
        let to = to_id.ok_or_else(|| {
            anyhow::anyhow!("provide <TO_ID> (or pass --live to compare against current state)")
        })?;
        Ok(store.compare_snapshots(from, to)?)
    }
}

fn refresh_project_index_if_present(store: &mut Store, project_name: &str) -> Result<()> {
    if let Some(proj) = store.get_project_by_name(project_name)?
        && let Some(root) = proj.root_path.as_deref()
    {
        let root_path = Path::new(root);
        if root_path.exists() {
            index_path_with_options(
                store,
                root_path,
                Some(&proj.name),
                IndexOptions::default(),
            )?;
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct JsonProjectRemoveReport {
    project: String,
    removed_objects: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_since_supports_relative_units_keywords_and_dates() {
        let now = 1_760_000_000_i64;
        let today = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();

        assert_eq!(
            parse_since_arg_at("12h", now, today).unwrap(),
            now - 12 * 3_600
        );
        assert_eq!(
            parse_since_arg_at("7d", now, today).unwrap(),
            now - 7 * 86_400
        );
        assert_eq!(
            parse_since_arg_at("2W", now, today).unwrap(),
            now - 14 * 86_400
        );
        assert_eq!(parse_since_arg_at("0d", now, today).unwrap(), now);

        let today_ts = parse_since_arg_at(" today ", now, today).unwrap();
        let yesterday_ts = parse_since_arg_at("YESTERDAY", now, today).unwrap();
        let explicit_ts = parse_since_arg_at("2026-11-24", now, today).unwrap();
        assert_eq!(today_ts, explicit_ts);
        assert_eq!(today_ts - yesterday_ts, 86_400);
    }

    #[test]
    fn parse_since_rejects_invalid_inputs() {
        let now = 1_760_000_000_i64;
        let today = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();

        for bad in ["", "-3d", "abc", "2026-13-40", "5m"] {
            assert!(
                parse_since_arg_at(bad, now, today).is_err(),
                "expected error for '{bad}'"
            );
        }
    }

    #[test]
    fn benchmark_thresholds_accept_passing_metrics() {
        let report = vos_core::SearchBenchmarkReport {
            total_cases: 10,
            top1_passed: 2,
            top1_total: 2,
            top3_passed: 5,
            top3_total: 5,
            top5_passed: 9,
            top5_total: 10,
            mrr: 0.85,
            noise_hits: 0,
            total_returned_hits: 40,
            cross_project_matched: 2,
            cross_project_total: 2,
            categories: Vec::new(),
            cases: Vec::new(),
        };
        assert!(check_benchmark_thresholds(&report, Some(90.0), Some(0.85)).is_ok());
    }

    #[test]
    fn benchmark_thresholds_reject_failing_top5_or_mrr() {
        let report = vos_core::SearchBenchmarkReport {
            total_cases: 10,
            top1_passed: 1,
            top1_total: 2,
            top3_passed: 4,
            top3_total: 5,
            top5_passed: 8,
            top5_total: 10,
            mrr: 0.72,
            noise_hits: 0,
            total_returned_hits: 40,
            cross_project_matched: 2,
            cross_project_total: 2,
            categories: Vec::new(),
            cases: Vec::new(),
        };
        assert!(check_benchmark_thresholds(&report, Some(85.0), None).is_err());
        assert!(check_benchmark_thresholds(&report, None, Some(0.75)).is_err());
    }
}
