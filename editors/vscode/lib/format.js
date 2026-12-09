// Pure formatting helpers for the VOS VS Code extension.
// No dependency on the `vscode` module, so they run under `node --test`.
"use strict";

/** Formats a token count compactly: 950, 12.3k, 2.9M. */
function formatTokens(n) {
  if (typeof n !== "number" || !Number.isFinite(n)) return "-";
  const abs = Math.abs(n);
  if (abs >= 1e9) return (n / 1e9).toFixed(1) + "B";
  if (abs >= 1e6) return (n / 1e6).toFixed(1) + "M";
  if (abs >= 1e3) return (n / 1e3).toFixed(1) + "k";
  return String(Math.round(n));
}

/** Formats a ratio in [0, 1] as a percentage. */
function formatPercent(ratio) {
  if (typeof ratio !== "number" || !Number.isFinite(ratio)) return "-";
  return (ratio * 100).toFixed(ratio >= 0.995 || ratio === 0 ? 0 : 1) + "%";
}

/** Formats an elapsed duration between two unix timestamps (seconds). */
function formatElapsed(startedAt, nowSecs) {
  if (typeof startedAt !== "number") return "-";
  const s = Math.max(0, Math.floor(nowSecs - startedAt));
  if (s < 60) return s + "s";
  if (s < 3600) return Math.floor(s / 60) + "m";
  if (s < 86400) return Math.floor(s / 3600) + "h " + Math.floor((s % 3600) / 60) + "m";
  return Math.floor(s / 86400) + "d " + Math.floor((s % 86400) / 3600) + "h";
}

/** Parses the single JSON document printed by `vos ... --json --compact`. */
function parseVosJson(stdout) {
  const text = String(stdout || "").trim();
  if (!text) throw new Error("vos printed no output");
  const value = JSON.parse(text);
  if (value && typeof value === "object" && !Array.isArray(value) && typeof value.error === "string") {
    throw new Error(value.error);
  }
  return value;
}

/** Status bar text for a `vos ide status` result. */
function statusText(status, nowSecs) {
  if (!status || !status.project) return "$(database) VOS: not registered";
  const parts = ["$(database) " + status.project];
  if (status.session) {
    parts.push("$(clock) " + formatElapsed(status.session.started_at, nowSecs));
  } else {
    parts.push("$(debug-pause) no session");
  }
  if (status.roi && status.roi.calls > 0) {
    parts.push("$(arrow-down) " + formatTokens(status.roi.saved_tokens));
  }
  if (status.frictions > 0) parts.push("$(warning) " + status.frictions);
  return parts.join("  ");
}

/** Markdown tooltip lines for a `vos ide status` result. */
function statusTooltip(status, nowSecs) {
  if (!status || !status.project) {
    return "This workspace is not a registered VOS project. Run `vos init` in its root.";
  }
  const lines = ["**VOS** project `" + status.project + "`"];
  if (status.root) lines.push("Root: `" + status.root + "`");
  const s = status.session;
  if (s) {
    lines.push(
      "Session open for " + formatElapsed(s.started_at, nowSecs) +
        " (predicted recovery: " + s.predicted_difficulty + ", score " + s.predicted_score + ")",
    );
    if (s.return_point) lines.push("Return point: `" + s.return_point + "`");
    if (s.start_note) lines.push("Goal: " + escapeMarkdown(s.start_note));
  } else {
    lines.push("No open work session.");
  }
  const roi = status.roi;
  if (roi && roi.calls > 0) {
    lines.push(
      "Token ROI: " + formatTokens(roi.saved_tokens) + " tokens saved over " + roi.calls +
        " call(s) (" + formatPercent(roi.savings_ratio) + " of baseline)",
    );
  } else {
    lines.push("Token ROI: no telemetry yet.");
  }
  lines.push("Friction warnings: " + (status.frictions || 0));
  return lines.join("\n\n");
}

/** Escapes characters with meaning in Markdown inline text. */
function escapeMarkdown(text) {
  return String(text).replace(/([\\`*_{}[\]()#+\-.!|<>])/g, "\\$1");
}

/** Markdown hover for a `vos why --json --compact` result. */
function whyMarkdown(why, maxRelated) {
  if (!why || !why.object) return null;
  const limit = typeof maxRelated === "number" ? maxRelated : 5;
  const lines = [];
  const flags = [];
  if (why.is_active_area) flags.push("active area");
  if (why.is_starting_point) flags.push("starting point");
  lines.push(
    "**VOS: why is this here** — `" + why.object.path + "` in `" + (why.project_name || "?") + "`" +
      (why.area ? ", area `" + why.area + "`" : "") +
      (flags.length ? " (" + flags.join(", ") + ")" : ""),
  );
  if (Array.isArray(why.tags) && why.tags.length) {
    lines.push("Tags: " + why.tags.map((t) => "`" + (t.name || t) + "`").join(" "));
  }
  const related = Array.isArray(why.related) ? why.related.slice(0, limit) : [];
  if (related.length) {
    lines.push(
      related
        .map((r) => "- `" + r.path + "` — " + (Array.isArray(r.reasons) ? r.reasons.slice(0, 3).join(", ") : ""))
        .join("\n"),
    );
  } else {
    lines.push("No related objects recorded.");
  }
  return lines.join("\n\n");
}

/** Related paths of a `vos why` result, for a quick pick. */
function relatedItems(why) {
  if (!why || !Array.isArray(why.related)) return [];
  return why.related
    .filter((r) => r && typeof r.path === "string")
    .map((r) => ({
      label: r.path,
      description: typeof r.score === "number" ? "score " + r.score : "",
      detail: Array.isArray(r.reasons) ? r.reasons.join(", ") : "",
      path: r.path,
    }));
}

module.exports = {
  escapeMarkdown,
  formatElapsed,
  formatPercent,
  formatTokens,
  parseVosJson,
  relatedItems,
  statusText,
  statusTooltip,
  whyMarkdown,
};
