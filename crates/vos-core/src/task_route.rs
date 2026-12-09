//! Deterministic task-type classification for context-pack routing.
//!
//! A pack goal is classified by keyword and shape (no model calls) into a
//! [`TaskType`]. The packer uses it to pick which retrieval route gets the
//! budget: affected tests for test lookups, frame anchors for stack traces,
//! the ripple set for edits, documentation for doc questions and the RepoMap
//! otherwise.

use serde::Serialize;
use std::fmt;

/// Kind of work a context-pack goal describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    /// Finding which tests cover some code, or why a test fails.
    TestLookup,
    /// Diagnosing a pasted panic, backtrace or compiler error.
    StackTrace,
    /// Changing code: fix, refactor, rename, implement.
    Edit,
    /// Asking how or why something works, or about documentation.
    DocQuestion,
    /// Anything else: general orientation.
    General,
}

impl TaskType {
    /// Returns the canonical snake_case name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TestLookup => "test_lookup",
            Self::StackTrace => "stack_trace",
            Self::Edit => "edit",
            Self::DocQuestion => "doc_question",
            Self::General => "general",
        }
    }
}

impl fmt::Display for TaskType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A `path:line` location or a function name pulled out of a stack trace.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TraceAnchors {
    /// `(path, line)` pairs in order of appearance, deduplicated.
    pub locations: Vec<(String, usize)>,
    /// Function or method names from frames, deduplicated.
    pub symbols: Vec<String>,
}

const TRACE_MARKERS: &[&str] = &[
    "panicked at",
    "stack backtrace",
    "traceback (most recent call last)",
    "exception in thread",
    "unhandled exception",
    "segmentation fault",
    "error[e",
];

const ERROR_WORDS: &[&str] = &[
    "error", "panic", "panicked", "exception", "crash", "crashed", "failed", "failure", "abort",
];

const TEST_WORDS: &[&str] = &["test", "tests", "testing", "tested", "spec", "specs", "unittest", "pytest"];

const EDIT_WORDS: &[&str] = &[
    "fix", "refactor", "rename", "change", "modify", "implement", "add", "remove", "delete",
    "update", "replace", "extract", "move", "migrate", "rewrite", "edit", "patch", "split",
    "merge", "inline", "port", "optimize", "support",
];

const QUESTION_LEADS: &[&str] = &["how", "why", "what", "explain", "describe", "document"];

const DOC_WORDS: &[&str] = &[
    "doc", "docs", "documentation", "readme", "guide", "tutorial", "changelog", "architecture",
    "overview", "design", "explain",
];

/// Classifies a pack goal. Precedence: stack trace, test lookup, question,
/// edit, documentation keyword, general.
pub fn classify_task(goal: &str) -> TaskType {
    let lower = goal.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect();
    let has = |set: &[&str]| words.iter().any(|w| set.contains(w));

    if looks_like_stack_trace(goal, &lower, &words) {
        return TaskType::StackTrace;
    }
    if has(TEST_WORDS) {
        return TaskType::TestLookup;
    }
    let question_shaped = words.first().is_some_and(|w| QUESTION_LEADS.contains(w))
        || goal.trim_end().ends_with('?');
    if question_shaped && !words.first().is_some_and(|w| EDIT_WORDS.contains(w)) {
        return TaskType::DocQuestion;
    }
    if has(EDIT_WORDS) {
        return TaskType::Edit;
    }
    if has(DOC_WORDS) {
        return TaskType::DocQuestion;
    }
    TaskType::General
}

fn looks_like_stack_trace(raw: &str, lower: &str, words: &[&str]) -> bool {
    if TRACE_MARKERS.iter().any(|m| lower.contains(m)) {
        return true;
    }
    let locations = extract_trace_anchors(raw).locations.len();
    locations >= 2 || (locations == 1 && words.iter().any(|w| ERROR_WORDS.contains(w)))
}

/// Extracts `path:line[:col]` locations (also Python `File "x", line N`)
/// and frame function names (`at foo::bar`, `in func`, `N: crate::f`).
pub fn extract_trace_anchors(text: &str) -> TraceAnchors {
    let mut out = TraceAnchors::default();
    let push_loc = |path: &str, line: usize, out: &mut TraceAnchors| {
        let path = path.trim_start_matches("./").replace('\\', "/");
        if !out.locations.iter().any(|(p, l)| *p == path && *l == line) {
            out.locations.push((path, line));
        }
    };

    let lines: Vec<&str> = text.lines().collect();
    for line in &lines {
        // Python: File "pkg/mod.py", line 12, in func
        if let Some(rest) = line.trim_start().strip_prefix("File \"")
            && let Some((path, tail)) = rest.split_once('"')
        {
            let num: String = tail
                .trim_start_matches([',', ' '])
                .trim_start_matches("line")
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(n) = num.parse::<usize>()
                && is_source_path(path)
            {
                push_loc(path, n, &mut out);
            }
            if let Some((_, func)) = tail.rsplit_once(" in ") {
                push_symbol(func, &mut out.symbols);
            }
            continue;
        }

        for token in line.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '\'' | '"' | ',' | '`' | '[' | ']')) {
            if let Some((path, n)) = split_location(token) {
                push_loc(&path, n, &mut out);
            }
        }

        let trimmed = line.trim_start();
        // Rust backtrace frame: `  3: crate::module::func` or Java/JS `at a.b.c(...)`.
        let frame = trimmed
            .split_once(": ")
            .filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
            .map(|(_, f)| f)
            .or_else(|| trimmed.strip_prefix("at "));
        if let Some(frame) = frame {
            let name = frame
                .split(|c: char| c.is_whitespace() || c == '(')
                .next()
                .unwrap_or_default();
            push_symbol(name, &mut out.symbols);
        }
    }
    out
}

fn push_symbol(raw: &str, symbols: &mut Vec<String>) {
    // Keep the last path segment of `a::b::func` / `a.b.func`, drop generics and hashes.
    let base = raw.trim().split('<').next().unwrap_or_default();
    let last = base
        .rsplit([':', '.'])
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let name: String = last.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    let generic = matches!(name.as_str(), "main" | "new" | "call" | "run" | "closure" | "module" | "lambda");
    let is_ident = name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_');
    // Rust symbol hashes look like `h0123456789abcdef`.
    let is_hash = name.len() == 17
        && name.starts_with('h')
        && name.chars().skip(1).all(|c| c.is_ascii_hexdigit());
    if name.len() >= 3 && is_ident && !generic && !is_hash && !symbols.contains(&name) {
        symbols.push(name);
    }
}

/// Parses `path.ext:line` or `path.ext:line:col` (a trailing `:` is allowed).
fn split_location(token: &str) -> Option<(String, usize)> {
    let token = token.trim_end_matches([':', '.', ';']);
    let mut parts = token.rsplitn(3, ':');
    let last = parts.next()?;
    let mid = parts.next()?;
    let (path, line) = match parts.next() {
        Some(head) if mid.chars().all(|c| c.is_ascii_digit()) && last.chars().all(|c| c.is_ascii_digit()) => {
            (head, mid)
        }
        Some(head) => (token.get(..head.len() + 1 + mid.len())?, last),
        None => (mid, last),
    };
    // A Windows drive letter (`C:`) leaves the path portion as `C`; reject.
    let n = line.parse::<usize>().ok().filter(|n| *n > 0)?;
    is_source_path(path).then(|| (path.to_string(), n))
}

fn is_source_path(path: &str) -> bool {
    let Some((stem, ext)) = path.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && !path.contains("://")
        && (1..=5).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_rust_panic_as_stack_trace() {
        let goal = "thread 'main' panicked at src/store.rs:42:9:\ncalled `Option::unwrap()` on a `None` value";
        assert_eq!(classify_task(goal), TaskType::StackTrace);
        let anchors = extract_trace_anchors(goal);
        assert_eq!(anchors.locations, vec![("src/store.rs".to_string(), 42)]);
    }

    #[test]
    fn classifies_python_traceback_and_extracts_frames() {
        let goal = "Traceback (most recent call last):\n  File \"app/main.py\", line 10, in <module>\n  File \"app/db.py\", line 33, in connect_pool\nValueError: bad";
        assert_eq!(classify_task(goal), TaskType::StackTrace);
        let anchors = extract_trace_anchors(goal);
        assert_eq!(
            anchors.locations,
            vec![("app/main.py".to_string(), 10), ("app/db.py".to_string(), 33)]
        );
        assert_eq!(anchors.symbols, vec!["connect_pool".to_string()]);
    }

    #[test]
    fn extracts_rust_backtrace_frame_symbols() {
        let goal = "stack backtrace:\n   3: vos_store::packer::compile_context_pack\n             at ./crates/vos-store/src/packer.rs:120:5";
        let anchors = extract_trace_anchors(goal);
        assert!(anchors.symbols.contains(&"compile_context_pack".to_string()));
        assert!(anchors.locations.contains(&("crates/vos-store/src/packer.rs".to_string(), 120)));
    }

    #[test]
    fn single_location_needs_an_error_word() {
        assert_eq!(classify_task("error in src/lib.rs:10"), TaskType::StackTrace);
        assert_eq!(classify_task("refactor src/lib.rs:10 helper"), TaskType::Edit);
    }

    #[test]
    fn classifies_test_edit_doc_and_general_goals() {
        assert_eq!(classify_task("which tests cover the packer"), TaskType::TestLookup);
        assert_eq!(classify_task("fix the failing search test"), TaskType::TestLookup);
        assert_eq!(classify_task("rename compile_context_pack"), TaskType::Edit);
        assert_eq!(classify_task("add a watch mode to the indexer"), TaskType::Edit);
        assert_eq!(classify_task("how does fact verification work"), TaskType::DocQuestion);
        assert_eq!(classify_task("is abstention calibrated?"), TaskType::DocQuestion);
        assert_eq!(classify_task("architecture of the MCP layer"), TaskType::DocQuestion);
        assert_eq!(classify_task("search ranking"), TaskType::General);
    }

    #[test]
    fn urls_and_drive_letters_are_not_locations() {
        assert!(extract_trace_anchors("see http://example.com:8080").locations.is_empty());
        assert!(split_location("C:").is_none());
        assert!(split_location("version:2").is_none());
    }
}
