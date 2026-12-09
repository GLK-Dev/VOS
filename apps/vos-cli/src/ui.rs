//! On-demand single-binary local Constellation HUD 2.0 (`vos ui`, `v3.0`).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

use anyhow::{Context, Result};
use serde_json::json;
use vos_core::GraphDirection;
use vos_store::Store;

/// Launches the on-demand local Constellation HUD HTTP server until interrupted.
pub fn run_constellation_server(store: &mut Store, port: u16, open_browser: bool) -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("failed to bind Constellation HUD on 127.0.0.1:{port}"))?;
    let bound_port = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{bound_port}/");
    println!("VOS Constellation HUD 2.0 listening at {url} (press Ctrl+C to stop; zero daemon when closed)");

    if open_browser {
        let _ = open_url_in_browser(&url);
    }

    for stream_res in listener.incoming() {
        let Ok(stream) = stream_res else {
            continue;
        };
        if let Ok(should_quit) = handle_connection(store, stream)
            && should_quit
        {
            break;
        }
    }
    Ok(())
}

fn handle_connection(store: &mut Store, mut stream: TcpStream) -> Result<bool> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(false);
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/");

    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" || header == "\n" {
            break;
        }
    }

    if method == "POST" && target == "/api/shutdown" {
        let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"stopped\":true}";
        stream.write_all(resp.as_bytes())?;
        return Ok(true);
    }

    let (status, content_type, body) = dispatch_ui_request(store, method, target);
    let status_text = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {status_text}\r\nContent-Type: {content_type}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    Ok(false)
}

/// Deterministic HTTP route dispatcher shared by the live server and unit tests.
pub fn dispatch_ui_request(
    store: &mut Store,
    method: &str,
    raw_target: &str,
) -> (u16, &'static str, String) {
    let (path, query_str) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    let params = parse_query(query_str);

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => (200, "text/html; charset=utf-8", HUD_HTML.to_string()),
        ("GET", "/api/health") => (200, "application/json", "{\"ok\":true,\"hud_version\":\"2.0\"}".to_string()),
        ("GET", "/api/portfolio") => match store.constellation_portfolio() {
            Ok(p) => json_ok(&p),
            Err(e) => json_err(500, &e.to_string()),
        },
        ("GET", "/api/project") => {
            let Some(name) = params.get("name").filter(|s| !s.is_empty()) else {
                return json_err(400, "missing query param `name`");
            };
            match build_project_zoom(store, name) {
                Ok(v) => json_ok(&v),
                Err(e) => json_err(404, &e.to_string()),
            }
        }
        ("GET", "/api/graph") => {
            let Some(project) = params.get("project").filter(|s| !s.is_empty()) else {
                return json_err(400, "missing query param `project`");
            };
            let focus = params.get("focus").map(String::as_str).filter(|s| !s.is_empty());
            match build_graph_zoom(store, project, focus) {
                Ok(v) => json_ok(&v),
                Err(e) => json_err(404, &e.to_string()),
            }
        }
        ("GET", "/api/bus") => {
            let project = params.get("project").map(String::as_str).filter(|s| !s.is_empty());
            match build_cognitive_bus_zoom(store, project) {
                Ok(v) => json_ok(&v),
                Err(e) => json_err(404, &e.to_string()),
            }
        }
        ("GET", "/api/guard") => {
            let Some(project) = params.get("project").filter(|s| !s.is_empty()) else {
                return json_err(400, "missing query param `project`");
            };
            json_ok(&build_guard_zoom(store, project))
        }
        ("GET", "/api/file") => {
            let Some(project) = params.get("project").filter(|s| !s.is_empty()) else {
                return json_err(400, "missing query param `project`");
            };
            let Some(target) = params.get("target").filter(|s| !s.is_empty()) else {
                return json_err(400, "missing query param `target`");
            };
            match build_file_zoom(store, project, target) {
                Ok(v) => json_ok(&v),
                Err(e) => json_err(404, &e.to_string()),
            }
        }
        ("GET", "/api/pack") => {
            let Some(project) = params.get("project").filter(|s| !s.is_empty()) else {
                return json_err(400, "missing query param `project`");
            };
            let goal = params
                .get("goal")
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("project overview");
            let budget = params
                .get("budget")
                .and_then(|b| b.parse::<usize>().ok())
                .unwrap_or(2000);
            match store.compile_context_pack(project, goal, budget) {
                Ok(pack) => json_ok(&pack),
                Err(e) => json_err(400, &e.to_string()),
            }
        }
        ("POST", "/api/session/start") => {
            let Some(project) = params.get("project").filter(|s| !s.is_empty()) else {
                return json_err(400, "missing query param `project`");
            };
            let note = params.get("note").map(String::as_str);
            let res = store
                .start_session(project, note)
                .map(|s| json!({ "session_id": s.id, "project": s.project_name, "difficulty": s.predicted_difficulty }));
            match res {
                Ok(v) => json_ok(&v),
                Err(e) => json_err(400, &e.to_string()),
            }
        }
        ("POST", "/api/session/stop") => {
            let project = params.get("project").map(String::as_str);
            let quality = params.get("quality").and_then(|q| q.parse::<u8>().ok()).or(Some(5));
            let note = params.get("note").map(String::as_str);
            match store.stop_session(project, quality, note) {
                Ok(s) => json_ok(&s),
                Err(e) => json_err(400, &e.to_string()),
            }
        }
        _ => json_err(404, "route not found"),
    }
}

fn build_project_zoom(store: &Store, project: &str) -> anyhow::Result<serde_json::Value> {
    let cont = store.project_continue(project)?;
    let status = store.project_status(project)?;
    let stats = store.session_stats(Some(project))?;
    let sessions = store.list_sessions(Some(project), 15)?;
    let hubs = store.experimental_hub_importance(project, 15).unwrap_or_default();
    let facts = store.list_facts(Some(project), false, 30)?;
    Ok(json!({
        "continue": cont,
        "status": status,
        "stats": stats,
        "sessions": sessions,
        "hubs": hubs,
        "facts": facts,
    }))
}

fn build_graph_zoom(
    store: &Store,
    project: &str,
    focus: Option<&str>,
) -> anyhow::Result<serde_json::Value> {
    let graph = store.project_graph(project, focus, GraphDirection::Both, 2, 18)?;
    let repomap = store.build_repomap(project, focus, 1500)?;
    Ok(json!({
        "graph": graph,
        "repomap": repomap,
    }))
}

fn build_cognitive_bus_zoom(
    store: &Store,
    project: Option<&str>,
) -> anyhow::Result<serde_json::Value> {
    let facts = store.list_facts(project, false, 40)?;
    let frictions = store.list_frictions(project, false, 30)?;
    let leases = store.list_leases(project)?;
    let roi = store.roi_report(project)?;
    let global_roi = store.roi_report(None)?;
    Ok(json!({
        "facts": facts,
        "frictions": frictions,
        "leases": leases,
        "roi": roi,
        "global_roi": global_roi,
    }))
}

fn build_guard_zoom(store: &Store, project: &str) -> serde_json::Value {
    match store.check_guard_rules(project, None) {
        Ok(report) => json!({
            "configured": true,
            "project_name": report.project_name,
            "rules_path": report.rules_path,
            "rules_checked": report.rules_checked,
            "passed": report.passed,
            "violations": report.violations,
        }),
        Err(err) => json!({
            "configured": false,
            "project_name": project,
            "rules_checked": 0,
            "passed": true,
            "violations": [],
            "note": err.to_string(),
        }),
    }
}

fn build_file_zoom(store: &Store, project: &str, target: &str) -> anyhow::Result<serde_json::Value> {
    let slice = store.slice_object(target, Some(project), None, Some(1), Some(120))?;
    let arch = store.project_archaeology(target, Some(project), 10)?;
    let preflight = store.preflight(project, &[target.to_string()]).ok();
    let facts = store
        .list_facts(Some(project), false, 50)?
        .into_iter()
        .filter(|f| f.path.as_deref().is_some_and(|p| p.contains(target) || target.contains(p)))
        .collect::<Vec<_>>();
    Ok(json!({
        "slice": slice,
        "archaeology": arch,
        "preflight": preflight,
        "facts": facts,
    }))
}

fn json_ok<T: serde::Serialize>(val: &T) -> (u16, &'static str, String) {
    match serde_json::to_string(val) {
        Ok(s) => (200, "application/json", s),
        Err(e) => json_err(500, &e.to_string()),
    }
}

fn json_err(status: u16, msg: &str) -> (u16, &'static str, String) {
    (status, "application/json", json!({ "error": msg }).to_string())
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let mut out = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                && let Ok(val) = u8::from_str_radix(hex, 16)
            {
                out.push(val);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn open_url_in_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}
const HUD_HTML: &str = r####"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>VOS Constellation HUD 2.0</title>
<style>
:root{--bg:#090d16;--panel:#131b2e;--panel2:#0f1626;--border:#24314f;--fg:#e6edf7;--muted:#8b9bb4;--accent:#38bdf8;--warn:#f59e0b;--danger:#f43f5e;--ok:#34d399}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:13.5px/1.45 ui-sans-serif,system-ui,sans-serif}
header{display:flex;justify-content:space-between;align-items:center;padding:12px 20px;border-bottom:1px solid var(--border);background:var(--panel2);gap:12px;flex-wrap:wrap}
.grid{display:grid;grid-template-columns:1fr 1.35fr;gap:14px;padding:16px 20px;max-width:1620px;margin:0 auto}
.card{background:var(--panel);border:1px solid var(--border);border-radius:10px;padding:14px}
h2,h3{margin:0 0 10px;font-size:15px}
.nodes{display:grid;grid-template-columns:repeat(auto-fill,minmax(205px,1fr));gap:9px}
.node{padding:10px;border:1px solid var(--border);border-radius:8px;cursor:pointer;background:var(--panel2);transition:.15s}
.node:hover,.node.active{border-color:var(--accent);transform:translateY(-1px)}
.pill{display:inline-block;padding:2px 7px;border-radius:999px;font-size:11px;font-weight:600;margin-right:4px}
.Easy,.ok-pill{background:rgba(52,211,153,.18);color:var(--ok)}
.Medium,.warn-pill{background:rgba(245,158,11,.18);color:var(--warn)}
.Hard,.err-pill{background:rgba(244,63,94,.2);color:var(--danger)}
.info-pill{background:rgba(56,189,248,.16);color:var(--accent)}
.btn{background:var(--accent);color:#04111d;border:0;border-radius:6px;padding:6px 11px;font-weight:600;cursor:pointer;font-size:12px}
.btn.sec{background:#1f2a44;color:var(--fg)}
.tabs{display:flex;gap:6px;margin:10px 0;border-bottom:1px solid var(--border);padding-bottom:8px;flex-wrap:wrap}
.tab{background:#182238;color:var(--muted);border:1px solid var(--border);border-radius:6px;padding:5px 10px;font-size:12px;font-weight:600;cursor:pointer}
.tab.active{background:rgba(56,189,248,.18);color:var(--accent);border-color:var(--accent)}
input{background:#090d16;border:1px solid var(--border);color:var(--fg);border-radius:6px;padding:6px 9px}
pre{background:#070b12;border:1px solid var(--border);padding:10px;border-radius:6px;overflow:auto;max-height:280px;font-size:12px;white-space:pre-wrap}
.row{display:flex;gap:8px;flex-wrap:wrap;align-items:center}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(135px,1fr));gap:8px;margin-bottom:10px}
.kpi{background:var(--panel2);border:1px solid var(--border);border-radius:8px;padding:8px 10px}
.kpi strong{display:block;font-size:16px;color:var(--accent)}
.list a{display:block;color:var(--accent);text-decoration:none;padding:3px 0;font-family:monospace;font-size:12px;cursor:pointer}
.list a:hover{text-decoration:underline}
.muted{color:var(--muted);font-size:12px}
svg{width:100%;background:#070b12;border:1px solid var(--border);border-radius:8px;margin-bottom:10px}
#galaxy{height:185px}#depGraph{height:250px}
@media(max-width:1024px){.grid{grid-template-columns:1fr}}
</style>
</head>
<body>
<header>
  <div>
    <strong>VOS Constellation HUD 2.0</strong>
    <span class="pill info-pill">v3.0</span>
    <span class="muted" id="meta">loading...</span>
  </div>
  <div class="row">
    <span class="pill ok-pill" id="roiBadge">ROI: --</span>
    <button class="btn sec" onclick="loadPortfolio()">Refresh</button>
  </div>
</header>
<div class="grid">
  <div class="card">
    <h2>Portfolio Constellation</h2>
    <svg id="galaxy" viewBox="0 0 600 185"></svg>
    <div id="nodes" class="nodes"></div>
    <h3 style="margin-top:14px">Cognitive Bus &amp; Token ROI</h3>
    <div id="busKpis" class="kpis"></div>
    <div id="busBody" class="muted">Loading leases, anchored facts, and friction warnings...</div>
  </div>
  <div class="card">
    <div class="row" style="justify-content:space-between;margin-bottom:6px">
      <h2 id="projTitle" style="margin:0">Select a project</h2>
      <div class="row">
        <span id="guardBadge" class="pill ok-pill">Guard: --</span>
        <button class="btn" onclick="sessionAct('start')">Start Session</button>
        <button class="btn sec" onclick="sessionAct('stop')">Stop Session</button>
      </div>
    </div>
    <div class="tabs">
      <button class="tab active" id="tab-graph" onclick="switchTab('graph')">Blast Graph &amp; Hubs</button>
      <button class="tab" id="tab-repomap" onclick="switchTab('repomap')">PageRank RepoMap &amp; Guard</button>
      <button class="tab" id="tab-pack" onclick="switchTab('pack')">KV-Cache Context Pack</button>
    </div>

    <div id="pane-graph">
      <div class="muted" style="margin-bottom:6px">Click any node in the SVG Dependency &amp; Blast-Radius Graph to inspect AST symbols, callers, affected tests, and source slice (cyan = outgoing dep, rose = incoming dependent).</div>
      <svg id="depGraph" viewBox="0 0 700 250"></svg>
      <div id="projBody" class="muted">Select a constellation star to inspect hubs and facts.</div>
    </div>

    <div id="pane-repomap" style="display:none">
      <div id="guardOut" class="muted" style="margin-bottom:8px"></div>
      <pre id="repomapOut">Loading Personalized PageRank RepoMap...</pre>
    </div>

    <div id="pane-pack" style="display:none">
      <div class="row" style="margin-bottom:8px">
        <input id="packGoal" placeholder="Goal query (e.g. streamable http mcp)..." style="flex:1"/>
        <input id="packBudget" type="number" value="2000" style="width:95px"/>
        <button class="btn" onclick="runPack()">Compile Pack</button>
      </div>
      <div id="packMeta" class="muted" style="margin-bottom:6px"></div>
      <pre id="packOut">Click Compile Pack to inspect prefix-stable KV-cache boundary output.</pre>
    </div>

    <h3 style="margin-top:12px">File / AST / Callers &amp; Blast Inspector</h3>
    <pre id="fileOut">Click a dependency graph node or hub file above.</pre>
  </div>
</div>
<script>
let curProj = null, curGraph = null;
async function api(u, opt){ const r = await fetch(u, opt); return r.json(); }
function esc(s){ return String(s||'').replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c])); }
function switchTab(name){
  ['graph','repomap','pack'].forEach(t => {
    document.getElementById('pane-'+t).style.display = (t===name)?'block':'none';
    document.getElementById('tab-'+t).classList.toggle('active', t===name);
  });
}
async function loadPortfolio(){
  const p = await api('/api/portfolio');
  document.getElementById('meta').textContent =
    `${p.projects.length} projects | ${p.total_objects} objects | ${p.total_dirty_files} dirty | ${p.total_stale_facts} stale | cal ${p.calibration.total_scored_sessions}s`;
  const svg = document.getElementById('galaxy');
  const cx = 300, cy = 92, n = Math.max(1, p.projects.length);
  svg.innerHTML = p.projects.map((pr, i) => {
    const a = (i / n) * Math.PI * 2;
    const rad = 50 + (i % 2) * 26;
    const x = cx + Math.cos(a) * rad * 2.25, y = cy + Math.sin(a) * rad;
    const col = pr.dirty_files > 0 ? '#38bdf8' : pr.predicted_difficulty === 'Hard' ? '#f43f5e' : '#34d399';
    const r = Math.min(18, 6 + Math.sqrt(pr.active_objects || 1));
    return `<g style="cursor:pointer" onclick="zoomProj('${esc(pr.project_name)}')"><line x1="${cx}" y1="${cy}" x2="${x}" y2="${y}" stroke="#1e293b"/><circle cx="${x}" cy="${y}" r="${r}" fill="${col}" fill-opacity="0.88"/><text x="${x}" y="${y+r+12}" fill="#cbd5e1" font-size="11" text-anchor="middle">${esc(pr.project_name)}</text></g>`;
  }).join('');
  document.getElementById('nodes').innerHTML = p.projects.map(pr => `
    <div class="node ${curProj===pr.project_name?'active':''}" onclick="zoomProj('${esc(pr.project_name)}')">
      <div><strong>${esc(pr.project_name)}</strong> <span class="pill ${pr.predicted_difficulty}">${pr.predicted_difficulty}</span></div>
      <div class="muted">${pr.active_objects} objs | dirty: ${pr.dirty_files} | stale: ${pr.stale_facts_count} | leases: ${pr.active_leases_count}</div>
      <div class="muted">${esc(pr.branch||'-')} · ${esc((pr.top_areas||[]).join(', '))}</div>
    </div>`).join('');
  if(!curProj && p.projects.length) await zoomProj(p.projects[0].project_name);
  else if(curProj) await loadBus(curProj);
}
async function loadBus(project){
  const b = await api('/api/bus' + (project ? '?project='+encodeURIComponent(project) : ''));
  const gRoi = b.global_roi || b.roi || {};
  const pRoi = b.roi || {};
  const pct = ((gRoi.savings_ratio||0)*100).toFixed(1);
  document.getElementById('roiBadge').textContent = `Saved ${(gRoi.total_saved_tokens||0).toLocaleString()} tok (${pct}%)`;
  document.getElementById('busKpis').innerHTML = `
    <div class="kpi"><span class="muted">Project Saved</span><strong>${(pRoi.total_saved_tokens||0).toLocaleString()}</strong></div>
    <div class="kpi"><span class="muted">Savings Ratio</span><strong>${((pRoi.savings_ratio||0)*100).toFixed(1)}%</strong></div>
    <div class="kpi"><span class="muted">Active Leases</span><strong>${(b.leases||[]).length}</strong></div>
    <div class="kpi"><span class="muted">Frictions</span><strong>${(b.frictions||[]).length}</strong></div>`;
  const leases = (b.leases||[]).slice(0,4).map(l => `<div><span class="pill info-pill">lease</span><strong>${esc(l.area)}</strong> by ${esc(l.agent_id)} ${l.branch?'('+esc(l.branch)+')':''}</div>`).join('');
  const frics = (b.frictions||[]).slice(0,4).map(f => `<div><span class="pill warn-pill">avoid</span>${esc(f.symptom)} → <em>${esc(f.avoid_pattern)}</em></div>`).join('');
  const facts = (b.facts||[]).slice(0,5).map(f => `<div><span class="pill ${f.status==='Stale'?'err-pill':'ok-pill'}">${esc(f.status)}</span>${esc(f.fact_text)}</div>`).join('');
  document.getElementById('busBody').innerHTML = (leases + frics + facts) || 'No active leases, frictions, or facts recorded yet.';
}
function renderDepSvg(graph){
  curGraph = graph;
  const svg = document.getElementById('depGraph');
  const hubs = ((graph && graph.hubs) || []).slice(0, 12);
  if(!hubs.length){
    svg.innerHTML = '<text x="350" y="125" fill="#8b9bb4" font-size="12" text-anchor="middle">No dependency edges indexed for this project yet.</text>';
    return;
  }
  const cx = 350, cy = 125;
  const pos = new Map();
  hubs.forEach((h, i) => {
    const a = (i / hubs.length) * Math.PI * 2 - Math.PI / 2;
    const rx = i === 0 ? 0 : (190 + (i % 2) * 65);
    const ry = i === 0 ? 0 : (72 + (i % 2) * 26);
    pos.set(h.object.path, { x: cx + Math.cos(a)*rx, y: cy + Math.sin(a)*ry, hub: h });
  });
  let edgesHtml = '';
  hubs.forEach(h => {
    const p1 = pos.get(h.object.path);
    (h.outgoing||[]).forEach(ch => {
      const p2 = pos.get(ch.object.path);
      if(p1 && p2) edgesHtml += `<line x1="${p1.x}" y1="${p1.y}" x2="${p2.x}" y2="${p2.y}" stroke="#38bdf8" stroke-opacity="0.38" stroke-width="1.4"/>`;
    });
    (h.incoming||[]).forEach(ch => {
      const p2 = pos.get(ch.object.path);
      if(p1 && p2) edgesHtml += `<line x1="${p2.x}" y1="${p2.y}" x2="${p1.x}" y2="${p1.y}" stroke="#f43f5e" stroke-opacity="0.32" stroke-width="1.2"/>`;
    });
  });
  let nodesHtml = '';
  pos.forEach((v, path) => {
    const deg = (v.hub.incoming_count||0) + (v.hub.outgoing_count||0);
    const r = Math.min(16, 6 + Math.sqrt(deg + 1) * 2.2);
    const col = v.hub.incoming_count > v.hub.outgoing_count ? '#f59e0b' : '#38bdf8';
    const short = path.split(/[\\/]/).slice(-2).join('/');
    const safePath = path.replace(/\\/g, '/').replace(/'/g, "\\'");
    nodesHtml += `<g style="cursor:pointer" onclick="zoomFile('${safePath}')"><circle cx="${v.x}" cy="${v.y}" r="${r}" fill="${col}" fill-opacity="0.88" stroke="#090d16" stroke-width="1.5"/><text x="${v.x}" y="${v.y+r+11}" fill="#e2e8f0" font-size="10.5" text-anchor="middle">${esc(short)}</text></g>`;
  });
  svg.innerHTML = edgesHtml + nodesHtml;
}
async function zoomProj(name){
  curProj = name;
  document.getElementById('projTitle').textContent = name;
  const [d, g, gd] = await Promise.all([
    api('/api/project?name='+encodeURIComponent(name)),
    api('/api/graph?project='+encodeURIComponent(name)),
    api('/api/guard?project='+encodeURIComponent(name)),
    loadBus(name)
  ]);
  renderDepSvg(g.graph);
  const gb = document.getElementById('guardBadge');
  if(!gd.configured){ gb.className='pill info-pill'; gb.textContent='Guard: unconfigured'; }
  else if(gd.passed){ gb.className='pill ok-pill'; gb.textContent=`Guard: ${gd.rules_checked} rules PASS`; }
  else { gb.className='pill err-pill'; gb.textContent=`Guard: ${(gd.violations||[]).length} violations`; }

  document.getElementById('guardOut').innerHTML = gd.configured
    ? `<strong>vos.rules.toml:</strong> ${gd.rules_checked} rules checked · ${gd.passed?'0 violations':(gd.violations.length+' violations')}`
    : 'No <code>vos.rules.toml</code> found at project root (all architectural checks nominal).';
  document.getElementById('repomapOut').textContent =
    (g.repomap && g.repomap.rendered_markdown) || JSON.stringify(g.repomap, null, 2);

  const hubs = (d.hubs||[]).slice(0,8).map(h=>{
    const sp = h.path.replace(/\\/g,'/').replace(/'/g,"\\'");
    return `<a onclick="zoomFile('${sp}')">${esc(h.path)} (in:${h.incoming_count} / out:${h.outgoing_count})</a>`;
  }).join('');
  document.getElementById('projBody').innerHTML = `
    <div class="muted">Health: ${esc(d.status.health)} | Docs: ${esc(d.status.documentation_health)} | Sessions: ${d.stats.completed_sessions} | Mean quality: ${(d.stats.avg_recovery_quality||0).toFixed(2)}</div>
    <div style="margin-top:8px"><strong>Top Dependency Hubs</strong><div class="list">${hubs||'<span class="muted">none</span>'}</div></div>`;
}
async function zoomFile(path){
  if(!curProj) return;
  const d = await api(`/api/file?project=${encodeURIComponent(curProj)}&target=${encodeURIComponent(path)}`);
  const syms = ((d.slice&&d.slice.symbols)||[]).map(s=>`  ${s.kind} ${s.name} [L${s.start_line}-${s.end_line}]`).join('\n');
  const co = ((d.archaeology&&d.archaeology.co_change_partners)||[]).map(c=>`${c.path} (${c.co_commits}x)`).join(', ');
  const callers = ((d.preflight&&d.preflight.symbol_callers)||[]).slice(0,12).map(c=>`  ${c.from_path}:${c.call_line} (${c.from_symbol||'<module>'} -> ${c.callee_symbol})`).join('\n');
  const tests = ((d.preflight&&d.preflight.affected_tests)||[]).slice(0,8).map(t=>`${t.path} (d=${t.distance})`).join(', ');
  document.getElementById('fileOut').textContent =
    `FILE: ${d.slice.path} (${d.slice.total_lines} lines)\nAFFECTED TESTS: ${tests||'none'}\nCO-CHANGE: ${co||'none'}\n\nAST CALLERS:\n${callers||'  none'}\n\nSYMBOLS:\n${syms||'  none'}\n\nSLICE:\n${d.slice.content||''}`;
}
async function runPack(){
  if(!curProj) return;
  const g = document.getElementById('packGoal').value || 'architecture overview';
  const b = document.getElementById('packBudget').value || '2000';
  const p = await api(`/api/pack?project=${encodeURIComponent(curProj)}&goal=${encodeURIComponent(g)}&budget=${b}`);
  document.getElementById('packMeta').textContent =
    `Used ${p.used_tokens}/${p.token_budget} tokens · KV-Cache Stable Prefix: ${p.cache_stable_tokens||0} tok · Volatile Suffix: ${p.volatile_tokens||0} tok`;
  document.getElementById('packOut').textContent = p.rendered_markdown || JSON.stringify(p, null, 2);
}
async function sessionAct(kind){
  if(!curProj) return;
  await api(`/api/session/${kind}?project=${encodeURIComponent(curProj)}`, {method:'POST'});
  await zoomProj(curProj); await loadPortfolio();
}
loadPortfolio();
</script>
</body>
</html>"####;

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use vos_core::ObjectKind;
    use vos_store::UpsertObjectInput;

    #[test]
    fn ui_http_routes_render_html_and_interactive_zoom_json() {
        let tmp = TempDir::new().unwrap();
        let root = vos_core::util::canonicalize_path(tmp.path()).unwrap();
        let file = std::path::Path::new(&root).join("src/app.rs");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "pub fn boot() {}\n").unwrap();

        let mut store = Store::open_in_memory().unwrap();
        let proj = store
            .create_project("hudproj", Some(std::path::Path::new(&root)), None)
            .unwrap();
        let mut batch = store.begin_index_batch().unwrap();
        batch
            .upsert_object(UpsertObjectInput {
                project_id: Some(proj.id),
                path: file.to_string_lossy().into_owned(),
                kind: ObjectKind::Code,
                title: "app.rs".into(),
                summary: None,
                content_hash: "u1".into(),
                size_bytes: 17,
                modified_at: 100,
                is_noise: false,
                chunks: vec!["pub fn boot() {}".into()],
            })
            .unwrap();
        batch.commit().unwrap();

        let (s0, ct0, html) = dispatch_ui_request(&mut store, "GET", "/");
        assert_eq!(s0, 200);
        assert!(ct0.starts_with("text/html"));
        assert!(html.contains("VOS Constellation HUD 2.0"));

        let (s1, _, port_json) = dispatch_ui_request(&mut store, "GET", "/api/portfolio");
        assert_eq!(s1, 200);
        let port: serde_json::Value = serde_json::from_str(&port_json).unwrap();
        assert_eq!(port["projects"][0]["project_name"], "hudproj");

        let (s2, _, proj_json) =
            dispatch_ui_request(&mut store, "GET", "/api/project?name=hudproj");
        assert_eq!(s2, 200);
        let pz: serde_json::Value = serde_json::from_str(&proj_json).unwrap();
        assert_eq!(pz["status"]["project"]["name"], "hudproj");

        let (sg, _, graph_json) =
            dispatch_ui_request(&mut store, "GET", "/api/graph?project=hudproj");
        assert_eq!(sg, 200);
        let gz: serde_json::Value = serde_json::from_str(&graph_json).unwrap();
        assert_eq!(gz["repomap"]["project_name"], "hudproj");

        let (sb, _, bus_json) =
            dispatch_ui_request(&mut store, "GET", "/api/bus?project=hudproj");
        assert_eq!(sb, 200);
        let bz: serde_json::Value = serde_json::from_str(&bus_json).unwrap();
        assert!(bz["facts"].is_array());
        assert!(bz["roi"]["total_calls"].as_u64().unwrap() >= 1);

        let (sguard, _, guard_json) =
            dispatch_ui_request(&mut store, "GET", "/api/guard?project=hudproj");
        assert_eq!(sguard, 200);
        let gdz: serde_json::Value = serde_json::from_str(&guard_json).unwrap();
        assert_eq!(gdz["passed"], true);

        let (s3, _, file_json) = dispatch_ui_request(
            &mut store,
            "GET",
            "/api/file?project=hudproj&target=src/app.rs",
        );
        assert_eq!(s3, 200);
        let fz: serde_json::Value = serde_json::from_str(&file_json).unwrap();
        assert!(fz["slice"]["content"].as_str().unwrap().contains("boot"));
    }
}