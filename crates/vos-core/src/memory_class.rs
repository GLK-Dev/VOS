//! Memory taxonomy: every stored memory object is episodic, semantic or
//! procedural.
//!
//! * **Episodic** memory records what happened: work sessions, handoffs,
//!   frictions, commits, leases and open questions.
//! * **Semantic** memory records what is true: verified facts, the symbol
//!   graph, the repository map and decisions.
//! * **Procedural** memory records how to work: explicit rules and playbooks
//!   distilled from verified successful sessions. Playbooks are exported as
//!   Agent Skills (`SKILL.md`), see [`render_skill_md`].
//!
//! The class is derived from the object kind, so no stored row has to change.

use serde::Serialize;
use std::fmt;

/// Episodic, semantic or procedural memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryClass {
    Episodic,
    Semantic,
    Procedural,
}

impl MemoryClass {
    /// Returns the canonical snake_case name.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Episodic => "episodic",
            Self::Semantic => "semantic",
            Self::Procedural => "procedural",
        }
    }

    /// Classifies a memory object or context-pack item kind. Returns `None`
    /// for workspace content (code slices, search hits, test lists), which is
    /// read from the repository rather than remembered.
    pub fn of_kind(kind: &str) -> Option<Self> {
        match kind {
            "session" | "session_git" | "session_note" | "handoff" | "friction" | "commit"
            | "event" | "lease" | "leases" | "question" | "open_questions" | "roi" => {
                Some(Self::Episodic)
            }
            "fact" | "repomap" | "repomap_outline" | "neighbors" | "graph" | "relation"
            | "concept" | "decision" | "insight" => Some(Self::Semantic),
            "rule" | "arch_rules" | "guard_rule" | "playbook" => Some(Self::Procedural),
            _ => None,
        }
    }
}

impl fmt::Display for MemoryClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A pitfall seen while working in an area, with how it was resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaybookPitfall {
    pub symptom: String,
    pub avoid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
}

/// Procedural memory for one project area, distilled from verified
/// successful work sessions.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Playbook {
    /// Agent Skills name: lowercase letters, digits and hyphens, at most 64 chars.
    pub name: String,
    pub project_name: String,
    /// Project area (top one or two path segments, e.g. `crates/vos-store`).
    pub area: String,
    /// What the skill covers and when to use it (at most 1024 chars).
    pub description: String,
    /// Stop notes of the successful sessions, oldest first, deduplicated.
    pub steps: Vec<String>,
    /// Active explicit rules that apply to the area or the whole project.
    pub rules: Vec<String>,
    /// Active frictions anchored in the area.
    pub pitfalls: Vec<PlaybookPitfall>,
    /// Other areas changed in the same successful sessions, most frequent first.
    pub related_areas: Vec<String>,
    /// IDs of the successful sessions the playbook was distilled from.
    pub evidence_sessions: Vec<String>,
    /// Mean recovery quality (1-5) of the evidence sessions.
    pub mean_quality: f64,
}

/// Marker written into generated `SKILL.md` frontmatter; files without it are
/// never overwritten.
pub const SKILL_GENERATOR_MARKER: &str = "generated-by: vos";

const SKILL_NAME_MAX: usize = 64;
const SKILL_DESCRIPTION_MAX: usize = 1024;

/// Builds an Agent Skills name (`[a-z0-9-]`, no leading, trailing or doubled
/// hyphens, at most 64 chars) from free-form parts.
pub fn skill_name(parts: &[&str]) -> String {
    let mut out = String::new();
    for ch in parts.join("-").chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut name: String = out.chars().take(SKILL_NAME_MAX).collect();
    while name.ends_with('-') {
        name.pop();
    }
    if name.is_empty() { "vos-playbook".to_string() } else { name }
}

/// Clips `text` to `max` chars on a char boundary.
pub fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(max.saturating_sub(3)).collect();
    clipped.push_str("...");
    clipped
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// YAML double-quoted scalar.
fn yaml_quote(text: &str) -> String {
    let escaped = one_line(text).replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Renders a playbook as an Agent Skills `SKILL.md` document: YAML
/// frontmatter (`name`, `description`, `metadata`) followed by a markdown body.
pub fn render_skill_md(playbook: &Playbook) -> String {
    let description = clip_chars(&one_line(&playbook.description), SKILL_DESCRIPTION_MAX);
    let mut md = String::new();
    md.push_str("---\n");
    md.push_str(&format!("name: {}\n", playbook.name));
    md.push_str(&format!("description: {}\n", yaml_quote(&description)));
    md.push_str("metadata:\n");
    md.push_str(&format!("  {SKILL_GENERATOR_MARKER}\n"));
    md.push_str("  memory-class: procedural\n");
    md.push_str(&format!("  project: {}\n", yaml_quote(&playbook.project_name)));
    md.push_str(&format!("  area: {}\n", yaml_quote(&playbook.area)));
    md.push_str(&format!(
        "  evidence-sessions: \"{}\"\n",
        playbook.evidence_sessions.len()
    ));
    md.push_str(&format!("  mean-quality: \"{:.1}\"\n", playbook.mean_quality));
    md.push_str("---\n\n");

    md.push_str(&format!("# {} playbook: {}\n\n", playbook.project_name, playbook.area));
    md.push_str(&format!(
        "Distilled by VOS from {} verified successful work session(s) in `{}` (mean recovery quality {:.1}/5). Regenerate with `vos skill export`; do not edit by hand.\n",
        playbook.evidence_sessions.len(),
        playbook.area,
        playbook.mean_quality
    ));

    if !playbook.rules.is_empty() {
        md.push_str("\n## Rules\n\n");
        for rule in &playbook.rules {
            md.push_str(&format!("- {}\n", one_line(rule)));
        }
    }
    if !playbook.steps.is_empty() {
        md.push_str("\n## What worked\n\n");
        for (i, step) in playbook.steps.iter().enumerate() {
            md.push_str(&format!("{}. {}\n", i + 1, one_line(step)));
        }
    }
    if !playbook.pitfalls.is_empty() {
        md.push_str("\n## Pitfalls\n\n");
        for p in &playbook.pitfalls {
            md.push_str(&format!("- **{}**: avoid {}", one_line(&p.symptom), one_line(&p.avoid)));
            if let Some(res) = &p.resolution {
                md.push_str(&format!("; resolved by {}", one_line(res)));
            }
            md.push('\n');
        }
    }
    if !playbook.related_areas.is_empty() {
        md.push_str("\n## Usually changed together\n\n");
        for area in &playbook.related_areas {
            md.push_str(&format!("- `{area}`\n"));
        }
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_existing_object_kinds() {
        assert_eq!(MemoryClass::of_kind("friction"), Some(MemoryClass::Episodic));
        assert_eq!(MemoryClass::of_kind("session_git"), Some(MemoryClass::Episodic));
        assert_eq!(MemoryClass::of_kind("fact"), Some(MemoryClass::Semantic));
        assert_eq!(MemoryClass::of_kind("repomap"), Some(MemoryClass::Semantic));
        assert_eq!(MemoryClass::of_kind("rule"), Some(MemoryClass::Procedural));
        assert_eq!(MemoryClass::of_kind("playbook"), Some(MemoryClass::Procedural));
        assert_eq!(MemoryClass::of_kind("search"), None);
        assert_eq!(MemoryClass::of_kind("frame"), None);
    }

    #[test]
    fn skill_names_follow_agent_skills_charset() {
        assert_eq!(skill_name(&["vos", "My Project", "crates/vos-store"]), "vos-my-project-crates-vos-store");
        assert_eq!(skill_name(&["--", "(root)"]), "root");
        assert_eq!(skill_name(&["!!"]), "vos-playbook");
        let long = "x".repeat(100);
        let name = skill_name(&["vos", &long]);
        assert_eq!(name.len(), 64);
        assert!(!name.ends_with('-'));
    }

    #[test]
    fn renders_frontmatter_and_sections() {
        let pb = Playbook {
            name: "vos-demo-src".into(),
            project_name: "demo".into(),
            area: "src".into(),
            description: "Use when \"changing\" src.\nSecond line".into(),
            steps: vec!["Ran cargo test before commit".into()],
            rules: vec!["Never unwrap outside tests".into()],
            pitfalls: vec![PlaybookPitfall {
                symptom: "Deadlock".into(),
                avoid: "nested locks".into(),
                resolution: Some("single lock order".into()),
            }],
            related_areas: vec!["tests".into()],
            evidence_sessions: vec!["s1".into(), "s2".into()],
            mean_quality: 4.5,
        };
        let md = render_skill_md(&pb);
        assert!(md.starts_with("---\nname: vos-demo-src\n"));
        assert!(md.contains("description: \"Use when \\\"changing\\\" src. Second line\"\n"));
        assert!(md.contains(SKILL_GENERATOR_MARKER));
        assert!(md.contains("## Rules\n\n- Never unwrap outside tests"));
        assert!(md.contains("1. Ran cargo test before commit"));
        assert!(md.contains("**Deadlock**: avoid nested locks; resolved by single lock order"));
        assert!(md.contains("- `tests`"));
    }
}
