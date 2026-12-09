use serde::{Deserialize, Serialize};

const fn is_zero(v: &usize) -> bool {
    *v == 0
}
use std::fmt;

/// Classification of an indexed filesystem object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ObjectKind {
    Code,
    Note,
    Doc,
    Config,
    Model,
    Media,
    Other,
}

impl ObjectKind {
    /// Returns the canonical lowercase string stored in SQLite.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Note => "note",
            Self::Doc => "doc",
            Self::Config => "config",
            Self::Model => "model",
            Self::Media => "media",
            Self::Other => "other",
        }
    }

    /// Parses a stored kind string, falling back to `Other` for unknown values.
    pub fn from_db(value: &str) -> Self {
        match value {
            "code" => Self::Code,
            "note" => Self::Note,
            "doc" => Self::Doc,
            "config" => Self::Config,
            "model" => Self::Model,
            "media" => Self::Media,
            _ => Self::Other,
        }
    }

    /// Returns true if text content should be chunked for full-text search.
    pub fn is_text_indexable(&self) -> bool {
        matches!(self, Self::Code | Self::Note | Self::Config)
    }

    /// Returns true for core project work files (code, notes, docs, configs) over static assets.
    pub fn is_primary_work_kind(&self) -> bool {
        matches!(self, Self::Code | Self::Note | Self::Doc | Self::Config)
    }

    /// Relative priority used to surface human-meaningful files in `vos context`.
    pub fn context_priority(&self) -> i64 {
        match self {
            Self::Note => 100,
            Self::Doc => 90,
            Self::Code => 80,
            Self::Model => 70,
            Self::Config => 50,
            Self::Media => 20,
            Self::Other => 10,
        }
    }
}

impl fmt::Display for ObjectKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle event recorded for project timeline recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum EventType {
    Added,
    Modified,
    Deleted,
    Restored,
    Tagged,
}

impl EventType {
    /// Returns the canonical lowercase string stored in SQLite.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Restored => "restored",
            Self::Tagged => "tagged",
        }
    }

    /// Parses a stored event type string.
    pub fn from_db(value: &str) -> Self {
        match value {
            "added" => Self::Added,
            "modified" => Self::Modified,
            "deleted" => Self::Deleted,
            "restored" => Self::Restored,
            "tagged" => Self::Tagged,
            _ => Self::Modified,
        }
    }
}

impl fmt::Display for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Top-level project grouping objects and timeline events.
#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub root_path: Option<String>,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Aggregated overview returned by `vos project list`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectSummary {
    pub project: Project,
    pub active_objects: usize,
    pub deleted_objects: usize,
    pub last_indexed_at: Option<i64>,
}

/// Persisted file or artifact tracked by VOS.
#[derive(Debug, Clone, Serialize)]
pub struct ObjectRecord {
    pub id: String,
    pub project_id: Option<String>,
    pub path: String,
    pub kind: ObjectKind,
    pub title: String,
    pub summary: Option<String>,
    pub content_hash: String,
    pub size_bytes: i64,
    pub modified_at: i64,
    pub indexed_at: i64,
    pub is_deleted: bool,
    pub deleted_at: Option<i64>,
    pub is_noise: bool,
}

/// Detailed view of a single object including tags and project metadata.
#[derive(Debug, Clone, Serialize)]
pub struct ObjectDetails {
    pub object: ObjectRecord,
    pub project_name: Option<String>,
    pub tags: Vec<(String, String)>,
    pub chunk_count: usize,
}

/// Individual scoring contribution returned for `vos search --explain`.
#[derive(Debug, Clone, Serialize)]
pub struct SearchSignal {
    pub label: String,
    pub delta: f64,
}

/// Ranked full-text search hit across `chunks_fts` and `objects_fts`.
/// Detected query intent used to weight title, phrase, and architectural document boosts.
/// Controls default ranking visibility for search infrastructure/config artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SearchVisibility {
    Normal,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum QueryIntent {
    Code,
    Documentation,
    Concept,
}

impl QueryIntent {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::Documentation => "documentation",
            Self::Concept => "concept",
        }
    }
}

impl fmt::Display for QueryIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub object_id: String,
    pub project_name: Option<String>,
    pub title: String,
    pub path: String,
    pub kind: ObjectKind,
    pub is_noise: bool,
    pub snippet: String,
    pub score: f64,
    pub intent: QueryIntent,
    pub signals: Vec<SearchSignal>,
    /// Fraction of the query's content words (length >= 3, not stopwords)
    /// found in this hit's title, path, matched text, tags, or symbols.
    /// `1.0` when the hit was not lexically scored against a query.
    pub term_coverage: f64,
}

/// Timeline event entry for a project.
#[derive(Debug, Clone, Serialize)]
pub struct EventRecord {
    pub id: i64,
    pub project_id: Option<String>,
    pub object_id: Option<String>,
    pub event_type: EventType,
    pub path: String,
    pub detail: Option<String>,
    pub created_at: i64,
}

/// Snapshot returned by `vos context <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectContext {
    pub project: Project,
    pub active_objects: usize,
    pub deleted_objects: usize,
    pub noise_objects: usize,
    pub counts_by_kind: Vec<(String, usize)>,
    pub recent_objects: Vec<ObjectRecord>,
    pub noise_sample: Vec<ObjectRecord>,
    pub recent_events: Vec<EventRecord>,
}

/// Time-windowed project activity report for `vos activity <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectActivity {
    pub project: Project,
    pub days: u32,
    pub since_ts: i64,
    pub events: Vec<EventRecord>,
}

/// Aggregated subdirectory activity summary for `vos resume`.
#[derive(Debug, Clone, Serialize)]
pub struct ActiveArea {
    pub area: String,
    pub object_count: usize,
    pub latest_modified_at: i64,
}

/// Structured context-recovery briefing for `vos resume <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectResume {
    pub project: Project,
    pub last_activity_at: Option<i64>,
    pub active_objects: usize,
    pub recently_modified: Vec<ObjectRecord>,
    pub recent_additions: Vec<ObjectRecord>,
    pub most_active_areas: Vec<ActiveArea>,
    pub starting_points: Vec<ObjectRecord>,
}

/// Deterministic relatedness hit returned by `vos related`.
#[derive(Debug, Clone, Serialize)]
pub struct RelatedHit {
    pub object_id: String,
    pub project_name: Option<String>,
    pub title: String,
    pub path: String,
    pub kind: ObjectKind,
    pub score: i64,
    pub reasons: Vec<String>,
}

/// Deterministic local Git state captured when a project root resides in a Git repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GitContext {
    pub branch: String,
    pub is_dirty: bool,
    pub staged_count: usize,
    pub modified_count: usize,
    pub untracked_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
}

/// Single Git commit entry touching a target file (`vos archaeology`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitTouch {
    pub hash: String,
    pub timestamp: i64,
    pub author: String,
    pub subject: String,
}

/// Another active project file frequently committed alongside the target (`co_change`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CoChangePartner {
    pub path: String,
    pub kind: ObjectKind,
    pub co_commits: usize,
    pub target_commits: usize,
    pub coupling_ratio: f64,
    pub has_static_relation: bool,
}

/// Causal Git + doc + session archaeology report for a target object (`vos archaeology`).
#[derive(Debug, Clone, Serialize)]
pub struct ArchaeologyReport {
    pub path: String,
    pub title: String,
    pub project_name: Option<String>,
    pub total_commits_sampled: usize,
    pub commits: Vec<CommitTouch>,
    pub co_change_partners: Vec<CoChangePartner>,
    pub doc_references: Vec<String>,
    pub related_sessions: Vec<WorkSession>,
}

/// Explainable context report returned by `vos why <target>`.
#[derive(Debug, Clone, Serialize)]
pub struct ObjectWhy {
    pub object: ObjectRecord,
    pub project_name: Option<String>,
    pub project_root: Option<String>,
    pub area: String,
    pub is_active_area: bool,
    pub is_starting_point: bool,
    pub tags: Vec<(String, String)>,
    pub related: Vec<RelatedHit>,
    pub outgoing_relations: Vec<GraphEdge>,
    pub incoming_relations: Vec<GraphEdge>,
    pub recent_events: Vec<EventRecord>,
}

/// Actionable entry point with a short rationale for `vos continue`.
#[derive(Debug, Clone, Serialize)]
pub struct ContinueSuggestion {
    pub object: ObjectRecord,
    pub reason: String,
}

/// Combined resume + activity + explainable kickoff briefing for `vos continue <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectContinue {
    pub resume: ProjectResume,
    pub continue_from: Vec<ContinueSuggestion>,
    pub recent_events: Vec<EventRecord>,
    pub open_questions: Vec<String>,
    pub ownership_areas: Vec<AreaOwnership>,
    pub coverage_warnings: Vec<AreaCoverage>,
    pub dependency_hubs: Vec<GraphHub>,
    pub last_session: Option<WorkSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitContext>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stale_facts_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_leases: Vec<AreaLease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_handoff: Option<AgentHandoff>,
}
/// Combined daily-launch briefing returned by `vos start <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectStart {
    pub resume: ProjectResume,
    pub recent_events: Vec<EventRecord>,
    pub open_questions: Vec<String>,
}

/// Search benchmark suite loaded from YAML: an optional corpus scope plus cases.
///
/// When `projects` is non-empty, unscoped cases only rank hits from those projects, so
/// registering unrelated repositories in the live database cannot shift the metrics.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct SearchBenchmarkSuite {
    #[serde(default)]
    pub projects: Vec<String>,
    #[serde(default)]
    pub cases: Vec<SearchBenchmarkCase>,
}

/// Single search benchmark case loaded from YAML.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SearchBenchmarkCase {
    pub query: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub expected_top1: Vec<String>,
    #[serde(default)]
    pub expected_top3: Vec<String>,
    #[serde(default)]
    pub expected_top5: Vec<String>,
    #[serde(default)]
    pub expected_projects: Vec<String>,
}

/// Outcome of evaluating a single benchmark query.
#[derive(Debug, Clone, Serialize)]
pub struct SearchBenchmarkCaseResult {
    pub query: String,
    pub category: String,
    pub project: Option<String>,
    pub top1_hit: Option<bool>,
    pub top3_hit: Option<bool>,
    pub top5_hit: Option<bool>,
    pub reciprocal_rank: Option<f64>,
    pub noise_hits: usize,
    pub returned_hits: usize,
    pub cross_project_matched: usize,
    pub cross_project_total: usize,
    pub actual_top5: Vec<String>,
}

/// Per-category summary inside a benchmark report.
#[derive(Debug, Clone, Serialize)]
pub struct CategoryBenchmarkStats {
    pub category: String,
    pub cases: usize,
    pub top1_passed: usize,
    pub top1_total: usize,
    pub top3_passed: usize,
    pub top3_total: usize,
    pub top5_passed: usize,
    pub top5_total: usize,
}

/// Aggregate accuracy, MRR, noise rate, and cross-project recall for a search benchmark suite.
#[derive(Debug, Clone, Serialize)]
pub struct SearchBenchmarkReport {
    pub total_cases: usize,
    pub top1_passed: usize,
    pub top1_total: usize,
    pub top3_passed: usize,
    pub top3_total: usize,
    pub top5_passed: usize,
    pub top5_total: usize,
    pub mrr: f64,
    pub noise_hits: usize,
    pub total_returned_hits: usize,
    pub cross_project_matched: usize,
    pub cross_project_total: usize,
    pub categories: Vec<CategoryBenchmarkStats>,
    pub cases: Vec<SearchBenchmarkCaseResult>,
}

/// Persisted benchmark summary row stored in `benchmark_runs`.
#[derive(Debug, Clone, Serialize)]
pub struct BenchmarkRunRecord {
    pub id: i64,
    pub suite_name: String,
    pub total_cases: usize,
    pub top1_passed: usize,
    pub top1_total: usize,
    pub top3_passed: usize,
    pub top3_total: usize,
    pub top5_passed: usize,
    pub top5_total: usize,
    pub mrr: f64,
    pub noise_hits: usize,
    pub total_returned_hits: usize,
    pub cross_project_matched: usize,
    pub cross_project_total: usize,
    pub created_at: i64,
}

/// Deterministic project health classification for `vos status <project>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ProjectHealth {
    Active,
    Warm,
    Dormant,
    Empty,
}

impl ProjectHealth {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Warm => "Warm",
            Self::Dormant => "Dormant",
            Self::Empty => "Empty",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "Active" => Self::Active,
            "Warm" => Self::Warm,
            "Dormant" => Self::Dormant,
            _ => Self::Empty,
        }
    }
}

impl fmt::Display for ProjectHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Decision-support health and signal summary returned by `vos status <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectStatus {
    pub project: Project,
    pub health: ProjectHealth,
    pub last_change_at: Option<i64>,
    pub active_objects: usize,
    pub deleted_objects: usize,
    pub key_documents: Vec<ObjectRecord>,
    pub open_questions: Vec<String>,
    pub pending_work: Vec<String>,
    pub active_areas: Vec<ActiveArea>,
    pub coverage_ratio: f64,
    pub documentation_health: DocumentationHealth,
    pub critical_risk_count: usize,
    pub high_risk_count: usize,
    pub critical_areas: Vec<AreaRisk>,
    pub dependency_hubs: Vec<String>,
    pub risk_areas: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitContext>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stale_facts_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_leases: Vec<AreaLease>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_handoff: Option<AgentHandoff>,
}

/// Deterministic concept explanation assembled from project docs, code, and `config/concepts.yaml`.
#[derive(Debug, Clone, Serialize)]
pub struct ConceptExplanation {
    pub concept: String,
    pub files_contributing: Vec<SearchHit>,
    pub definition: Option<String>,
    pub related_concepts: Vec<String>,
    pub relevant_code: Vec<SearchHit>,
}

/// Project memory diff since a date returned by `vos changed-since`.
#[derive(Debug, Clone, Serialize)]
pub struct ChangedSinceReport {
    pub project_name: Option<String>,
    pub project_root: Option<String>,
    pub since_label: String,
    pub since_ts: i64,
    pub modified: Vec<ObjectRecord>,
    pub added: Vec<ObjectRecord>,
    pub deleted: Vec<ObjectRecord>,
}

/// Deterministic project evolution summary returned by `vos evolution <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectEvolution {
    pub project: Project,
    pub since_label: String,
    pub since_ts: i64,
    pub added_count: usize,
    pub modified_count: usize,
    pub deleted_count: usize,
    pub new_active_areas: Vec<String>,
    pub inactive_areas: Vec<String>,
    pub emerging_concepts: Vec<String>,
    pub documentation_coverage: String,
    pub open_questions_count: usize,
    pub pending_work_count: usize,
}

/// Single deterministic drift finding returned by `vos drift <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct DriftFinding {
    pub kind: String,
    pub summary: String,
    pub evidence: Vec<String>,
}

/// Project drift report comparing code activity, documentation freshness, and roadmap tasks.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectDrift {
    pub project: Project,
    pub findings: Vec<DriftFinding>,
}

/// Deterministic dependency edge type stored in `relations`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum RelationType {
    RustMod,
    RustUse,
    CodeImport,
    MdLink,
    PathRef,
}

impl RelationType {
    /// Returns the canonical lowercase string stored in SQLite.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RustMod => "rust_mod",
            Self::RustUse => "rust_use",
            Self::CodeImport => "code_import",
            Self::MdLink => "md_link",
            Self::PathRef => "path_ref",
        }
    }

    /// Parses a stored relation type string, falling back to `PathRef`.
    pub fn from_db(value: &str) -> Self {
        match value {
            "rust_mod" => Self::RustMod,
            "rust_use" => Self::RustUse,
            "code_import" => Self::CodeImport,
            "md_link" => Self::MdLink,
            _ => Self::PathRef,
        }
    }

    /// Default deterministic confidence associated with each edge source.
    pub fn default_confidence(&self) -> f64 {
        match self {
            Self::RustMod => 1.0,
            Self::MdLink => 0.95,
            Self::RustUse => 0.90,
            Self::CodeImport => 0.90,
            Self::PathRef => 0.75,
        }
    }
}

impl fmt::Display for RelationType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Traversal direction for `vos graph`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum GraphDirection {
    Outgoing,
    Incoming,
    Both,
}

impl GraphDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Outgoing => "outgoing",
            Self::Incoming => "incoming",
            Self::Both => "both",
        }
    }
}

impl fmt::Display for GraphDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Directed deterministic dependency edge between two indexed objects.
#[derive(Debug, Clone, Serialize)]
pub struct GraphEdge {
    pub from_object_id: String,
    pub to_object_id: String,
    pub from_path: String,
    pub to_path: String,
    pub from_title: String,
    pub to_title: String,
    pub relation_type: RelationType,
    pub confidence: f64,
    pub detail: Option<String>,
}

/// Recursive node in a dependency tree rendered by `vos graph`.
#[derive(Debug, Clone, Serialize)]
pub struct GraphTreeNode {
    pub object: ObjectRecord,
    pub relation_type: RelationType,
    pub confidence: f64,
    pub detail: Option<String>,
    pub direction: GraphDirection,
    pub children: Vec<GraphTreeNode>,
}

/// Root or hub entry inside a `ProjectGraph` report.
#[derive(Debug, Clone, Serialize)]
pub struct GraphHub {
    pub object: ObjectRecord,
    pub outgoing_count: usize,
    pub incoming_count: usize,
    pub outgoing: Vec<GraphTreeNode>,
    pub incoming: Vec<GraphTreeNode>,
}

/// Deterministic project dependency graph returned by `vos graph`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectGraph {
    pub project: Project,
    pub total_relations: usize,
    pub connected_objects: usize,
    pub target: Option<ObjectRecord>,
    pub direction: GraphDirection,
    pub depth: usize,
    pub hubs: Vec<GraphHub>,
}
/// Activity ownership metrics for a single project directory/area (`vos ownership`).
#[derive(Debug, Clone, Serialize)]
pub struct AreaOwnership {
    pub area: String,
    pub file_count: usize,
    pub event_count: usize,
    pub recent_modified_count: usize,
    pub activity_score: usize,
    pub latest_modified_at: i64,
}

/// Aggregated activity ownership summary returned by `vos ownership <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectOwnership {
    pub project: Project,
    pub days: u32,
    pub since_ts: i64,
    pub total_areas: usize,
    pub most_active_areas: Vec<AreaOwnership>,
    pub recently_active_areas: Vec<AreaOwnership>,
    pub most_stable_areas: Vec<AreaOwnership>,
}

/// Documentation coverage tier assigned to a project area (`vos coverage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CoverageTier {
    WellCovered,
    PartiallyCovered,
    Underdocumented,
}

impl CoverageTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::WellCovered => "well_covered",
            Self::PartiallyCovered => "partially_covered",
            Self::Underdocumented => "underdocumented",
        }
    }
}

impl fmt::Display for CoverageTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Documentation coverage metrics for a single project area (`vos coverage`).
#[derive(Debug, Clone, Serialize)]
pub struct AreaCoverage {
    pub area: String,
    pub code_files: usize,
    pub local_docs: usize,
    pub md_link_refs: usize,
    pub path_ref_refs: usize,
    pub weighted_score: f64,
    pub tier: CoverageTier,
}

/// Relation-aware documentation coverage summary returned by `vos coverage <project>`.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectCoverage {
    pub project: Project,
    pub code_files: usize,
    pub doc_files: usize,
    pub coverage_ratio: f64,
    pub well_covered: Vec<AreaCoverage>,
    pub partially_covered: Vec<AreaCoverage>,
    pub underdocumented: Vec<AreaCoverage>,
}
/// Overall documentation health tier reported by `vos status <project>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DocumentationHealth {
    Good,
    Partial,
    Low,
    Empty,
}

impl DocumentationHealth {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Good => "Good",
            Self::Partial => "Partial",
            Self::Low => "Low",
            Self::Empty => "Empty",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "Good" => Self::Good,
            "Partial" => Self::Partial,
            "Low" => Self::Low,
            _ => Self::Empty,
        }
    }
}

impl fmt::Display for DocumentationHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Risk tier for deterministic structural drift and status risk analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl RiskLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Critical => "Critical Risk",
            Self::High => "High Risk",
            Self::Medium => "Medium Risk",
            Self::Low => "Low Risk",
        }
    }
}

/// Combined Graph + Ownership + Coverage + TODO structural risk assessment for a project area.
#[derive(Debug, Clone, Serialize)]
pub struct AreaRisk {
    pub area: String,
    pub level: RiskLevel,
    pub risk_score: f64,
    pub relation_count: usize,
    pub recent_activity: usize,
    pub coverage_tier: CoverageTier,
    pub coverage_score: f64,
    pub code_files: usize,
    pub open_todos: usize,
    pub top_hub: Option<String>,
    pub reason: String,
}

impl fmt::Display for RiskLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
/// Experimental predicted effort required to resume work in a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum RecoveryDifficulty {
    Easy,
    Medium,
    Hard,
}

impl RecoveryDifficulty {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "Easy" => Self::Easy,
            "Hard" => Self::Hard,
            _ => Self::Medium,
        }
    }
}

impl fmt::Display for RecoveryDifficulty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Explainable deterministic prediction returned under `--experimental`.
#[derive(Debug, Clone, Serialize)]
pub struct RecoveryPrediction {
    pub difficulty: RecoveryDifficulty,
    pub score: usize,
    pub factors: Vec<String>,
}
/// Persisted point-in-time snapshot of project status and risks (`vos snapshot`).
#[derive(Debug, Clone, Serialize)]
pub struct ProjectSnapshot {
    pub id: i64,
    pub project_id: String,
    pub project_name: String,
    pub label: Option<String>,
    pub health: ProjectHealth,
    pub active_objects: usize,
    pub deleted_objects: usize,
    pub relations_count: usize,
    pub coverage_ratio: f64,
    pub documentation_health: DocumentationHealth,
    pub critical_risks: usize,
    pub high_risks: usize,
    pub open_questions: Vec<String>,
    pub pending_work: Vec<String>,
    pub active_areas: Vec<String>,
    pub risk_areas: Vec<String>,
    pub recent_changes: Vec<String>,
    pub created_at: i64,
}

/// Deterministic comparison between two saved snapshots (`vos compare-snapshot`).
#[derive(Debug, Clone, Serialize)]
pub struct SnapshotDiff {
    pub from: ProjectSnapshot,
    pub to: ProjectSnapshot,
    pub active_delta: isize,
    pub deleted_delta: isize,
    pub relations_delta: isize,
    pub coverage_delta: f64,
    pub critical_risks_delta: isize,
    pub high_risks_delta: isize,
    pub added_pending_work: Vec<String>,
    pub resolved_pending_work: Vec<String>,
    pub added_risks: Vec<String>,
    pub resolved_risks: Vec<String>,
    pub new_active_areas: Vec<String>,
}

/// Persisted developer work/recovery session (`vos session start|stop`).
#[derive(Debug, Clone, Serialize)]
pub struct WorkSession {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_secs: Option<i64>,
    pub predicted_difficulty: RecoveryDifficulty,
    pub predicted_score: usize,
    pub recovery_quality: Option<u8>,
    pub return_point: Option<String>,
    pub start_note: Option<String>,
    pub stop_note: Option<String>,
    pub files_changed_count: usize,
    pub productive_areas: Vec<String>,
}

/// Breakdown of recorded sessions by predicted difficulty tier.
#[derive(Debug, Clone, Serialize)]
pub struct DifficultyStats {
    pub difficulty: RecoveryDifficulty,
    pub sessions: usize,
    pub avg_duration_secs: Option<i64>,
    pub avg_quality: Option<f64>,
}

/// Aggregated recovery and productivity analytics (`vos session stats`).
#[derive(Debug, Clone, Serialize)]
pub struct SessionStats {
    pub project_name: Option<String>,
    pub total_sessions: usize,
    pub active_sessions: usize,
    pub completed_sessions: usize,
    pub median_duration_secs: Option<i64>,
    pub avg_duration_secs: Option<i64>,
    pub avg_quality: Option<f64>,
    pub frequent_return_points: Vec<(String, usize)>,
    pub most_productive_areas: Vec<(String, usize)>,
    pub by_predicted_difficulty: Vec<DifficultyStats>,
    /// Completed `Hard`-predicted sessions that recovered quickly with high quality.
    pub false_alarms: usize,
    /// Completed `Hard`-predicted sessions with a recorded duration and quality.
    pub hard_scored_sessions: usize,
    /// Completed `Easy`-predicted sessions that were slow or low quality.
    pub missed_difficulty: usize,
    /// Completed `Easy`-predicted sessions with a recorded duration or quality.
    pub easy_scored_sessions: usize,
    /// Completed sessions with both duration and recovery quality (benchmark-ready data points).
    pub scored_sessions: usize,
}

/// Experimental structural centrality metrics for a node in the dependency graph.
#[derive(Debug, Clone, Serialize)]
pub struct HubImportance {
    pub path: String,
    pub title: String,
    pub out_degree: usize,
    pub in_degree: usize,
    pub total_relations: usize,
    pub hub_score: f64,
    pub role: String,
}

/// Experimental documentation substance tier (`Rich`, `Solid`, `Stub`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DocQualityTier {
    Rich,
    Solid,
    Stub,
}

impl DocQualityTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rich => "Rich",
            Self::Solid => "Solid",
            Self::Stub => "Stub",
        }
    }
}

impl fmt::Display for DocQualityTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Experimental per-document deterministic quality score (`0..=100`).
#[derive(Debug, Clone, Serialize)]
pub struct DocQualityEntry {
    pub path: String,
    pub title: String,
    pub quality_score: usize,
    pub tier: DocQualityTier,
    pub md_links: usize,
    pub path_refs: usize,
    pub size_bytes: usize,
}

/// Experimental project documentation quality report (`vos coverage --experimental`).
#[derive(Debug, Clone, Serialize)]
pub struct DocQualityReport {
    pub project_name: String,
    pub total_docs: usize,
    pub mean_score: f64,
    pub rich_count: usize,
    pub solid_count: usize,
    pub stub_count: usize,
    pub docs: Vec<DocQualityEntry>,
}

/// Experimental blast-radius summary for a target object (os why --experimental).
#[derive(Debug, Clone, Serialize)]
pub struct ObjectImpact {
    pub path: String,
    pub hub_score: Option<f64>,
    pub role: Option<String>,
    pub direct_dependents: usize,
    pub transitive_dependents: usize,
    pub sample_dependents: Vec<String>,
}

/// Summary count of a tag attached across active objects.
#[derive(Debug, Clone, Serialize)]
pub struct TagSummary {
    pub tag: String,
    pub object_count: usize,
}

/// Database and index health summary returned by `vos doctor`.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorReport {
    pub sqlite_ok: bool,
    pub sqlite_detail: String,
    pub objects_count: usize,
    pub objects_fts_count: usize,
    pub chunks_count: usize,
    pub chunks_fts_count: usize,
    pub orphaned_objects: usize,
    pub stale_deleted_relations: usize,
    pub active_sessions: usize,
    pub missing_project_roots: Vec<String>,
    pub repaired: bool,
    pub healthy: bool,
}

/// Structural symbol category extracted without language daemons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum SymbolKind {
    Fn,
    Struct,
    Enum,
    Trait,
    Impl,
    Mod,
    Class,
    Type,
    Const,
    Heading,
}

impl SymbolKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fn => "fn",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Trait => "trait",
            Self::Impl => "impl",
            Self::Mod => "mod",
            Self::Class => "class",
            Self::Type => "type",
            Self::Const => "const",
            Self::Heading => "heading",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "fn" => Self::Fn,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "trait" => Self::Trait,
            "impl" => Self::Impl,
            "mod" => Self::Mod,
            "class" => Self::Class,
            "type" => Self::Type,
            "const" => Self::Const,
            _ => Self::Heading,
        }
    }
}

impl fmt::Display for SymbolKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Extracted symbol input passed from indexer to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolInput {
    pub name: String,
    pub kind: SymbolKind,
    pub signature: String,
    pub start_line: usize,
    pub end_line: usize,
}

/// Persisted symbol row returned by symbol search and slice queries.
#[derive(Debug, Clone, Serialize)]
pub struct SymbolRecord {
    pub id: String,
    pub object_id: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub name: String,
    pub kind: SymbolKind,
    pub signature: String,
    pub start_line: usize,
    pub end_line: usize,
}

/// Targeted line/symbol slice or outline returned by `vos slice`.
#[derive(Debug, Clone, Serialize)]
pub struct FileSlice {
    pub path: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub total_lines: usize,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_symbol: Option<String>,
    pub symbols: Vec<SymbolRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

/// Lifecycle status of a hash-anchored project fact (`vos fact`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
pub enum FactStatus {
    /// Verified: user-confirmed, test passed, or commit landed. Only these enter context packs.
    Active,
    /// Proposed by an agent and awaiting verification evidence.
    Proposed,
    /// Anchored content changed (or was deleted) since the fact was recorded.
    Stale,
    Archived,
}

impl FactStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Proposed => "proposed",
            Self::Stale => "stale",
            Self::Archived => "archived",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "proposed" => Self::Proposed,
            "stale" => Self::Stale,
            "archived" => Self::Archived,
            _ => Self::Active,
        }
    }
}

impl fmt::Display for FactStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a stored memory statement is: a description of the code, or an explicit rule for agents.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FactKind {
    /// Descriptive statement about the code. Imperative directives are rejected on write.
    #[default]
    Fact,
    /// Explicitly recorded directive ("never call unwrap in the store").
    Rule,
}

impl FactKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Rule => "rule",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "rule" => Self::Rule,
            _ => Self::Fact,
        }
    }
}

impl fmt::Display for FactKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How far a fact reaches, derived from its anchor. Narrow scopes keep agents from
/// overgeneralizing a statement that only holds for one symbol or file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FactScope {
    Symbol,
    File,
    Project,
    Global,
}

impl FactScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Symbol => "symbol",
            Self::File => "file",
            Self::Project => "project",
            Self::Global => "global",
        }
    }
}

impl fmt::Display for FactScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Hash-anchored verified project fact stored in SQLite (`facts`).
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct ProjectFact {
    pub id: String,
    /// `fact` (descriptive) or `rule` (explicit directive). Older exports default to `fact`.
    #[serde(default)]
    pub kind: FactKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub fact_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub status: FactStatus,
    pub created_at: i64,
    pub updated_at: i64,
    /// Unix time of the last verification (0 while the fact is still proposed).
    pub verified_at: i64,
    /// What verified the fact (e.g. `test:cargo test -p x`, `commit:abc123`, `user`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

impl ProjectFact {
    /// The narrowest anchor the fact carries: symbol, file, project, or nothing (global).
    pub fn scope(&self) -> FactScope {
        match (&self.path, &self.symbol, &self.project_name) {
            (Some(_), Some(_), _) => FactScope::Symbol,
            (Some(_), None, _) => FactScope::File,
            (None, _, Some(_)) => FactScope::Project,
            (None, _, None) => FactScope::Global,
        }
    }
}

/// Active multi-agent lease claiming work ownership on a project directory/area (`vos claim`).
#[derive(Debug, Clone, Serialize)]
pub struct AreaLease {
    pub id: String,
    pub project_name: String,
    pub area: String,
    pub agent_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub claimed_at: i64,
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// Structured multi-agent / session handoff record (`vos handoff`).
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct AgentHandoff {
    pub id: String,
    pub project_name: String,
    pub from_agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_agent: Option<String>,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    pub created_at: i64,
}

/// Cross-project solution recall match returned by `vos recall`.
#[derive(Debug, Clone, Serialize)]
pub struct RecallHit {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub ref_id: String,
    pub title: String,
    pub excerpt: String,
    pub timestamp: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_stale: Option<bool>,
}

/// Result of `vos recall`: relevant hits, or an explicit abstention.
#[derive(Debug, Clone, Serialize)]
pub struct RecallResult {
    pub query: String,
    /// `true` when no stored memory covers enough of the query's content
    /// words to be trusted; `hits` is then empty.
    pub no_relevant_memory: bool,
    /// Best query-term coverage seen across all candidate memories.
    pub best_term_coverage: f64,
    pub hits: Vec<RecallHit>,
}

/// Single architectural boundary violation detected by `vos guard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuardViolation {
    pub rule: String,
    pub from_path: String,
    pub kind: String,
    pub violation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Deterministic architectural boundary report returned by `vos guard`.
#[derive(Debug, Clone, Serialize)]
pub struct GuardReport {
    pub project_name: String,
    pub rules_path: String,
    pub rules_checked: usize,
    pub passed: bool,
    pub violations: Vec<GuardViolation>,
}

/// Single test target impacted by edits to one or more source files (`vos affected-tests`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AffectedTest {
    pub path: String,
    pub distance: usize,
    pub reason: String,
}

/// Test-to-code impact report returned by `vos affected-tests`.
#[derive(Debug, Clone, Serialize)]
pub struct AffectedTestsReport {
    pub project_name: String,
    pub targets: Vec<String>,
    pub affected_tests: Vec<AffectedTest>,
    pub suggested_commands: Vec<String>,
}

/// Pre-edit blast radius, temporal coupling, fact, lease, and test briefing (`vos preflight`).
#[derive(Debug, Clone, Serialize)]
pub struct PreflightReport {
    pub project_name: String,
    pub targets: Vec<String>,
    pub direct_dependents: Vec<String>,
    pub transitive_dependents: Vec<String>,
    pub co_change_partners: Vec<CoChangePartner>,
    pub anchored_facts: Vec<ProjectFact>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbol_callers: Vec<SymbolEdgeRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frictions: Vec<ProjectFriction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_leases: Vec<AreaLease>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_questions: Vec<String>,
    pub affected_tests: Vec<AffectedTest>,
    pub suggested_commands: Vec<String>,
}

/// Single packed context block selected by the deterministic token-budgeted Context Compiler (`vos pack`).
#[derive(Debug, Clone, Serialize)]
pub struct PackedItem {
    pub id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub title: String,
    pub content: String,
    pub tokens: usize,
    pub value: f64,
    pub efficiency: f64,
    /// Episodic, semantic or procedural memory; absent for workspace content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_class: Option<crate::MemoryClass>,
    /// Digest of kind, title and content: equal hashes mean identical bytes,
    /// so clients can reuse a cached copy of the item.
    pub content_hash: String,
    /// How long a client may cache this item (milliseconds); `0` for
    /// volatile items (leases, session state, handoffs) that change per call.
    pub ttl_ms: u64,
}

/// Token-budgeted compiled context package returned by `vos pack`.
#[derive(Debug, Clone, Serialize)]
pub struct ContextPack {
    pub project_name: String,
    pub goal: String,
    /// Deterministic goal classification that chose the retrieval route.
    pub task_type: crate::task_route::TaskType,
    pub token_budget: usize,
    pub used_tokens: usize,
    pub utilization_ratio: f64,
    pub prefix_stable: bool,
    pub cache_stable_tokens: usize,
    pub volatile_tokens: usize,
    pub items_considered: usize,
    pub items_selected: usize,
    pub omitted_count: usize,
    /// `true` when nothing indexed covers enough of the goal's content words;
    /// goal-ranked code and symbol items are then left out and the pack holds
    /// only general project context.
    pub no_relevant_memory: bool,
    /// Query-term coverage of the best goal search hit (`0.0` if none).
    pub goal_term_coverage: f64,
    /// Proposed or stale facts withheld from the pack until verified.
    pub unverified_facts: usize,
    /// Learned per-kind value multipliers applied before the knapsack
    /// (empty until enough packs have observed outcomes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub utility_factors: Vec<UtilityFactor>,
    /// Digest of the cache-stable prefix (item ids and content hashes in
    /// emitted order); absent when the pack has no stable prefix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_hash: Option<String>,
    /// How long the stable prefix may be cached (milliseconds); `0` when
    /// there is no stable prefix.
    pub prefix_ttl_ms: u64,
    pub items: Vec<PackedItem>,
    pub rendered_markdown: String,
}

/// Learned value multiplier for one pack item kind (`vos utility`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UtilityFactor {
    pub kind: String,
    pub factor: f64,
}

/// Credit statistics for one pack item kind across logged packs.
#[derive(Debug, Clone, Serialize)]
pub struct KindUtility {
    pub kind: String,
    /// Packed items of this kind in packs with an observed outcome.
    pub items: usize,
    /// Sum of exact Shapley credits (share of each pack's covered outcome).
    pub shapley_total: f64,
    /// Sum of leave-one-out credits (outcome lost if the item were dropped).
    pub loo_total: f64,
    pub mean_shapley: f64,
    /// Shrunk, clamped value multiplier; `1.0` for kinds that are not learned.
    pub factor: f64,
    /// `false` for guardrail and orientation kinds that are never reweighted.
    pub learnable: bool,
}

/// Credit statistics for one stable pack item id.
#[derive(Debug, Clone, Serialize)]
pub struct ItemUtility {
    pub item_id: String,
    pub kind: String,
    pub packs: usize,
    pub shapley_total: f64,
    pub loo_total: f64,
}

/// Learned pack utilities from per-item telemetry (`vos utility`, `vos_utility`).
#[derive(Debug, Clone, Serialize)]
pub struct PackUtilityReport {
    pub project_name: String,
    /// Packs considered (most recent first, capped).
    pub packs_logged: usize,
    /// Packs followed by at least one changed file within the outcome window.
    pub packs_with_outcome: usize,
    /// Packs with outcomes needed before factors are applied.
    pub min_packs: usize,
    /// Seconds after a pack during which changed files count as its outcome.
    pub outcome_window_secs: i64,
    /// `true` when the packer currently applies the learned factors.
    pub active: bool,
    pub kinds: Vec<KindUtility>,
    pub items: Vec<ItemUtility>,
}

/// Empirically calibrated multiplier weights for recovery difficulty prediction (`vos calibrate`).
#[derive(Debug, Clone, Serialize)]
pub struct CalibrationWeights {
    pub inactivity_multiplier: f64,
    pub coverage_multiplier: f64,
    pub risk_multiplier: f64,
    pub open_questions_multiplier: f64,
    pub size_multiplier: f64,
    pub dirty_git_bonus: usize,
}

/// Self-calibrating recovery telemetry report computed over completed `work_sessions`.
#[derive(Debug, Clone, Serialize)]
pub struct CalibrationReport {
    pub total_scored_sessions: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_filter: Option<String>,
    pub false_alarm_rate: f64,
    pub missed_difficulty_rate: f64,
    pub avg_duration_secs: f64,
    pub avg_quality: f64,
    pub weights: CalibrationWeights,
    pub notes: Vec<String>,
}

/// Single project node in the local Constellation HUD portfolio (`vos ui`).
#[derive(Debug, Clone, Serialize)]
pub struct ConstellationNode {
    pub project_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_path: Option<String>,
    pub health: ProjectHealth,
    pub active_objects: usize,
    pub dirty_files: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub predicted_difficulty: RecoveryDifficulty,
    pub risk_score: usize,
    pub critical_risk_count: usize,
    pub stale_facts_count: usize,
    pub active_leases_count: usize,
    pub open_questions_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<i64>,
    pub top_areas: Vec<String>,
}

/// Multi-project Constellation portfolio snapshot returned by `vos ui --once` and `vos_constellation`.
#[derive(Debug, Clone, Serialize)]
pub struct ConstellationPortfolio {
    pub generated_at: i64,
    pub total_objects: usize,
    pub total_dirty_files: usize,
    pub total_stale_facts: usize,
    pub projects: Vec<ConstellationNode>,
    pub calibration: CalibrationReport,
}

/// Per-command token savings and execution latency breakdown (`vos roi`).
#[derive(Debug, Clone, Serialize)]
pub struct RoiCommandStats {
    pub command: String,
    pub calls: usize,
    pub baseline_tokens: usize,
    pub emitted_tokens: usize,
    pub saved_tokens: usize,
    pub avg_latency_ms: f64,
}

/// Aggregated token-savings & latency ROI telemetry returned by `vos roi`.
#[derive(Debug, Clone, Serialize)]
pub struct RoiReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_filter: Option<String>,
    pub total_calls: usize,
    pub total_baseline_tokens: usize,
    pub total_emitted_tokens: usize,
    pub total_saved_tokens: usize,
    pub savings_ratio: f64,
    pub avg_latency_ms: f64,
    pub by_command: Vec<RoiCommandStats>,
}

/// Single ranked file entry in a Personalized PageRank RepoMap (`vos repomap`).
#[derive(Debug, Clone, Serialize)]
pub struct RepoMapEntry {
    pub path: String,
    pub rank_score: f64,
    pub in_degree: usize,
    pub out_degree: usize,
    pub is_dirty: bool,
    pub signatures: Vec<String>,
    pub tokens: usize,
}

/// Token-budgeted Personalized PageRank architectural RepoMap (`vos repomap`).
#[derive(Debug, Clone, Serialize)]
pub struct RepoMapReport {
    pub project_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    pub token_budget: usize,
    pub used_tokens: usize,
    pub total_nodes: usize,
    pub entries: Vec<RepoMapEntry>,
    pub rendered_markdown: String,
}

/// Hash-anchored negative/friction belief warning against recurring failures (`vos friction`).
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct ProjectFriction {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub symptom: String,
    pub avoid_pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_hash: Option<String>,
    pub confidence: f64,
    pub hits_count: usize,
    pub status: FactStatus,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Summary of Git-portable `.vos/memory.jsonl` export or import (`vos sync`).
#[derive(Debug, Clone, Serialize)]
pub struct SyncReport {
    pub project_name: String,
    pub sync_path: String,
    pub action: String,
    pub facts_count: usize,
    pub frictions_count: usize,
    pub handoffs_count: usize,
    pub imported_count: usize,
    pub skipped_count: usize,
    /// Records whose content changed: replaced in SQLite on import, rewritten in the file on export.
    pub updated_count: usize,
    /// Records that received a new SSH signature during export.
    pub signed_count: usize,
}

/// One record that failed `vos sync verify`.
#[derive(Debug, Clone, Serialize)]
pub struct SyncVerifyIssue {
    pub kind: String,
    pub id: String,
    pub problem: String,
}

/// Provenance check of every record in `.vos/memory.jsonl` (`vos sync verify`).
#[derive(Debug, Clone, Serialize)]
pub struct SyncVerifyReport {
    pub sync_path: String,
    pub allowed_signers: Option<String>,
    pub records: usize,
    /// Signed records whose signature verified against `allowed_signers`.
    pub verified: usize,
    /// Records without provenance or without a signature whose content hash still matches.
    pub unsigned: usize,
    /// Records whose content hash or signature does not check out.
    pub invalid: usize,
    pub issues: Vec<SyncVerifyIssue>,
}

/// Result of the CRDT merge driver run by Git on `.vos/memory.jsonl` (`vos sync merge-driver`).
#[derive(Debug, Clone, Serialize)]
pub struct SyncMergeReport {
    pub ours_records: usize,
    pub theirs_records: usize,
    pub merged_records: usize,
}

/// Git wiring written by `vos sync setup`.
#[derive(Debug, Clone, Serialize)]
pub struct SyncSetupReport {
    pub root: String,
    pub gitattributes_updated: bool,
    pub merge_driver: String,
    /// Set when `.vos/memory.jsonl` is ignored by Git and would never be shared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// AST or SCIP symbol-level call/implementation edge extracted by `vos-indexer` or `--scip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SymbolEdgeInput {
    pub from_symbol: String,
    pub to_symbol: String,
    pub edge_kind: String,
    pub line_no: usize,
}

/// Persisted symbol-level call/implementation edge returned by call-graph and preflight queries.
#[derive(Debug, Clone, Serialize)]
pub struct SymbolEdgeRecord {
    pub from_path: String,
    pub from_symbol: String,
    pub to_symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_path: Option<String>,
    pub edge_kind: String,
    pub source: String,
    pub line_no: usize,
}

/// A file in the ripple edit set, ranked by how strongly the edit reaches it.
#[derive(Debug, Clone, Serialize)]
pub struct RippleFile {
    pub path: String,
    /// Sum of per-reason weights: defines 4, calls 3, co-change 2 x ratio,
    /// test 1, callee 1 (rounded to two decimals).
    pub score: f64,
    pub reasons: Vec<String>,
}

/// Everything an edit to one symbol is likely to touch (`vos ripple`): its
/// definitions, callers, callees, tests and Git co-change partners, merged
/// into a ranked multi-file edit set.
#[derive(Debug, Clone, Serialize)]
pub struct RippleReport {
    pub project_name: String,
    pub symbol: String,
    pub definitions: Vec<SymbolRecord>,
    pub callers: Vec<SymbolEdgeRecord>,
    pub callees: Vec<SymbolEdgeRecord>,
    pub tests: Vec<AffectedTest>,
    pub co_change: Vec<CoChangePartner>,
    pub edit_set: Vec<RippleFile>,
    pub suggested_commands: Vec<String>,
}

/// Summary of importing compiler-accurate SCIP JSON definitions and references (`vos index --scip`).
#[derive(Debug, Clone, Serialize)]
pub struct ScipImportReport {
    pub project_name: String,
    pub scip_path: String,
    pub documents_scanned: usize,
    pub symbols_upserted: usize,
    pub edges_upserted: usize,
}

/// Summary of indexing semantic chunk vectors into SQLite `vec0` (`vos index --semantic`).
#[derive(Debug, Clone, Serialize)]
pub struct SemanticIndexReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_filter: Option<String>,
    pub chunks_embedded: usize,
    pub backend: String,
    pub dims: usize,
}
