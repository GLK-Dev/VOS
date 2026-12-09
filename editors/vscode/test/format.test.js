"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const f = require("../lib/format");

test("formatTokens is compact", () => {
  assert.equal(f.formatTokens(950), "950");
  assert.equal(f.formatTokens(12345), "12.3k");
  assert.equal(f.formatTokens(2894512), "2.9M");
  assert.equal(f.formatTokens(undefined), "-");
});

test("formatPercent and formatElapsed", () => {
  assert.equal(f.formatPercent(0.999), "100%");
  assert.equal(f.formatPercent(0.4567), "45.7%");
  assert.equal(f.formatPercent(0), "0%");
  assert.equal(f.formatElapsed(100, 130), "30s");
  assert.equal(f.formatElapsed(0, 3 * 3600 + 5 * 60), "3h 5m");
  assert.equal(f.formatElapsed(0, 2 * 86400 + 3600), "2d 1h");
  assert.equal(f.formatElapsed(200, 100), "0s");
});

test("parseVosJson surfaces structured errors", () => {
  assert.deepEqual(f.parseVosJson('{"project":"vos"}\n'), { project: "vos" });
  assert.throws(() => f.parseVosJson('{"error":"object not found: x.rs"}'), /object not found/);
  assert.throws(() => f.parseVosJson("   "), /no output/);
  assert.deepEqual(f.parseVosJson("[]"), []);
});

const status = {
  project: "vos",
  root: "E:\\VSCode projects\\VOS",
  session: {
    id: "s1",
    started_at: 1000,
    predicted_difficulty: "Medium",
    predicted_score: 42,
    return_point: "crates/vos-indexer/src/ide.rs",
    start_note: "ship E.3 *now*",
  },
  roi: { calls: 5, saved_tokens: 2894512, savings_ratio: 0.999 },
  frictions: 2,
};

test("statusText shows project, session, ROI and frictions", () => {
  assert.equal(
    f.statusText(status, 1000 + 25 * 60),
    "$(database) vos  $(clock) 25m  $(arrow-down) 2.9M  $(warning) 2",
  );
  const idle = { ...status, session: null, roi: { calls: 0, saved_tokens: 0, savings_ratio: 0 }, frictions: 0 };
  assert.equal(f.statusText(idle, 0), "$(database) vos  $(debug-pause) no session");
  assert.equal(f.statusText({ project: null }, 0), "$(database) VOS: not registered");
});

test("statusTooltip escapes the session note", () => {
  const md = f.statusTooltip(status, 1000 + 60);
  assert.match(md, /project `vos`/);
  assert.match(md, /predicted recovery: Medium, score 42/);
  assert.match(md, /Goal: ship E\\\.3 \\\*now\\\*/);
  assert.match(md, /2\.9M tokens saved over 5 call\(s\) \(100% of baseline\)/);
  assert.match(f.statusTooltip(null, 0), /not a registered VOS project/);
});

const why = {
  object: { path: "crates/vos-mcp/src/apps.rs", title: "apps.rs", kind: "file" },
  project_name: "vos",
  area: "crates",
  is_active_area: true,
  is_starting_point: false,
  tags: ["mcp", { name: "ui" }],
  related: [
    { title: "hud.html", path: "crates/vos-mcp/src/apps/hud.html", kind: "file", score: 9, reasons: ["same directory", "co-changed", "imports", "extra"] },
    { title: "lib.rs", path: "crates/vos-mcp/src/lib.rs", kind: "file", score: 4, reasons: [] },
  ],
};

test("whyMarkdown renders area, flags, tags and related files", () => {
  const md = f.whyMarkdown(why, 5);
  assert.match(md, /`crates\/vos-mcp\/src\/apps\.rs` in `vos`, area `crates` \(active area\)/);
  assert.match(md, /Tags: `mcp` `ui`/);
  assert.match(md, /- `crates\/vos-mcp\/src\/apps\/hud\.html` — same directory, co-changed, imports\n/);
  assert.ok(!md.includes("extra"));
  assert.equal(f.whyMarkdown(why, 1).match(/^- /gm).length, 1);
  assert.match(f.whyMarkdown({ ...why, related: [] }), /No related objects recorded/);
  assert.equal(f.whyMarkdown({}), null);
});

test("relatedItems maps to quick pick entries", () => {
  const items = f.relatedItems(why);
  assert.equal(items.length, 2);
  assert.deepEqual(items[0], {
    label: "crates/vos-mcp/src/apps/hud.html",
    description: "score 9",
    detail: "same directory, co-changed, imports, extra",
    path: "crates/vos-mcp/src/apps/hud.html",
  });
  assert.deepEqual(f.relatedItems(null), []);
});
