//! Deterministic token-savings & latency ROI telemetry (`vos roi`, `v2.1`).

use std::collections::HashMap;

use rusqlite::params;
use vos_core::util::now_unix;
use vos_core::{RoiCommandStats, RoiReport};

use crate::{Store, StoreError};

impl Store {
    /// Records one CLI or MCP command invocation with its baseline vs emitted token footprint.
    pub fn record_roi_event(
        &self,
        project_name: Option<&str>,
        command: &str,
        baseline_tokens: usize,
        emitted_tokens: usize,
        duration_ms: u64,
    ) -> Result<(), StoreError> {
        let project_id = match project_name {
            Some(name) => self.get_project_by_name(name)?.map(|p| p.id),
            None => None,
        };
        let saved = baseline_tokens.saturating_sub(emitted_tokens);
        self.conn.execute(
            "INSERT INTO roi_events (
                project_id, command, baseline_tokens, emitted_tokens, saved_tokens, duration_ms, created_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                project_id,
                command,
                baseline_tokens as i64,
                emitted_tokens as i64,
                saved as i64,
                duration_ms as i64,
                now_unix(),
            ],
        )?;
        Ok(())
    }

    /// Estimates full active corpus token count (`sum(size_bytes) / 4`) for a project baseline.
    pub fn estimate_project_corpus_tokens(&self, project_name: &str) -> usize {
        let Ok(Some(proj)) = self.get_project_by_name(project_name) else {
            return 0;
        };
        let total_bytes: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(size_bytes), 0)
                 FROM objects
                 WHERE project_id = ?1 AND is_deleted = 0 AND is_noise = 0",
                params![proj.id],
                |row| row.get(0),
            )
            .unwrap_or(0);
        ((total_bytes.max(0) as usize).div_ceil(4)).max(1)
    }

    /// Aggregates observed token savings and execution latency from `roi_events`.
    pub fn roi_report(&self, project_name: Option<&str>) -> Result<RoiReport, StoreError> {
        let filter_id = match project_name {
            Some(name) => {
                let p = self
                    .get_project_by_name(name)?
                    .ok_or_else(|| StoreError::NotFound("project", name.to_string()))?;
                Some(p.id)
            }
            None => None,
        };

        let mut stmt = self.conn.prepare(
            "SELECT command, baseline_tokens, emitted_tokens, saved_tokens, duration_ms
             FROM roi_events
             WHERE (?1 IS NULL OR project_id = ?1)",
        )?;
        let rows = stmt
            .query_map(params![filter_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?.max(0) as usize,
                    row.get::<_, i64>(2)?.max(0) as usize,
                    row.get::<_, i64>(3)?.max(0) as usize,
                    row.get::<_, i64>(4)?.max(0) as usize,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;

        let mut total_calls = 0usize;
        let mut total_baseline = 0usize;
        let mut total_emitted = 0usize;
        let mut total_saved = 0usize;
        let mut total_dur_ms = 0usize;

        #[derive(Default)]
        struct Accum {
            calls: usize,
            baseline: usize,
            emitted: usize,
            saved: usize,
            dur_ms: usize,
        }
        let mut by_cmd: HashMap<String, Accum> = HashMap::new();

        for (cmd, base, emit, saved, dur) in rows {
            total_calls += 1;
            total_baseline += base;
            total_emitted += emit;
            total_saved += saved;
            total_dur_ms += dur;
            let e = by_cmd.entry(cmd).or_default();
            e.calls += 1;
            e.baseline += base;
            e.emitted += emit;
            e.saved += saved;
            e.dur_ms += dur;
        }

        let mut by_command: Vec<RoiCommandStats> = by_cmd
            .into_iter()
            .map(|(command, a)| RoiCommandStats {
                command,
                calls: a.calls,
                baseline_tokens: a.baseline,
                emitted_tokens: a.emitted,
                saved_tokens: a.saved,
                avg_latency_ms: if a.calls > 0 {
                    ((a.dur_ms as f64 / a.calls as f64) * 10.0).round() / 10.0
                } else {
                    0.0
                },
            })
            .collect();
        by_command.sort_by(|a, b| {
            b.saved_tokens
                .cmp(&a.saved_tokens)
                .then_with(|| a.command.cmp(&b.command))
        });

        let savings_ratio = if total_baseline > 0 {
            ((total_saved as f64 / total_baseline as f64) * 1000.0).round() / 1000.0
        } else {
            0.0
        };
        let avg_latency_ms = if total_calls > 0 {
            ((total_dur_ms as f64 / total_calls as f64) * 10.0).round() / 10.0
        } else {
            0.0
        };

        Ok(RoiReport {
            project_filter: project_name.map(str::to_string),
            total_calls,
            total_baseline_tokens: total_baseline,
            total_emitted_tokens: total_emitted,
            total_saved_tokens: total_saved,
            savings_ratio,
            avg_latency_ms,
            by_command,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roi_telemetry_records_and_aggregates_token_savings() {
        let store = Store::open_in_memory().unwrap();
        store.create_project("roiproj", None, None).unwrap();
        store
            .record_roi_event(Some("roiproj"), "pack", 12_000, 1_200, 42)
            .unwrap();
        store
            .record_roi_event(Some("roiproj"), "slice", 3_000, 300, 18)
            .unwrap();

        let rep = store.roi_report(Some("roiproj")).unwrap();
        assert_eq!(rep.total_calls, 2);
        assert_eq!(rep.total_baseline_tokens, 15_000);
        assert_eq!(rep.total_emitted_tokens, 1_500);
        assert_eq!(rep.total_saved_tokens, 13_500);
        assert_eq!(rep.savings_ratio, 0.9);
        assert_eq!(rep.by_command[0].command, "pack");
    }
}
