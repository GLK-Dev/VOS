//! Deterministic token-budgeted Context Compiler (`vos pack`, `v2.0`).

use std::collections::HashSet;
use std::time::Instant;

use vos_core::compact::compact_path;
use vos_core::{ContextPack, FactKind, FactStatus, GraphDirection, PackedItem};

use crate::{SearchFilters, Store, StoreError, is_relevant_coverage};

/// Estimates LLM token count deterministically (`~4` bytes per token, minimum `1`).
pub fn estimate_tokens(text: &str) -> usize {
    text.len().div_ceil(4).max(1)
}

impl Store {
    /// Compiles a deterministic value-per-token context bundle with KV-cache prefix stability enabled.
    pub fn compile_context_pack(
        &self,
        project_name: &str,
        goal: &str,
        token_budget: usize,
    ) -> Result<ContextPack, StoreError> {
        self.compile_context_pack_with_options(project_name, goal, token_budget, true)
    }

    /// Compiles a deterministic value-per-token context bundle with configurable KV-cache layout.
    pub fn compile_context_pack_with_options(
        &self,
        project_name: &str,
        goal: &str,
        token_budget: usize,
        prefix_stable: bool,
    ) -> Result<ContextPack, StoreError> {
        let started = Instant::now();
        let clean_goal = goal.trim();
        if clean_goal.is_empty() {
            return Err(StoreError::InvalidInput("goal must not be empty".to_string()));
        }
        let budget = token_budget.clamp(128, 128_000);

        let cont = self.project_continue(project_name)?;
        let root = cont.resume.project.root_path.as_deref();
        let goal_terms = tokenize_goal(clean_goal);

        let mut candidates: Vec<PackedItem> = Vec::new();
        let mut seen_ids = HashSet::new();

        // 0. Declarative architectural guardrails (`vos.rules.toml`) when present.
        if let Ok(rules) = self.check_guard_rules(project_name, None) {
            let status_txt = if rules.passed { "PASS" } else { "VIOLATIONS" };
            let body = format!(
                "Rules file: `{}` ({} rules, status: {status_txt})",
                rules.rules_path, rules.rules_checked
            );
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                "arch_rules",
                "rule",
                Some(rules.rules_path),
                None,
                "Architectural Guardrails",
                &body,
                112.0,
            );
        }

        // 1. Core orientation header (Git state + active/last session + handoff).
        let mut orient_lines = Vec::new();
        if let Some(git) = &cont.git {
            let dirty = if git.is_dirty {
                format!("dirty ({} changed)", git.changed_files.len())
            } else {
                "clean".to_string()
            };
            orient_lines.push(format!("Git: branch `{}` ({dirty})", git.branch));
            if let Some(subj) = &git.last_commit_subject {
                orient_lines.push(format!("Last commit: {subj}"));
            }
        }
        if let Some(handoff) = &cont.latest_handoff {
            let next = handoff.next_step.as_deref().unwrap_or("-");
            orient_lines.push(format!(
                "Latest handoff ({}): {} | Next: {next}",
                handoff.from_agent, handoff.summary
            ));
        } else if let Some(sess) = &cont.last_session
            && let Some(note) = sess.stop_note.as_deref().or(sess.start_note.as_deref())
        {
            orient_lines.push(format!("Last session note: {note}"));
        }
        if !cont.continue_from.is_empty() {
            let ret: Vec<String> = cont
                .continue_from
                .iter()
                .take(3)
                .map(|c| compact_path(&c.object.path, root))
                .collect();
            orient_lines.push(format!("Resume focus: {}", ret.join(", ")));
        }
        if !orient_lines.is_empty() {
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                "session_git",
                "session_git",
                None,
                None,
                "Workspace & Session Pulse",
                &orient_lines.join("\n"),
                125.0,
            );
        }

        // 2. Active multi-agent leases (collision warnings).
        if !cont.active_leases.is_empty() {
            let lines: Vec<String> = cont
                .active_leases
                .iter()
                .map(|l| format!("- `{}` claimed by `{}`", l.area, l.agent_id))
                .collect();
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                "leases",
                "lease",
                None,
                None,
                "Active Area Leases",
                &lines.join("\n"),
                105.0,
            );
        }

        // 2b. Friction warnings (negative belief memory to avoid recurring mistakes).
        for fric in self.list_frictions(Some(project_name), false, 20)? {
            let path = fric.path.as_deref().map(|fp| compact_path(fp, root));
            let hay = format!(
                "{} {} {} {}",
                fric.symptom,
                fric.avoid_pattern,
                path.as_deref().unwrap_or(""),
                fric.symbol.as_deref().unwrap_or("")
            );
            let relevance = term_overlap_score(&hay, &goal_terms);
            let val = 68.0 + relevance * 34.0 + fric.confidence * 8.0;
            let res_txt = fric
                .resolution
                .as_deref()
                .map(|r| format!(" | Fix: {r}"))
                .unwrap_or_default();
            let body = format!(
                "[{:?} c={:.2}]{} Avoid: {} (Symptom: {}){res_txt}",
                fric.status,
                fric.confidence,
                path.as_deref().map(|fp| format!(" ({fp})")).unwrap_or_default(),
                fric.avoid_pattern,
                fric.symptom
            );
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                &format!("friction:{}", fric.id),
                "friction",
                path,
                fric.symbol,
                "Friction Warning",
                &body,
                val,
            );
        }

        // 2c. Compact Personalized PageRank RepoMap when budget allows.
        if budget >= 1000
            && let Ok(rm) = self.build_repomap_with_roi(&cont.resume.project.name, Some(clean_goal), (budget / 5).clamp(180, 360), false)
            && !rm.entries.is_empty()
        {
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                "repomap_outline",
                "repomap",
                None,
                None,
                "PageRank RepoMap",
                &rm.rendered_markdown,
                76.0,
            );
        }

        // 3. Verified hash-anchored facts. Proposed and stale facts stay out of
        //    the pack until verified; they are only counted.
        let mut unverified_facts = 0usize;
        for fact in self.list_facts(Some(project_name), false, 30)? {
            if fact.status != FactStatus::Active {
                unverified_facts += 1;
                continue;
            }
            let path = fact.path.as_deref().map(|p| compact_path(p, root));
            let hay = format!(
                "{} {} {}",
                fact.fact_text,
                path.as_deref().unwrap_or(""),
                fact.symbol.as_deref().unwrap_or("")
            );
            let relevance = term_overlap_score(&hay, &goal_terms);
            let val = 64.0 + relevance * 36.0;
            let (label, title) = match fact.kind {
                FactKind::Rule => ("Rule", "Verified Rule"),
                FactKind::Fact => ("Active", "Verified Fact"),
            };
            let body = format!(
                "[{label}]{} {}",
                path.as_deref()
                    .map(|p| format!(" ({p})"))
                    .unwrap_or_default(),
                fact.fact_text
            );
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                &format!("fact:{}", fact.id),
                "fact",
                path,
                fact.symbol,
                title,
                &body,
                val,
            );
        }

        // Goal search runs first: its best query-term coverage decides
        // whether anything indexed is relevant to the goal at all.
        let search_hits = self
            .search_with_filters(
                Some(clean_goal),
                SearchFilters {
                    project: Some(project_name),
                    limit: 8,
                    ..SearchFilters::default()
                },
            )
            .unwrap_or_default();
        let goal_term_coverage = search_hits.iter().map(|h| h.term_coverage).fold(0.0_f64, f64::max);
        let no_relevant_memory = !is_relevant_coverage(goal_term_coverage);

        // 4. Ranked AST Symbol slices matching goal.
        let sym_hits = self
            .search_symbols(clean_goal, Some(project_name), 10)
            .unwrap_or_default();
        let mut anchor_path: Option<String> = None;
        for (idx, sym) in sym_hits.into_iter().take(6).enumerate().filter(|_| !no_relevant_memory) {
            let rel = compact_path(&sym.path, root);
            if anchor_path.is_none() {
                anchor_path = Some(rel.clone());
            }
            let capped_end = sym.end_line.min(sym.start_line.saturating_add(70));
            let slice_body = self
                .slice_object(
                    &sym.path,
                    Some(project_name),
                    None,
                    Some(sym.start_line),
                    Some(capped_end),
                )
                .ok()
                .and_then(|s| s.content)
                .unwrap_or_else(|| sym.signature.clone());
            let body = format!(
                "// {}:{}..{} ({})\n{}",
                rel, sym.start_line, sym.end_line, sym.signature, slice_body
            );
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                &format!("sym:{}:{}", rel, sym.name),
                "symbol",
                Some(rel),
                Some(sym.name.clone()),
                &format!("Symbol `{}`", sym.name),
                &body,
                96.0 - (idx as f64) * 5.0,
            );
        }

        // 5. Ranked FTS5 file/chunk matches (searched above).
        for (idx, hit) in search_hits.into_iter().take(6).enumerate().filter(|_| !no_relevant_memory) {
            let rel = compact_path(&hit.path, root);
            if anchor_path.is_none() {
                anchor_path = Some(rel.clone());
            }
            let body = format!("Path: `{rel}`\nExcerpt: {}", hit.snippet);
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                &format!("search:{}", hit.object_id),
                "search",
                Some(rel.clone()),
                None,
                &format!("Match `{rel}`"),
                &body,
                74.0 - (idx as f64) * 4.0,
            );
        }

        // 6. Open Questions tied to goal or project.
        if !cont.open_questions.is_empty() {
            let mut qs: Vec<(f64, &String)> = cont
                .open_questions
                .iter()
                .map(|q| (term_overlap_score(q, &goal_terms), q))
                .collect();
            qs.sort_by(|a, b| b.0.total_cmp(&a.0));
            let top_qs: Vec<String> = qs
                .into_iter()
                .take(5)
                .map(|(_, q)| format!("- {q}"))
                .collect();
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                "open_questions",
                "question",
                None,
                None,
                "Open Questions",
                &top_qs.join("\n"),
                68.0,
            );
        }

        // 7. 1-hop Graph & Co-Change neighbors for primary hit.
        if let Some(target) = anchor_path
            && let Ok(details) = self.show_object_scoped(&target, Some(project_name))
        {
            let mut nlines = Vec::new();
            if let Ok(edges) = self.object_relations(&details.object.id, GraphDirection::Both) {
                for edge in edges.into_iter().take(8) {
                    let from_r = compact_path(&edge.from_path, root);
                    let to_r = compact_path(&edge.to_path, root);
                    nlines.push(format!("- {from_r} -[{}]-> {to_r}", edge.relation_type.as_str()));
                }
            }
            if let Ok(arch) = self.project_archaeology(&target, Some(project_name), 6) {
                for partner in arch.co_change_partners.into_iter().take(4) {
                    nlines.push(format!(
                        "- co-change: `{}` ({} commits, ratio {:.2})",
                        partner.path, partner.co_commits, partner.coupling_ratio
                    ));
                }
            }
            if !nlines.is_empty() {
                push_candidate(
                    &mut candidates,
                    &mut seen_ids,
                    &format!("neighbors:{target}"),
                    "neighbors",
                    Some(target.clone()),
                    None,
                    &format!("Neighbors of `{target}`"),
                    &nlines.join("\n"),
                    56.0,
                );
            }
        }

        let items_considered = candidates.len();
        let header_reserve = 28usize;
        let mut selected = Vec::new();
        let mut used_tokens = header_reserve.min(budget);

        let cmp_eff = |a: &PackedItem, b: &PackedItem| {
            b.efficiency
                .total_cmp(&a.efficiency)
                .then_with(|| b.value.total_cmp(&a.value))
                .then_with(|| a.tokens.cmp(&b.tokens))
                .then_with(|| a.id.cmp(&b.id))
        };

        let mut cache_stable_tokens = used_tokens;
        let mut volatile_tokens = 0usize;

        if prefix_stable {
            let (mut stable_pool, mut volatile_pool): (Vec<_>, Vec<_>) =
                candidates.into_iter().partition(is_cache_stable_item);
            stable_pool.sort_by(cmp_eff);
            volatile_pool.sort_by(cmp_eff);

            let volatile_reserve = if volatile_pool.is_empty() {
                0
            } else {
                (budget / 5).min(180)
            };
            let stable_cap = budget.saturating_sub(volatile_reserve);

            let mut stable_selected = Vec::new();
            for item in stable_pool {
                if used_tokens + item.tokens <= stable_cap {
                    used_tokens += item.tokens;
                    cache_stable_tokens += item.tokens;
                    stable_selected.push(item);
                }
            }
            // Canonical ordering inside cacheable prefix guarantees byte-for-byte KV-cache hits.
            stable_selected.sort_by(|a, b| {
                stable_tier_rank(&a.kind)
                    .cmp(&stable_tier_rank(&b.kind))
                    .then_with(|| a.id.cmp(&b.id))
            });

            let mut volatile_selected = Vec::new();
            for item in volatile_pool {
                if used_tokens + item.tokens <= budget {
                    used_tokens += item.tokens;
                    volatile_tokens += item.tokens;
                    volatile_selected.push(item);
                }
            }
            volatile_selected.sort_by(|a, b| {
                volatile_tier_rank(&a.kind)
                    .cmp(&volatile_tier_rank(&b.kind))
                    .then_with(|| a.id.cmp(&b.id))
            });

            selected.extend(stable_selected);
            selected.extend(volatile_selected);
        } else {
            candidates.sort_by(cmp_eff);
            if let Some(pos) = candidates.iter().position(|c| c.kind == "session_git") {
                let anchor_cost = candidates[pos].tokens;
                if anchor_cost <= budget * 45 / 100 && used_tokens + anchor_cost <= budget {
                    used_tokens += anchor_cost;
                    selected.push(candidates.remove(pos));
                }
            }
            for item in candidates {
                if used_tokens + item.tokens <= budget {
                    used_tokens += item.tokens;
                    selected.push(item);
                }
            }
            selected.sort_by_key(|i| match i.kind.as_str() {
                "session_git" => 0,
                "lease" => 1,
                "rule" => 2,
                "fact" => 3,
                "question" => 4,
                "symbol" => 5,
                "search" => 6,
                _ => 7,
            });
            volatile_tokens = used_tokens.saturating_sub(cache_stable_tokens);
        }

        let items_selected = selected.len();
        let omitted_count = items_considered.saturating_sub(items_selected);
        let utilization_ratio = ((used_tokens as f64 / budget as f64) * 1000.0).round() / 1000.0;

        let abstain_note = if no_relevant_memory {
            format!(
                "No relevant memory: nothing indexed covers enough of this goal (best query-term coverage {goal_term_coverage:.2}); only general project context follows.\n"
            )
        } else {
            String::new()
        };
        let abstain_note = if unverified_facts > 0 {
            format!(
                "{abstain_note}Unverified facts withheld: {unverified_facts} (proposed or stale; `vos fact list`, then `vos fact verify <id> --evidence ...`).
"
            )
        } else {
            abstain_note
        };
        let md = if prefix_stable {
            let mut out = format!("# VOS Context Pack: `{}`\nGoal: {}\n{abstain_note}", cont.resume.project.name, clean_goal);
            let mut emitted_boundary = false;
            for item in &selected {
                if !is_cache_stable_item(item) && !emitted_boundary {
                    out.push_str("\n<!-- VOS_CACHE_BOUNDARY -->\n");
                    emitted_boundary = true;
                }
                out.push_str(&format!("\n## {} [{}t]\n{}\n", item.title, item.tokens, item.content));
            }
            if !emitted_boundary {
                out.push_str("\n<!-- VOS_CACHE_BOUNDARY -->\n");
            }
            out.push_str(&format!(
                "\n<!-- Pack Stats: {used_tokens}/{budget} tokens ({items_selected} packed, {omitted_count} omitted; stable={cache_stable_tokens}t, volatile={volatile_tokens}t) -->\n"
            ));
            out
        } else {
            let mut out = format!(
                "# VOS Context Pack: `{}`\nGoal: {}\n{abstain_note}Budget: {} / {} tokens ({} item(s) packed, {} omitted)\n",
                cont.resume.project.name, clean_goal, used_tokens, budget, items_selected, omitted_count
            );
            for item in &selected {
                out.push_str(&format!("\n## {} [{}t]\n{}\n", item.title, item.tokens, item.content));
            }
            out
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;
        let baseline = self.estimate_project_corpus_tokens(&cont.resume.project.name);
        let _ = self.record_roi_event(Some(&cont.resume.project.name), "pack", baseline, used_tokens, elapsed_ms);

        Ok(ContextPack {
            project_name: cont.resume.project.name,
            goal: clean_goal.to_string(),
            token_budget: budget,
            used_tokens,
            utilization_ratio,
            prefix_stable,
            cache_stable_tokens,
            volatile_tokens,
            items_considered,
            items_selected,
            omitted_count,
            no_relevant_memory,
            goal_term_coverage,
            unverified_facts,
            items: selected,
            rendered_markdown: md,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn push_candidate(
    out: &mut Vec<PackedItem>,
    seen_ids: &mut HashSet<String>,
    id: &str,
    kind: &str,
    path: Option<String>,
    symbol: Option<String>,
    title: &str,
    content: &str,
    value: f64,
) {
    if content.trim().is_empty() || !seen_ids.insert(id.to_string()) {
        return;
    }
    let tokens = estimate_tokens(title) + estimate_tokens(content) + 4;
    let efficiency = (value / tokens as f64 * 1000.0).round() / 1000.0;
    out.push(PackedItem {
        id: id.to_string(),
        kind: kind.to_string(),
        path,
        symbol,
        title: title.to_string(),
        content: content.to_string(),
        tokens,
        value,
        efficiency,
    });
}

fn tokenize_goal(goal: &str) -> Vec<String> {
    goal.split(|c: char| !c.is_alphanumeric() && c != '_')
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 3)
        .collect()
}

fn term_overlap_score(haystack: &str, terms: &[String]) -> f64 {
    if terms.is_empty() {
        return 0.0;
    }
    let lower = haystack.to_lowercase();
    let hits = terms.iter().filter(|t| lower.contains(t.as_str())).count();
    hits as f64 / terms.len() as f64
}


fn is_cache_stable_item(item: &PackedItem) -> bool {
    match item.kind.as_str() {
        "rule" | "symbol" | "search" => true,
        "fact" | "friction" | "repomap" => !item.content.starts_with("[Stale]"),
        _ => false,
    }
}

fn stable_tier_rank(kind: &str) -> u8 {
    match kind {
        "rule" => 0,
        "friction" => 1,
        "fact" => 2,
        "repomap" => 3,
        "symbol" => 4,
        "search" => 5,
        _ => 6,
    }
}

fn volatile_tier_rank(kind: &str) -> u8 {
    match kind {
        "question" => 0,
        "neighbors" => 1,
        "fact" => 2,
        "lease" => 3,
        "session_git" => 4,
        _ => 5,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MIN_RELEVANT_TERM_COVERAGE, UpsertObjectInput};
    use tempfile::TempDir;
    use vos_core::{ObjectKind, SymbolInput, SymbolKind};

    #[test]
    fn context_compiler_packs_high_value_slices_strictly_within_budget() {
        let tmp = TempDir::new().unwrap();
        let root = vos_core::util::canonicalize_path(tmp.path()).unwrap();
        let src_dir = std::path::Path::new(&root).join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let file = src_dir.join("router.rs");
        let code = "pub fn route_request(path: &str) -> bool {\n    path.starts_with(\"/api\")\n}\n";
        std::fs::write(&file, code).unwrap();

        let mut store = Store::open_in_memory().unwrap();
        let proj = store.create_project("web", Some(std::path::Path::new(&root)), None).unwrap();
        let mut batch = store.begin_index_batch().unwrap();
        let outcome = batch
            .upsert_object(UpsertObjectInput {
                project_id: Some(proj.id.clone()),
                path: file.to_string_lossy().into_owned(),
                kind: ObjectKind::Code,
                title: "router.rs".into(),
                summary: Some("HTTP router".into()),
                content_hash: "r1".into(),
                size_bytes: code.len() as i64,
                modified_at: 100,
                is_noise: false,
                chunks: vec![code.to_string()],
            })
            .unwrap();
        batch
            .sync_symbols(
                outcome.object_id(),
                &[SymbolInput {
                    name: "route_request".into(),
                    kind: SymbolKind::Fn,
                    signature: "pub fn route_request(path: &str) -> bool".into(),
                    start_line: 1,
                    end_line: 3,
                }],
                true,
            )
            .unwrap();
        batch.commit().unwrap();
        store
            .add_fact(Some("web"), "All /api routes require auth header", Some("src/router.rs"), Some("route_request"), None)
            .unwrap();

        let pack = store.compile_context_pack("web", "route_request api", 1500).unwrap();
        assert!(pack.used_tokens <= 1500);
        assert!(pack.items_selected >= 2);
        assert!(pack.rendered_markdown.contains("route_request"));

        let tiny = store.compile_context_pack("web", "route_request api", 200).unwrap();
        assert!(tiny.used_tokens <= 200);

        // Verify byte-for-byte KV-cache prefix invariance across volatile lease/session changes.
        let before = store.compile_context_pack("web", "route_request api", 1500).unwrap();
        let before_prefix = before
            .rendered_markdown
            .split("<!-- VOS_CACHE_BOUNDARY -->")
            .next()
            .unwrap()
            .to_string();

        store
            .claim_area("web", "src", "agent-kv", 30, Some("touching routes"))
            .unwrap();
        store.start_session("web", Some("new volatile session")).unwrap();

        let after = store.compile_context_pack("web", "route_request api", 1500).unwrap();
        let after_prefix = after
            .rendered_markdown
            .split("<!-- VOS_CACHE_BOUNDARY -->")
            .next()
            .unwrap();
        assert_eq!(before_prefix, after_prefix);
        assert!(after.volatile_tokens > 0);
        assert!(!after.no_relevant_memory);

        let unrelated = store
            .compile_context_pack("web", "configure prometheus metrics exporter", 1500)
            .unwrap();
        assert!(unrelated.no_relevant_memory);
        assert!(unrelated.goal_term_coverage < MIN_RELEVANT_TERM_COVERAGE);
        assert!(unrelated.rendered_markdown.contains("No relevant memory"));

        // Verification gate: a proposed fact is withheld until verified with evidence.
        let proposed = store
            .propose_fact(Some("web"), "route_request strips trailing slashes", Some("src/router.rs"), None, Some("agent"))
            .unwrap();
        let gated = store.compile_context_pack("web", "route_request api", 1500).unwrap();
        assert_eq!(gated.unverified_facts, 1);
        assert!(!gated.items.iter().any(|i| i.id == format!("fact:{}", proposed.id)));
        assert!(gated.rendered_markdown.contains("Unverified facts withheld: 1"));

        store.verify_fact(&proposed.id, "test:cargo test router").unwrap();
        let opened = store.compile_context_pack("web", "route_request api", 1500).unwrap();
        assert_eq!(opened.unverified_facts, 0);
        assert!(opened.items.iter().any(|i| i.id == format!("fact:{}", proposed.id)));
    }
}
