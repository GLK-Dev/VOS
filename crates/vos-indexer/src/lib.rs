//! Deterministic directory walker, text extractor, and single-transaction batch indexer for VOS.

mod agents;
mod ast;
mod hooks;
mod ide;
mod lang_refs;
mod plugin;
mod relations;
mod setup;
mod symbols;
mod watch;

pub use agents::{AgentTarget, GENERATED_MARKER, agent_instructions};
pub use ide::{IdeRoi, IdeSession, IdeStatus, ide_status};
pub use hooks::{HookEvent, HookOutcome, SESSION_CONTEXT_BUDGET, run_claude_hook};
pub use plugin::{PLUGIN_NAME, PluginExportOptions, PluginExportReport, export_claude_plugin};
pub use setup::{InitOptions, InitReport, McpConfigStatus, init_project};
pub use watch::{WatchEvent, WatchOptions, compute_tree_signature, watch_path_with_options};

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ignore::WalkBuilder;
use thiserror::Error;
use tracing::{info, warn};
use vos_core::VosError;
use sha2::{Digest, Sha256};
use vos_core::util::{
    canonicalize_path, classify_path, fingerprint_file, is_noise_path, is_path_within,
    normalize_display_path,
};
use vos_store::{
    ActiveObjectRef, IndexTreeNode, IndexedObjectState, Store, StoreError, UpsertObjectInput,
    UpsertOutcome,
};

use relations::{RawRef, ScannedObjectRefs, extract_refs, resolve_relations};
use symbols::extract_symbols;
use vos_core::{SymbolEdgeInput, SymbolInput};

const MAX_TEXT_BYTES: u64 = 2 * 1024 * 1024;
const CHUNK_CHAR_LIMIT: usize = 1000;
/// Bumped whenever extraction output changes, so stored stat signatures no
/// longer match and every file is re-read once.
pub const INDEX_FORMAT_VERSION: u32 = 1;
/// Files modified this close to the run start are not trusted by stat alone.
const RACY_MTIME_WINDOW: Duration = Duration::from_secs(2);
const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".cargo",
    "target",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    "dist",
    ".vos",
    ".idea",
    ".vscode",
];

/// Errors returned by the indexing pipeline.
#[derive(Debug, Error)]
pub enum IndexerError {
    #[error("domain error: {0}")]
    Core(#[from] VosError),

    #[error("store error: {0}")]
    Store(#[from] StoreError),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Options controlling directory traversal during `index_path`.
#[derive(Debug, Default, Clone, Copy)]
pub struct IndexOptions {
    /// When true, ignores `.gitignore` / `.vosignore` rules (hard-ignored dirs still apply).
    pub no_ignore: bool,
    /// When true, re-reads every file instead of reusing unchanged tree leaves.
    pub full: bool,
}

/// Summary counters and timing produced by `index_path`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct IndexReport {
    pub scanned: usize,
    pub added: usize,
    pub modified: usize,
    pub restored: usize,
    pub unchanged: usize,
    pub deleted: usize,
    pub skipped: usize,
    pub relations: usize,
    /// Files reused from the index tree without being read (counted in `unchanged`).
    pub reused: usize,
    /// Directory nodes added, rehashed or removed in the index tree.
    pub changed_dirs: usize,
    /// Merkle hash of the indexed root after this run.
    pub root_hash: String,
    pub elapsed: Duration,
}

pub(crate) fn walk_project_files(canonical_root: &str, no_ignore: bool) -> ignore::Walk {
    let mut builder = WalkBuilder::new(canonical_root);
    builder
        .hidden(false)
        .follow_links(false)
        .parents(!no_ignore)
        .ignore(!no_ignore)
        .git_ignore(!no_ignore)
        .git_global(!no_ignore)
        .git_exclude(!no_ignore)
        .require_git(false);

    if !no_ignore {
        builder.add_custom_ignore_filename(".vosignore");
    }

    builder.filter_entry(|entry| {
        let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());
        if !is_dir {
            return true;
        }
        entry
            .file_name()
            .to_str()
            .is_none_or(|name| !IGNORED_DIRS.contains(&name))
    });

    builder.build()
}

/// Scans `root` with default options and idempotently synchronizes into `store`.
pub fn index_path(
    store: &mut Store,
    root: &Path,
    project_name: Option<&str>,
) -> Result<IndexReport, IndexerError> {
    index_path_with_options(store, root, project_name, IndexOptions::default())
}

/// One regular file found by the walk, with the metadata needed to decide
/// whether it must be re-read.
struct StatEntry {
    path: PathBuf,
    canonical: String,
    size_bytes: u64,
    modified_at: i64,
    stat_sig: Option<String>,
}

/// A file whose stat signature and live object match the stored tree leaf.
struct CleanFile {
    path: PathBuf,
    canonical: String,
    size_bytes: u64,
    object: IndexedObjectState,
}

/// Stat signature of a leaf: the extractor format version, size and mtime in
/// nanoseconds. `None` when the mtime is too close to the run start to trust
/// (a write within the same timestamp granule would go unnoticed), so the
/// next run fingerprints the file again.
fn stat_signature(size_bytes: u64, modified: Option<SystemTime>, run_started: SystemTime) -> Option<String> {
    let modified = modified?;
    let mtime_nanos = modified.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    let racy_after = run_started.checked_sub(RACY_MTIME_WINDOW).unwrap_or(UNIX_EPOCH);
    if modified >= racy_after {
        return None;
    }
    Some(format!("v{INDEX_FORMAT_VERSION}:{size_bytes}:{mtime_nanos}"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Builds directory nodes bottom-up: each directory hash covers its sorted
/// children (`kind \0 name \0 hash`). Directories outside `root` are not
/// emitted, so the root directory node carries the Merkle root.
fn build_tree_nodes(root: &str, leaves: Vec<IndexTreeNode>) -> (Vec<IndexTreeNode>, String) {
    let mut children: HashMap<String, Vec<(String, bool, String)>> = HashMap::new();
    let mut dirs: HashSet<String> = HashSet::new();
    let mut parent_of: HashMap<String, Option<String>> = HashMap::new();

    let root_is_dir = Path::new(root).is_dir();
    if root_is_dir {
        dirs.insert(root.to_string());
    }

    let parent_within = |path: &str| -> Option<String> {
        let parent = Path::new(path).parent()?;
        let parent = normalize_display_path(parent);
        is_path_within(&parent, root).then_some(parent)
    };

    let mut nodes = Vec::with_capacity(leaves.len());
    for mut leaf in leaves {
        leaf.parent = parent_within(&leaf.path);
        let mut child = leaf.path.clone();
        let mut parent = leaf.parent.clone();
        while let Some(dir) = parent {
            let next = parent_within(&dir);
            let first_visit = dirs.insert(dir.clone());
            if first_visit {
                parent_of.insert(dir.clone(), next.clone());
            }
            children.entry(dir.clone()).or_default().push((child, false, String::new()));
            if !first_visit {
                break;
            }
            child = dir;
            parent = next;
        }
        nodes.push(leaf);
    }

    let mut hashes: HashMap<String, String> =
        nodes.iter().map(|n| (n.path.clone(), n.hash.clone())).collect();
    let mut ordered: Vec<String> = dirs.into_iter().collect();
    ordered.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));

    for dir in ordered {
        let mut lines: Vec<(String, bool, String)> = children
            .remove(&dir)
            .unwrap_or_default()
            .into_iter()
            .map(|(child, _, _)| {
                let is_dir = parent_of.contains_key(&child) || child == root;
                let hash = hashes.get(&child).cloned().unwrap_or_default();
                let name = Path::new(&child)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| child.clone());
                (name, is_dir, hash)
            })
            .collect();
        lines.sort();
        lines.dedup();
        let mut buf = String::new();
        for (name, is_dir, hash) in &lines {
            buf.push(if *is_dir { 'd' } else { 'f' });
            buf.push('\0');
            buf.push_str(name);
            buf.push('\0');
            buf.push_str(hash);
            buf.push('\n');
        }
        let hash = sha256_hex(buf.as_bytes());
        hashes.insert(dir.clone(), hash.clone());
        nodes.push(IndexTreeNode {
            parent: parent_of.get(&dir).cloned().flatten(),
            path: dir,
            is_dir: true,
            stat_sig: None,
            hash,
        });
    }

    let root_hash = hashes.get(root).cloned().unwrap_or_default();
    (nodes, root_hash)
}

/// Scans `root` and idempotently synchronizes objects, chunks, and deletions in one transaction.
///
/// Files whose stat signature matches the stored Merkle tree leaf (and whose
/// live object still carries the leaf hash) are reused without being read.
/// When the set of files changed, reused files are re-read for references only
/// so relations to added or restored files resolve. `options.full` disables
/// reuse.
pub fn index_path_with_options(
    store: &mut Store,
    root: &Path,
    project_name: Option<&str>,
    options: IndexOptions,
) -> Result<IndexReport, IndexerError> {
    let started = Instant::now();
    let run_started = SystemTime::now();
    let canonical_root = canonicalize_path(root)?;
    let explicit_project_id = match project_name {
        Some(name) => {
            let project = store
                .get_project_by_name(name)?
                .ok_or_else(|| StoreError::NotFound("project", name.to_string()))?;
            Some(project.id)
        }
        None => None,
    };

    info!(root = %canonical_root, project = ?project_name, no_ignore = options.no_ignore, full = options.full, "starting indexing run");

    let mut report = IndexReport::default();

    // Pass 1: walk and stat.
    let mut stats = Vec::new();
    for entry_result in walk_project_files(&canonical_root, options.no_ignore) {
        let entry = match entry_result {
            Ok(e) => e,
            Err(err) => {
                warn!(error = %err, "skipping unreadable directory entry");
                report.skipped += 1;
                continue;
            }
        };

        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }

        report.scanned += 1;
        let path = entry.path();

        let canonical_file = match canonicalize_path(path) {
            Ok(p) => p,
            Err(err) => {
                warn!(path = %path.display(), error = %err, "failed to canonicalize path");
                report.skipped += 1;
                continue;
            }
        };

        let metadata = match entry.metadata() {
            Ok(m) => m,
            Err(err) => {
                warn!(path = %canonical_file, error = %err, "failed to read metadata");
                report.skipped += 1;
                continue;
            }
        };

        let size_bytes = metadata.len();
        let modified = metadata.modified().ok();
        let modified_at = modified
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        stats.push(StatEntry {
            path: path.to_path_buf(),
            canonical: canonical_file,
            size_bytes,
            modified_at,
            stat_sig: stat_signature(size_bytes, modified, run_started),
        });
    }

    let stored_tree = store.load_index_tree(&canonical_root)?;

    // Pass 2: reuse clean files, read and parse the rest.
    let mut seen_paths = HashSet::new();
    let mut leaves: Vec<IndexTreeNode> = Vec::with_capacity(stats.len());
    let mut clean_files: Vec<CleanFile> = Vec::new();
    let mut inputs = Vec::new();
    let mut raw_refs_by_path: Vec<(String, Vec<RawRef>)> = Vec::new();
    let mut symbols_by_path: HashMap<String, Vec<SymbolInput>> = HashMap::new();
    let mut symbol_edges_by_path: HashMap<String, Vec<SymbolEdgeInput>> = HashMap::new();

    for stat in stats {
        let StatEntry {
            path,
            canonical: canonical_file,
            size_bytes,
            modified_at,
            stat_sig,
        } = stat;
        let path = path.as_path();

        let project_id = match explicit_project_id {
            Some(ref pid) => Some(pid.clone()),
            None => store.find_project_for_path(&canonical_file)?.map(|p| p.id),
        };

        if !options.full
            && let Some(sig) = stat_sig.as_deref()
            && let Some(leaf) = stored_tree.get(&canonical_file)
            && !leaf.is_dir
            && leaf.stat_sig.as_deref() == Some(sig)
            && let Some(object) = leaf.object.as_ref()
            && object.content_hash == leaf.hash
            && object.project_id == project_id
        {
            seen_paths.insert(canonical_file.clone());
            leaves.push(IndexTreeNode {
                path: canonical_file.clone(),
                parent: None,
                is_dir: false,
                stat_sig: stat_sig.clone(),
                hash: leaf.hash.clone(),
            });
            clean_files.push(CleanFile {
                path: path.to_path_buf(),
                canonical: canonical_file,
                size_bytes,
                object: object.clone(),
            });
            continue;
        }

        let content_hash = match fingerprint_file(path, size_bytes) {
            Ok(h) => h,
            Err(err) => {
                warn!(path = %canonical_file, error = %err, "failed to fingerprint file");
                report.skipped += 1;
                continue;
            }
        };

        seen_paths.insert(canonical_file.clone());
        leaves.push(IndexTreeNode {
            path: canonical_file.clone(),
            parent: None,
            is_dir: false,
            stat_sig,
            hash: content_hash.clone(),
        });

        let kind = classify_path(path);
        let is_noise = is_noise_path(path);
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| canonical_file.clone());

        let (summary, chunks, extracted_refs, extracted_syms, extracted_edges) =
            if !is_noise && kind.is_text_indexable() && size_bytes <= MAX_TEXT_BYTES {
                match read_utf8_text(path) {
                    Some(text) => {
                        let sum = extract_summary(&text);
                        let refs = extract_refs(path, kind, &text);
                        if let Some(parsed) = ast::extract_ast(path, &text, CHUNK_CHAR_LIMIT) {
                            let syms = if parsed.symbols.is_empty() {
                                extract_symbols(path, kind, &text)
                            } else {
                                parsed.symbols
                            };
                            (sum, parsed.chunks, refs, syms, parsed.edges)
                        } else {
                            let ch = chunk_text(&text, CHUNK_CHAR_LIMIT);
                            let syms = extract_symbols(path, kind, &text);
                            (sum, ch, refs, syms, Vec::new())
                        }
                    }
                    None => (None, Vec::new(), Vec::new(), Vec::new(), Vec::new()),
                }
            } else {
                (None, Vec::new(), Vec::new(), Vec::new(), Vec::new())
            };
        raw_refs_by_path.push((canonical_file.clone(), extracted_refs));
        symbols_by_path.insert(canonical_file.clone(), extracted_syms);
        symbol_edges_by_path.insert(canonical_file.clone(), extracted_edges);

        inputs.push(UpsertObjectInput {
            project_id,
            path: canonical_file,
            kind,
            title,
            summary,
            content_hash,
            size_bytes: size_bytes as i64,
            modified_at,
            is_noise,
            chunks,
        });
    }

    let stored_leaf_count = stored_tree.values().filter(|n| !n.is_dir).count();
    let leaf_set_changed = stored_leaf_count != leaves.len()
        || leaves.iter().any(|leaf| {
            stored_tree
                .get(&leaf.path)
                .is_none_or(|stored| stored.is_dir)
        });

    let project_roots: HashMap<String, String> = store
        .list_projects()?
        .into_iter()
        .filter_map(|summary| {
            summary
                .project
                .root_path
                .map(|root| (summary.project.id, root))
        })
        .collect();

    let mut active_lookup_map: HashMap<String, ActiveObjectRef> = store
        .list_active_object_paths(explicit_project_id.as_deref())?
        .into_iter()
        .filter(|entry| {
            !is_path_within(&entry.path, &canonical_root) || seen_paths.contains(&entry.path)
        })
        .map(|entry| (entry.path.clone(), entry))
        .collect();

    let mut refs_lookup: HashMap<String, Vec<RawRef>> = raw_refs_by_path.into_iter().collect();

    let mut batch = store.begin_index_batch()?;
    let mut scanned_refs = Vec::with_capacity(inputs.len());
    let mut scanned_ids = Vec::with_capacity(inputs.len());

    for input in inputs {
        let path = input.path.clone();
        let project_id = input.project_id.clone();
        let kind = input.kind;
        let title = input.title.clone();
        let is_noise = input.is_noise;

        let outcome = batch.upsert_object(input)?;
        let object_id = outcome.object_id().to_string();
        let force_sym = !matches!(outcome, UpsertOutcome::Unchanged(_));
        if let Some(syms) = symbols_by_path.get(&path) {
            batch.sync_symbols(&object_id, syms, force_sym)?;
        }
        if let Some(edges) = symbol_edges_by_path.get(&path) {
            batch.sync_symbol_edges(project_id.as_deref(), &object_id, "ast", edges, force_sym)?;
        }
        match outcome {
            UpsertOutcome::Added(_) => report.added += 1,
            UpsertOutcome::Modified(_) => report.modified += 1,
            UpsertOutcome::Restored(_) => report.restored += 1,
            UpsertOutcome::Unchanged(_) => report.unchanged += 1,
        }

        if !is_noise {
            active_lookup_map.insert(
                path.clone(),
                ActiveObjectRef {
                    id: object_id.clone(),
                    path: path.clone(),
                    kind,
                    title,
                    project_id: project_id.clone(),
                },
            );
            let raw_refs = refs_lookup.remove(&path).unwrap_or_default();
            scanned_ids.push(object_id.clone());
            scanned_refs.push(ScannedObjectRefs {
                object_id,
                project_id,
                path,
                raw_refs,
            });
        }
    }

    report.reused = clean_files.len();
    report.unchanged += clean_files.len();

    // Reused files keep their relations unless the file set changed, in which
    // case their references may now resolve to added or restored files.
    let structural = leaf_set_changed || report.added > 0 || report.restored > 0;
    if structural {
        for clean in &clean_files {
            if clean.object.is_noise {
                continue;
            }
            let kind = classify_path(&clean.path);
            let raw_refs = if kind.is_text_indexable() && clean.size_bytes <= MAX_TEXT_BYTES {
                read_utf8_text(&clean.path)
                    .map(|text| extract_refs(&clean.path, kind, &text))
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            scanned_ids.push(clean.object.id.clone());
            scanned_refs.push(ScannedObjectRefs {
                object_id: clean.object.id.clone(),
                project_id: clean.object.project_id.clone(),
                path: clean.canonical.clone(),
                raw_refs,
            });
        }
    }

    report.deleted =
        batch.mark_missing_deleted(&canonical_root, explicit_project_id.as_deref(), &seen_paths)?;

    let active_objects: Vec<_> = active_lookup_map.into_values().collect();
    let relations = resolve_relations(&scanned_refs, &active_objects, &project_roots);
    report.relations = batch.sync_relations(&scanned_ids, &relations)?;
    if !structural {
        let kept: Vec<String> = clean_files
            .iter()
            .filter(|clean| !clean.object.is_noise)
            .map(|clean| clean.object.id.clone())
            .collect();
        report.relations += batch.count_outgoing_relations(&kept)?;
    }

    let (tree_nodes, root_hash) = build_tree_nodes(&canonical_root, leaves);
    let tree_sync = batch.sync_index_tree(&canonical_root, &tree_nodes)?;
    report.changed_dirs = tree_sync.changed_dirs;
    report.root_hash = root_hash;

    batch.commit()?;
    report.elapsed = started.elapsed();

    info!(
        scanned = report.scanned,
        added = report.added,
        modified = report.modified,
        restored = report.restored,
        unchanged = report.unchanged,
        reused = report.reused,
        deleted = report.deleted,
        skipped = report.skipped,
        changed_dirs = report.changed_dirs,
        elapsed_ms = report.elapsed.as_millis(),
        "completed indexing run"
    );

    Ok(report)
}

fn read_utf8_text(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn extract_summary(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut lines_taken = 0;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(trimmed);
        lines_taken += 1;

        if lines_taken >= 8 || out.chars().count() >= 400 {
            break;
        }
    }

    if out.is_empty() {
        None
    } else if out.chars().count() > 400 {
        let truncated: String = out.chars().take(400).collect();
        Some(format!("{truncated}..."))
    } else {
        Some(out)
    }
}

/// Splits text into UTF-8-safe chunks, preferring line boundaries.
pub fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }

    let limit = max_chars.max(100);
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_chars = 0_usize;

    for line in text.lines() {
        let line_chars = line.chars().count();
        if line_chars > limit {
            if !current.trim().is_empty() {
                chunks.push(std::mem::take(&mut current));
                current_chars = 0;
            }
            let mut slice_buf = String::new();
            let mut slice_len = 0_usize;
            for ch in line.chars() {
                slice_buf.push(ch);
                slice_len += 1;
                if slice_len >= limit {
                    chunks.push(std::mem::take(&mut slice_buf));
                    slice_len = 0;
                }
            }
            if !slice_buf.trim().is_empty() {
                chunks.push(slice_buf);
            }
            continue;
        }

        let needed = line_chars + usize::from(!current.is_empty());
        if current_chars + needed > limit && !current.trim().is_empty() {
            chunks.push(std::mem::take(&mut current));
            current_chars = 0;
        }

        if !current.is_empty() {
            current.push('\n');
            current_chars += 1;
        }
        current.push_str(line);
        current_chars += line_chars;
    }

    if !current.trim().is_empty() {
        chunks.push(current);
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn indexing_is_idempotent_and_tracks_changes_and_deletions() {
        let tmp = TempDir::new().unwrap();
        let proj_dir = tmp.path().join("demo");
        fs::create_dir_all(proj_dir.join("src")).unwrap();
        fs::create_dir_all(proj_dir.join("target")).unwrap();

        fs::write(
            proj_dir.join("src/scheduler.rs"),
            "pub fn schedule_task() {\n    // round robin scheduler\n}\n",
        )
        .unwrap();
        fs::write(
            proj_dir.join("notes.md"),
            "# Architecture\nWait-free scheduler notes.\n",
        )
        .unwrap();
        fs::write(proj_dir.join("target/ignored.rs"), "fn ignored() {}").unwrap();

        let mut store = Store::open_in_memory().unwrap();
        store
            .create_project("demo", Some(&proj_dir), Some("Demo project"))
            .unwrap();

        let first = index_path(&mut store, &proj_dir, Some("demo")).unwrap();
        assert_eq!(first.scanned, 2);
        assert_eq!(first.added, 2);
        assert_eq!(first.deleted, 0);

        let second = index_path(&mut store, &proj_dir, Some("demo")).unwrap();
        assert_eq!(second.scanned, 2);
        assert_eq!(second.unchanged, 2);
        assert_eq!(second.added, 0);

        let hits = store.search("round robin", Some("demo"), 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "scheduler.rs");

        fs::write(
            proj_dir.join("src/scheduler.rs"),
            "pub fn schedule_task() {\n    // priority queue scheduler\n}\n",
        )
        .unwrap();
        fs::remove_file(proj_dir.join("notes.md")).unwrap();

        let third = index_path(&mut store, &proj_dir, Some("demo")).unwrap();
        assert_eq!(third.scanned, 1);
        assert_eq!(third.modified, 1);
        assert_eq!(third.deleted, 1);

        assert!(
            store
                .search("Wait-free", Some("demo"), 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .search("priority queue", Some("demo"), 10)
                .unwrap()
                .len(),
            1
        );

        let ctx = store.project_context("demo", 10, false).unwrap();
        assert_eq!(ctx.active_objects, 1);
        assert_eq!(ctx.deleted_objects, 1);
        assert_eq!(ctx.recent_events.len(), 4);
    }

    #[test]
    fn indexer_respects_vosignore_and_no_ignore_flag() {
        let tmp = TempDir::new().unwrap();
        let proj_dir = tmp.path().join("ign");
        fs::create_dir_all(proj_dir.join("out")).unwrap();
        fs::write(proj_dir.join(".vosignore"), "out/\n").unwrap();
        fs::write(proj_dir.join("main.rs"), "fn main() {}").unwrap();
        fs::write(proj_dir.join("out/build.bin"), "binary").unwrap();

        let mut store = Store::open_in_memory().unwrap();
        store.create_project("ign", Some(&proj_dir), None).unwrap();

        let r1 = index_path(&mut store, &proj_dir, Some("ign")).unwrap();
        assert_eq!(r1.scanned, 2);

        let r2 = index_path_with_options(
            &mut store,
            &proj_dir,
            Some("ign"),
            IndexOptions {
                no_ignore: true,
                ..IndexOptions::default()
            },
        )
        .unwrap();
        assert_eq!(r2.scanned, 3);
        assert_eq!(r2.added, 1);
    }
}

#[cfg(test)]
mod relation_indexing_tests {
    use std::fs;

    use tempfile::TempDir;
    use vos_core::GraphDirection;
    use vos_store::Store;

    use super::*;

    #[test]
    fn indexes_deterministic_relations_idempotently_and_handles_deletions() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("rustapp");
        fs::create_dir_all(root.join("src/transformer")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();

        fs::write(
            root.join("README.md"),
            "# RustApp\nRead [Architecture](docs/ARCH.md) and check `kv_cache.rs`.\n",
        )
        .unwrap();
        fs::write(
            root.join("docs/ARCH.md"),
            "# Architecture\nCore entry: [lib.rs](../src/lib.rs).\n",
        )
        .unwrap();
        fs::write(root.join("src/lib.rs"), "pub mod transformer;\n").unwrap();
        fs::write(
            root.join("src/transformer/mod.rs"),
            "pub mod kv_cache;\npub mod layer;\nuse crate::transformer::layer::Layer;\n",
        )
        .unwrap();
        fs::write(
            root.join("src/transformer/kv_cache.rs"),
            "use super::layer;\npub struct KvCache;\n",
        )
        .unwrap();
        fs::write(root.join("src/transformer/layer.rs"), "pub struct Layer;\n").unwrap();

        let mut store = Store::open_in_memory().unwrap();
        store
            .create_project("rustapp", Some(root.as_path()), None)
            .unwrap();

        let first = index_path(&mut store, &root, Some("rustapp")).unwrap();
        assert_eq!(first.added, 6);
        assert!(first.relations >= 6);

        let graph = store
            .project_graph(
                "rustapp",
                Some("transformer/mod.rs"),
                GraphDirection::Both,
                2,
                5,
            )
            .unwrap();
        assert_eq!(graph.hubs[0].outgoing_count, 3); // mod kv_cache, mod layer, use layer
        assert_eq!(graph.hubs[0].incoming_count, 1); // src/lib.rs

        // Re-indexing without changes is 100% idempotent with no extra events or duplicate edges.
        let second = index_path(&mut store, &root, Some("rustapp")).unwrap();
        assert_eq!(second.added, 0);
        assert_eq!(second.modified, 0);
        assert_eq!(second.unchanged, 6);
        assert_eq!(second.relations, first.relations);

        // Removing layer.rs cleans up all edges pointing to it.
        fs::remove_file(root.join("src/transformer/layer.rs")).unwrap();
        let third = index_path(&mut store, &root, Some("rustapp")).unwrap();
        assert_eq!(third.deleted, 1);

        let graph_after = store
            .project_graph(
                "rustapp",
                Some("transformer/mod.rs"),
                GraphDirection::Outgoing,
                2,
                5,
            )
            .unwrap();
        assert_eq!(graph_after.hubs[0].outgoing_count, 1);
    }
}

#[cfg(test)]
mod incremental_index_tests {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use tempfile::TempDir;
    use vos_store::Store;

    use super::*;

    /// Moves every file mtime an hour into the past so the racy-mtime guard
    /// lets the next run trust stat signatures.
    fn backdate(dir: &Path, offset_secs: u64) {
        let when = SystemTime::now() - Duration::from_secs(3600 + offset_secs);
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                backdate(&path, offset_secs);
            } else {
                fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(when)
                    .unwrap();
            }
        }
    }

    fn backdate_file(path: &Path) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(1800))
            .unwrap();
    }

    fn canon(path: &Path) -> String {
        canonicalize_path(path).unwrap()
    }

    fn fixture() -> (TempDir, std::path::PathBuf, Store) {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("app");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(
            root.join("README.md"),
            "# App\nRead [Architecture](docs/ARCH.md) and [lib](src/lib.rs).\n",
        )
        .unwrap();
        fs::write(root.join("src/lib.rs"), "pub mod util;\n").unwrap();
        fs::write(root.join("src/util.rs"), "pub fn helper() {}\n").unwrap();
        fs::write(root.join("docs/GUIDE.md"), "# Guide\nNothing here.\n").unwrap();
        backdate(&root, 0);
        let store = Store::open_in_memory().unwrap();
        store.create_project("app", Some(root.as_path()), None).unwrap();
        (tmp, root, store)
    }

    #[test]
    fn unchanged_files_are_reused_without_reading() {
        let (_tmp, root, mut store) = fixture();
        let first = index_path(&mut store, &root, Some("app")).unwrap();
        assert_eq!(first.added, 4);
        assert_eq!(first.reused, 0);
        assert!(!first.root_hash.is_empty());
        assert_eq!(first.changed_dirs, 3); // app, app/src, app/docs

        let second = index_path(&mut store, &root, Some("app")).unwrap();
        assert_eq!(second.reused, 4);
        assert_eq!(second.unchanged, 4);
        assert_eq!(second.added + second.modified + second.deleted, 0);
        assert_eq!(second.changed_dirs, 0);
        assert_eq!(second.root_hash, first.root_hash);
        assert_eq!(second.relations, first.relations);
        assert_eq!(
            store.index_tree_hash(&canon(&root)).unwrap(),
            Some(first.root_hash)
        );
    }

    #[test]
    fn modifying_one_file_rehashes_only_its_ancestors() {
        let (_tmp, root, mut store) = fixture();
        let first = index_path(&mut store, &root, Some("app")).unwrap();
        let docs_hash = store.index_tree_hash(&canon(&root.join("docs"))).unwrap();
        let src_hash = store.index_tree_hash(&canon(&root.join("src"))).unwrap();

        fs::write(root.join("src/util.rs"), "pub fn helper() -> u8 { 1 }\n").unwrap();
        backdate_file(&root.join("src/util.rs"));
        let second = index_path(&mut store, &root, Some("app")).unwrap();
        assert_eq!(second.modified, 1);
        assert_eq!(second.reused, 3);
        assert_eq!(second.changed_dirs, 2); // app/src and app
        assert_ne!(second.root_hash, first.root_hash);
        assert_eq!(
            store.index_tree_hash(&canon(&root.join("docs"))).unwrap(),
            docs_hash
        );
        assert_ne!(
            store.index_tree_hash(&canon(&root.join("src"))).unwrap(),
            src_hash
        );
    }

    #[test]
    fn added_file_resolves_references_from_reused_files() {
        let (_tmp, root, mut store) = fixture();
        let first = index_path(&mut store, &root, Some("app")).unwrap();

        fs::write(root.join("docs/ARCH.md"), "# Architecture\n").unwrap();
        backdate_file(&root.join("docs/ARCH.md"));
        let second = index_path(&mut store, &root, Some("app")).unwrap();
        assert_eq!(second.added, 1);
        assert_eq!(second.reused, 4);
        // README.md was reused but re-read for references: its link to the new
        // docs/ARCH.md now resolves.
        assert_eq!(second.relations, first.relations + 1);
    }

    #[test]
    fn deleted_file_drops_its_tree_node() {
        let (_tmp, root, mut store) = fixture();
        index_path(&mut store, &root, Some("app")).unwrap();
        let guide = canon(&root.join("docs/GUIDE.md"));
        assert!(store.index_tree_hash(&guide).unwrap().is_some());

        fs::remove_file(root.join("docs/GUIDE.md")).unwrap();
        let second = index_path(&mut store, &root, Some("app")).unwrap();
        assert_eq!(second.deleted, 1);
        assert_eq!(second.reused, 3);
        assert!(store.index_tree_hash(&guide).unwrap().is_none());
        // docs/ is now empty and no longer part of the tree.
        assert!(
            store
                .index_tree_hash(&canon(&root.join("docs")))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn full_option_and_fresh_mtimes_disable_reuse() {
        let (_tmp, root, mut store) = fixture();
        let first = index_path(&mut store, &root, Some("app")).unwrap();

        let full = index_path_with_options(
            &mut store,
            &root,
            Some("app"),
            IndexOptions {
                full: true,
                ..IndexOptions::default()
            },
        )
        .unwrap();
        assert_eq!(full.reused, 0);
        assert_eq!(full.unchanged, 4);
        assert_eq!(full.root_hash, first.root_hash);

        // A file touched just now is within the racy window: it is re-read on
        // this run and the next one.
        fs::File::options()
            .write(true)
            .open(root.join("src/lib.rs"))
            .unwrap()
            .set_modified(SystemTime::now())
            .unwrap();
        let racy = index_path(&mut store, &root, Some("app")).unwrap();
        assert_eq!(racy.reused, 3);
        let again = index_path(&mut store, &root, Some("app")).unwrap();
        assert_eq!(again.reused, 3);
        assert_eq!(again.unchanged, 4);
    }
}
