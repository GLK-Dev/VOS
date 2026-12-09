//! Core domain models, errors, and deterministic path/hash utilities for VOS.

pub mod compact;
pub mod error;
pub mod memory_class;
pub mod memory_lint;
pub mod models;
pub mod task_route;
pub mod util;

pub use error::VosError;
pub use memory_class::{MemoryClass, Playbook, PlaybookPitfall, render_skill_md, skill_name};
pub use task_route::{TaskType, TraceAnchors, classify_task, extract_trace_anchors};
pub use models::{
    ActiveArea, AffectedTest, AffectedTestsReport, AgentHandoff, ArchaeologyReport, AreaCoverage,
    AreaLease, AreaOwnership, AreaRisk, BenchmarkRunRecord, CalibrationReport, CalibrationWeights,
    CategoryBenchmarkStats, ChangedSinceReport, CoChangePartner, CommitTouch, ConceptExplanation,
    ConstellationNode, ConstellationPortfolio, ContextPack, ContinueSuggestion, CoverageTier,
    DifficultyStats, DocQualityEntry, DocQualityReport, DocQualityTier, DoctorReport,
    DocumentationHealth, DriftFinding, EventRecord, EventType, FactKind, FactScope, FactStatus, FileSlice, GitContext,
    GraphDirection, GraphEdge, GraphHub, GraphTreeNode, GuardReport, GuardViolation, HubImportance,
    ItemUtility, KindUtility, ObjectDetails, ObjectImpact, ObjectKind, ObjectRecord, ObjectWhy, PackUtilityReport,
    PackedItem, PreflightReport,
    Project, ProjectActivity, ProjectContext, ProjectContinue, ProjectCoverage, ProjectDrift,
    ProjectEvolution, ProjectFact, ProjectFriction, ProjectGraph, ProjectHealth, ProjectOwnership,
    ProjectResume, ProjectSnapshot, ProjectStart, ProjectStatus, ProjectSummary, QueryIntent,
    RecallHit, RecallResult, RecoveryDifficulty, RecoveryPrediction, RelatedHit, RelationType,
    RepoMapEntry, RepoMapReport, RippleFile, RippleReport, RiskLevel, RoiCommandStats, RoiReport, ScipImportReport,
    SearchBenchmarkCase, SearchBenchmarkCaseResult, SearchBenchmarkReport, SearchBenchmarkSuite,
    SearchHit, SearchSignal, SearchVisibility, SemanticIndexReport, SessionStats, SnapshotDiff,
    SymbolEdgeInput, SymbolEdgeRecord, SymbolInput, SymbolKind, SymbolRecord, SyncMergeReport, SyncReport, SyncSetupReport, SyncVerifyIssue, SyncVerifyReport,
    TagSummary, UtilityFactor, WorkSession,
};
