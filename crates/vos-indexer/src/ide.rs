//! Editor integration summary (`vos ide status`).
//!
//! The thin VS Code extension polls this once per refresh to render its status bar: the
//! registered project that contains the workspace folder, the open work session and the
//! observed token ROI. Everything is resolved in one call so the editor spawns one process.

use std::path::Path;

use serde::Serialize;
use vos_core::RecoveryDifficulty;
use vos_core::util::canonicalize_path;
use vos_store::Store;

use crate::IndexerError;

/// Open work session shown in the editor status bar.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct IdeSession {
    pub id: String,
    pub started_at: i64,
    pub predicted_difficulty: RecoveryDifficulty,
    pub predicted_score: usize,
    pub return_point: Option<String>,
    pub start_note: Option<String>,
}

/// Token ROI totals for the project.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct IdeRoi {
    pub calls: usize,
    pub saved_tokens: usize,
    pub savings_ratio: f64,
}

/// Result of [`ide_status`].
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct IdeStatus {
    /// Registered project containing the path, or `None` when the path is not registered.
    pub project: Option<String>,
    /// Root path of the project.
    pub root: Option<String>,
    /// Currently open work session of the project, if any.
    pub session: Option<IdeSession>,
    /// Token ROI of the project (zeros when no telemetry exists).
    pub roi: Option<IdeRoi>,
    /// Number of active friction warnings in the project.
    pub frictions: usize,
}

impl IdeStatus {
    fn unregistered() -> Self {
        Self {
            project: None,
            root: None,
            session: None,
            roi: None,
            frictions: 0,
        }
    }
}

/// Upper bound on friction warnings counted for the status bar.
const FRICTION_COUNT_CAP: usize = 200;

/// Summarizes the registered project that contains `path` for an editor status bar.
/// An unknown or unregistered path yields an [`IdeStatus`] with `project: None`.
pub fn ide_status(store: &Store, path: &Path) -> Result<IdeStatus, IndexerError> {
    let Ok(canonical) = canonicalize_path(path) else {
        return Ok(IdeStatus::unregistered());
    };
    let Some(project) = store.find_project_for_path(&canonical)? else {
        return Ok(IdeStatus::unregistered());
    };
    let session = store
        .list_sessions(Some(&project.name), 100)?
        .into_iter()
        .find(|s| s.ended_at.is_none())
        .map(|s| IdeSession {
            id: s.id,
            started_at: s.started_at,
            predicted_difficulty: s.predicted_difficulty,
            predicted_score: s.predicted_score,
            return_point: s.return_point,
            start_note: s.start_note,
        });
    let roi = store.roi_report(Some(&project.name))?;
    let frictions = store
        .list_frictions(Some(&project.name), false, FRICTION_COUNT_CAP)?
        .len();
    Ok(IdeStatus {
        project: Some(project.name),
        root: project.root_path,
        session,
        roi: Some(IdeRoi {
            calls: roi.total_calls,
            saved_tokens: roi.total_saved_tokens,
            savings_ratio: roi.savings_ratio,
        }),
        frictions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn unregistered_path_has_no_project() {
        let tmp = TempDir::new().unwrap();
        let store = Store::open_in_memory().unwrap();
        let status = ide_status(&store, tmp.path()).unwrap();
        assert_eq!(status, IdeStatus::unregistered());
        let missing = ide_status(&store, &tmp.path().join("does-not-exist")).unwrap();
        assert_eq!(missing.project, None);
    }

    #[test]
    fn nested_path_resolves_project_and_open_session() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("demo");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        let store = Store::open_in_memory().unwrap();
        store.create_project("demo", Some(&root), None).unwrap();

        let idle = ide_status(&store, &root.join("src")).unwrap();
        assert_eq!(idle.project.as_deref(), Some("demo"));
        assert!(idle.root.is_some());
        assert!(idle.session.is_none());
        let roi = idle.roi.unwrap();
        assert_eq!((roi.calls, roi.saved_tokens), (0, 0));
        assert_eq!(idle.frictions, 0);

        let started = store.start_session("demo", Some("ship E.3")).unwrap();
        let active = ide_status(&store, &root.join("src/main.rs")).unwrap();
        let session = active.session.unwrap();
        assert_eq!(session.id, started.id);
        assert_eq!(session.start_note.as_deref(), Some("ship E.3"));
    }
}
