//! Benchmark harness for VOS.
//!
//! This crate sits outside the core (`vos-core`, `vos-store`, `vos-indexer`,
//! `vos-mcp`) and never calls an LLM. It provides:
//!
//! - [`metrics`]: retrieval metrics (file precision/recall/F1, reciprocal rank,
//!   budgeted yield).
//! - [`stats`]: a seeded, deterministic bootstrap for confidence intervals.
//! - [`paired`]: paired ON/OFF comparison of per-task outcomes.
//! - [`dataset`]: adapters that normalize external benchmark files
//!   (ContextBench, Agent Retrieval Bench, VibeMemBench) into common task types.
//! - [`runner`]: an external agent command runner (for example a headless
//!   coding agent) invoked once with memory ON and once with memory OFF.
//! - [`retrieval`]: evaluation of VOS search against gold files, plus a naive
//!   lexical baseline for paired retrieval comparisons.
//! - [`gold`]: the frozen gold-context suite that runs in CI.
//! - [`driver`]: end-to-end drivers behind the `vos benchmark` subcommands.

pub mod dataset;
pub mod driver;
pub mod error;
pub mod gold;
pub mod metrics;
pub mod paired;
pub mod retrieval;
pub mod runner;
pub mod stats;

pub use error::BenchError;

/// Convenience result alias for this crate.
pub type Result<T> = std::result::Result<T, BenchError>;
