//! Deterministic token-budgeted Context Compiler (`vos pack`, `v2.0`).

use std::collections::HashSet;
use std::time::Instant;

use vos_core::compact::compact_path;
use vos_core::{
    ContextPack, FactKind, FactStatus, GraphDirection, ObjectKind, PackedItem, SearchHit, SymbolRecord,
    TaskType, classify_task, extract_trace_anchors,
};

use crate::{SearchFilters, Store, StoreError, is_relevant_coverage};

/// Client cache lifetime for cache-stable pack items and the stable prefix.
const STABLE_TTL_MS: u64 = 3_600_000;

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
        // Task-type routing: the goal's shape decides which retrieval route
        // gets extra value (tests, trace frames, ripple set, docs, RepoMap).
        let task_type = classify_task(clean_goal);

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

        // 2c. Compact Personalized PageRank RepoMap when budget allows. It is
        //     the primary route for general goals, so the gate is lower there.
        let (repomap_min_budget, repomap_value) = if task_type == TaskType::General {
            (600, 90.0)
        } else {
            (1000, 76.0)
        };
        if budget >= repomap_min_budget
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
                repomap_value,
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
        let mut no_relevant_memory = !is_relevant_coverage(goal_term_coverage);
        // Distinct project-relative paths the goal resolved to, most specific first.
        let mut anchor_paths: Vec<String> = Vec::new();

        // 3b. Stack-trace route: exact frame locations and frame functions.
        //     A resolved frame is direct evidence, so it lifts abstention.
        if task_type == TaskType::StackTrace {
            let anchors = extract_trace_anchors(clean_goal);
            let active = self
                .list_active_object_paths(Some(&cont.resume.project.id))
                .unwrap_or_default();
            for (idx, (frame_path, line)) in anchors.locations.iter().take(4).enumerate() {
                let Some(full) = resolve_frame_path(frame_path, &active, root) else {
                    continue;
                };
                let start = line.saturating_sub(12).max(1);
                let end = line.saturating_add(12);
                let Some(content) = self
                    .slice_object(&full, Some(project_name), None, Some(start), Some(end))
                    .ok()
                    .and_then(|s| s.content)
                else {
                    continue;
                };
                let rel = compact_path(&full, root);
                push_candidate(
                    &mut candidates,
                    &mut seen_ids,
                    &format!("frame:{rel}:{line}"),
                    "frame",
                    Some(rel.clone()),
                    None,
                    &format!("Trace frame `{rel}:{line}`"),
                    &format!("// {rel}:{start}..{end} (frame line {line})\n{content}"),
                    110.0 - (idx as f64) * 6.0,
                );
                push_unique(&mut anchor_paths, rel);
            }
            for (idx, name) in anchors.symbols.iter().take(4).enumerate() {
                let Some(sym) = self
                    .search_symbols(name, Some(project_name), 5)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|s| s.name == *name)
                else {
                    continue;
                };
                let rel = compact_path(&sym.path, root);
                let body = self.symbol_slice_body(&sym, project_name, &rel);
                push_candidate(
                    &mut candidates,
                    &mut seen_ids,
                    &format!("sym:{}:{}", rel, sym.name),
                    "symbol",
                    Some(rel.clone()),
                    Some(sym.name.clone()),
                    &format!("Frame symbol `{}`", sym.name),
                    &body,
                    100.0 - (idx as f64) * 5.0,
                );
                push_unique(&mut anchor_paths, rel);
            }
            if !anchor_paths.is_empty() {
                no_relevant_memory = false;
            }
        }

        // 4. Ranked AST Symbol slices matching goal.
        let sym_hits = self
            .search_symbols(clean_goal, Some(project_name), 10)
            .unwrap_or_default();
        for (idx, sym) in sym_hits.into_iter().take(6).enumerate().filter(|_| !no_relevant_memory) {
            let rel = compact_path(&sym.path, root);
            let body = self.symbol_slice_body(&sym, project_name, &rel);
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                &format!("sym:{}:{}", rel, sym.name),
                "symbol",
                Some(rel.clone()),
                Some(sym.name.clone()),
                &format!("Symbol `{}`", sym.name),
                &body,
                96.0 - (idx as f64) * 5.0,
            );
            push_unique(&mut anchor_paths, rel);
        }

        // 5. Ranked FTS5 file/chunk matches (searched above). Doc questions
        //    boost documentation hits and pull in the best doc matches even
        //    when code outranks them.
        let doc_question = task_type == TaskType::DocQuestion;
        let mut fts_hits: Vec<(f64, SearchHit)> = search_hits
            .into_iter()
            .take(6)
            .enumerate()
            .map(|(idx, hit)| {
                let boost = if doc_question && is_doc_hit(&hit) { 20.0 } else { 0.0 };
                (74.0 - (idx as f64) * 4.0 + boost, hit)
            })
            .collect();
        if doc_question && !no_relevant_memory && !fts_hits.iter().any(|(_, h)| is_doc_hit(h)) {
            let doc_hits = self
                .search_with_filters(
                    Some(clean_goal),
                    SearchFilters {
                        project: Some(project_name),
                        kind: Some(ObjectKind::Doc),
                        limit: 3,
                        ..SearchFilters::default()
                    },
                )
                .unwrap_or_default();
            for (idx, hit) in doc_hits.into_iter().enumerate() {
                if is_relevant_coverage(hit.term_coverage) {
                    fts_hits.push((86.0 - (idx as f64) * 4.0, hit));
                }
            }
        }
        for (value, hit) in fts_hits.into_iter().filter(|_| !no_relevant_memory) {
            let rel = compact_path(&hit.path, root);
            push_unique(&mut anchor_paths, rel.clone());
            let body = format!("Path: `{rel}`\nExcerpt: {}", hit.snippet);
            push_candidate(
                &mut candidates,
                &mut seen_ids,
                &format!("search:{rel}"),
                "search",
                Some(rel.clone()),
                None,
                &format!("Match `{rel}`"),
                &body,
                value,
            );
        }

        // 5b. Affected tests: the main route for test lookups, part of the
        //     ripple set for edits and the re-run list for stack traces.
        let tests_value = match task_type {
            TaskType::TestLookup => Some(118.0),
            TaskType::Edit => Some(80.0),
            TaskType::StackTrace => Some(66.0),
            TaskType::DocQuestion | TaskType::General => None,
        };
        if let Some(value) = tests_value
            && (!anchor_paths.is_empty() || task_type == TaskType::TestLookup)
        {
            let targets: Vec<String> = anchor_paths.iter().take(3).cloned().collect();
            if let Ok(report) = self.affected_tests(project_name, &targets)
                && !report.affected_tests.is_empty()
            {
                let mut lines: Vec<String> = report
                    .affected_tests
                    .iter()
                    .take(10)
                    .map(|t| format!("- `{}` (distance {}: {})", t.path, t.distance, t.reason))
                    .collect();
                for cmd in report.suggested_commands.iter().take(3) {
                    lines.push(format!("Run: `{cmd}`"));
                }
                let (id, scope) = if targets.is_empty() {
                    ("affected_tests:git", "changed files".to_string())
                } else {
                    ("affected_tests:goal", targets.join(", "))
                };
                push_candidate(
                    &mut candidates,
                    &mut seen_ids,
                    id,
                    "tests",
                    None,
                    None,
                    &format!("Affected Tests ({scope})"),
                    &lines.join("\n"),
                    value,
                );
            }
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

        // 7. 1-hop Graph & Co-Change neighbors for primary hit: the ripple
        //    set, weighted up for edits and stack traces.
        let neighbors_value = match task_type {
            TaskType::Edit => 84.0,
            TaskType::StackTrace => 70.0,
            _ => 56.0,
        };
        if let Some(target) = anchor_paths.first().cloned()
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
                    neighbors_value,
                );
            }
        }

        // Learned pack utilities: per-kind multipliers from logged outcomes
        // (inactive until enough packs have one; guardrails never reweighted).
        let utility_factors = self.pack_utility_factors(&cont.resume.project.name).unwrap_or_default();
        if !utility_factors.is_empty() {
            for item in &mut candidates {
                if let Some(f) = utility_factors.iter().find(|f| f.kind == item.kind) {
                    item.value = ((item.value * f.factor) * 1000.0).round() / 1000.0;
                    item.efficiency = (item.value / item.tokens as f64 * 1000.0).round() / 1000.0;
                }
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
                "frame" | "symbol" => 5,
                "search" | "tests" => 6,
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
        let prefix_hash = stable_prefix_hash(prefix_stable, &selected);
        let prefix_ttl_ms = if prefix_hash.is_some() { STABLE_TTL_MS } else { 0 };
        let md = if prefix_stable {
            let mut out = format!(
                "# VOS Context Pack: `{}`\nGoal: {}\nTask: {task_type}\n{abstain_note}",
                cont.resume.project.name, clean_goal
            );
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
                "# VOS Context Pack: `{}`\nGoal: {}\nTask: {task_type}\n{abstain_note}Budget: {} / {} tokens ({} item(s) packed, {} omitted)\n",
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
        let _ = self.record_pack_telemetry(
            &cont.resume.project.name,
            cont.resume.project.root_path.as_deref(),
            clean_goal,
            task_type,
            &selected,
        );

        Ok(ContextPack {
            project_name: cont.resume.project.name,
            goal: clean_goal.to_string(),
            task_type,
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
            utility_factors,
            prefix_hash,
            prefix_ttl_ms,
            items: selected,
            rendered_markdown: md,
        })
    }
}

impl Store {
    /// Source slice for a symbol (capped at 70 lines), falling back to its signature.
    fn symbol_slice_body(&self, sym: &SymbolRecord, project_name: &str, rel: &str) -> String {
        let capped_end = sym.end_line.min(sym.start_line.saturating_add(70));
        let slice_body = self
            .slice_object(&sym.path, Some(project_name), None, Some(sym.start_line), Some(capped_end))
            .ok()
            .and_then(|s| s.content)
            .unwrap_or_else(|| sym.signature.clone());
        format!(
            "// {}:{}..{} ({})\n{}",
            rel, sym.start_line, sym.end_line, sym.signature, slice_body
        )
    }
}

fn push_unique(paths: &mut Vec<String>, path: String) {
    if !paths.contains(&path) {
        paths.push(path);
    }
}

fn is_doc_hit(hit: &SearchHit) -> bool {
    hit.kind == ObjectKind::Doc || {
        let lower = hit.path.to_lowercase();
        [".md", ".mdx", ".rst", ".adoc", ".txt"].iter().any(|ext| lower.ends_with(ext))
    }
}

/// Maps a trace path (absolute, project-relative or crate-relative such as
/// `src/lib.rs`) to the stored path of an indexed object. A suffix match
/// must be unambiguous.
fn resolve_frame_path(
    frame_path: &str,
    active: &[crate::graph::ActiveObjectRef],
    root: Option<&str>,
) -> Option<String> {
    let want = frame_path.replace('\\', "/").trim_start_matches("./").to_lowercase();
    let suffix = format!("/{want}");
    let mut suffix_hits = Vec::new();
    for obj in active {
        let full = obj.path.replace('\\', "/").to_lowercase();
        let rel = compact_path(&obj.path, root).replace('\\', "/").to_lowercase();
        if full == want || rel == want {
            return Some(obj.path.clone());
        }
        if full.ends_with(&suffix) {
            suffix_hits.push(&obj.path);
        }
    }
    match suffix_hits.as_slice() {
        [only] => Some((*only).clone()),
        _ => None,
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
    let mut item = PackedItem {
        id: id.to_string(),
        kind: kind.to_string(),
        path,
        symbol,
        title: title.to_string(),
        content: content.to_string(),
        tokens,
        value,
        efficiency,
        memory_class: vos_core::MemoryClass::of_kind(kind),
        content_hash: vos_core::util::short_digest(&[kind, title, content]),
        ttl_ms: 0,
    };
    if is_cache_stable_item(&item) {
        item.ttl_ms = STABLE_TTL_MS;
    }
    out.push(item);
}

/// Digest over the leading cache-stable items in emitted order, or `None`
/// when the pack has no stable prefix.
fn stable_prefix_hash(prefix_stable: bool, items: &[PackedItem]) -> Option<String> {
    if !prefix_stable {
        return None;
    }
    let parts: Vec<&str> = items
        .iter()
        .take_while(|item| is_cache_stable_item(item))
        .flat_map(|item| [item.id.as_str(), item.content_hash.as_str()])
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(vos_core::util::short_digest(&parts))
    }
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
        "rule" | "frame" | "symbol" | "search" => true,
        // Goal-anchored test lists are deterministic; the git fallback is not.
        "tests" => item.id != "affected_tests:git",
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
        "frame" => 4,
        "symbol" => 5,
        "search" => 6,
        "tests" => 7,
        _ => 8,
    }
}

fn volatile_tier_rank(kind: &str) -> u8 {
    match kind {
        "question" => 0,
        "neighbors" => 1,
        "fact" => 2,
        "lease" => 3,
        "session_git" => 4,
        "tests" => 5,
        _ => 6,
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

        // Stable identity: the prefix digest survives volatile changes, every
        // item carries a content hash, and only stable items get a cache TTL.
        assert!(before.prefix_hash.is_some());
        assert_eq!(before.prefix_hash, after.prefix_hash);
        assert_eq!(after.prefix_ttl_ms, STABLE_TTL_MS);
        assert!(after.items.iter().all(|i| i.content_hash.len() == 16));
        for item in &after.items {
            let expected = if is_cache_stable_item(item) { STABLE_TTL_MS } else { 0 };
            assert_eq!(item.ttl_ms, expected, "{}", item.id);
        }
        assert!(after.items.iter().any(|i| i.ttl_ms == 0));
        assert!(
            after
                .items
                .iter()
                .filter(|i| i.kind == "search")
                .all(|i| Some(i.id.trim_start_matches("search:")) == i.path.as_deref())
        );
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

    #[test]
    fn task_routing_picks_frames_tests_and_docs() {
        let tmp = TempDir::new().unwrap();
        let root = vos_core::util::canonicalize_path(tmp.path()).unwrap();
        let base = std::path::Path::new(&root);
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::create_dir_all(base.join("tests")).unwrap();
        std::fs::write(base.join("Cargo.toml"), "[package]\nname = \"web\"\nversion = \"0.1.0\"\n").unwrap();
        let files = [
            (
                "src/router.rs",
                ObjectKind::Code,
                "pub fn route_request(path: &str) -> bool {\n    path.starts_with(\"/api\")\n}\n",
            ),
            (
                "tests/router_test.rs",
                ObjectKind::Code,
                "#[test]\nfn api_paths_route() {\n    assert!(web::route_request(\"/api/x\"));\n}\n",
            ),
            (
                "README.md",
                ObjectKind::Doc,
                "# Routing guide\nThe dispatcher sends every /api path through route_request.\n",
            ),
        ];

        let mut store = Store::open_in_memory().unwrap();
        let proj = store.create_project("web", Some(base), None).unwrap();
        let mut batch = store.begin_index_batch().unwrap();
        for (i, (rel, kind, body)) in files.iter().enumerate() {
            let full = base.join(rel);
            std::fs::write(&full, body).unwrap();
            let outcome = batch
                .upsert_object(UpsertObjectInput {
                    project_id: Some(proj.id.clone()),
                    path: full.to_string_lossy().into_owned(),
                    kind: *kind,
                    title: rel.to_string(),
                    summary: None,
                    content_hash: format!("h{i}"),
                    size_bytes: body.len() as i64,
                    modified_at: 100,
                    is_noise: false,
                    chunks: vec![body.to_string()],
                })
                .unwrap();
            if *rel == "src/router.rs" {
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
            }
        }
        batch.commit().unwrap();

        let trace = "thread 'main' panicked at src/router.rs:2:5:\nindex out of bounds";
        let pack = store.compile_context_pack("web", trace, 2000).unwrap();
        assert_eq!(pack.task_type, TaskType::StackTrace);
        assert!(pack.items.iter().any(|i| i.kind == "frame" && i.id.contains("router.rs:2")));
        assert!(!pack.no_relevant_memory);
        assert!(pack.rendered_markdown.contains("Task: stack_trace"));

        let tests = store
            .compile_context_pack("web", "which tests cover route_request", 2000)
            .unwrap();
        assert_eq!(tests.task_type, TaskType::TestLookup);
        let item = tests.items.iter().find(|i| i.kind == "tests").unwrap();
        assert!(item.content.contains("tests/router_test.rs"));

        let doc = store
            .compile_context_pack("web", "explain the dispatcher api path", 2000)
            .unwrap();
        assert_eq!(doc.task_type, TaskType::DocQuestion);
        assert!(doc.items.iter().any(|i| i.path.as_deref().is_some_and(|p| p.ends_with("README.md"))));
    }
}
