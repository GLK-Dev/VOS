(function () {
  const SIM_DATA = {
    pack: {
      cmd: 'vos pack vos "streamable http mcp transport" --budget 1400',
      out: `Context Pack \`vos\` | 812/1400 tokens (58.0%) | KV-Stable: 594t | Volatile: 218t

## Architectural RepoMap (PageRank) [310t]
- crates/vos-mcp/src/lib.rs (rank 0.142) — pub fn serve_stdio_with_profile, pub fn handle_request_with_profile
- crates/vos-mcp/src/http.rs (rank 0.118) — pub struct HttpMcpOptions, pub fn serve_http, pub fn dispatch_http_mcp_frame

## Verified Facts & Friction Warnings [84t]
[Active] (crates/vos-store/src/packer.rs) Prefix before VOS_CACHE_BOUNDARY is deterministically sorted for LLM KV-cache hits
[Friction] Avoid spawning parallel writers against live ~/.vos/vos.db during benchmarks

<!-- VOS_CACHE_BOUNDARY -->

## Volatile Workspace Pulse & Symbol Slice [218t]
Git: branch \`main\` (v3.0.0 clean)
// crates/vos-mcp/src/http.rs:28..52 (pub fn serve_http(store: &mut Store, opts: HttpMcpOptions<'_>))`
    },
    repomap: {
      cmd: 'vos repomap vos --focus "ast callers" --budget 1200',
      out: `# VOS Personalized PageRank RepoMap: \`vos\` (842/1200 tokens, 78 nodes)
1. crates/vos-indexer/src/ast.rs          [score: 0.164 | in:4 out:3]
   fn extract_ast_artifacts, fn chunk_syntax_aware, struct AstExtraction
2. crates/vos-store/src/calls.rs          [score: 0.139 | in:5 out:2]
   pub fn find_symbol_callers, pub fn import_scip_json
3. crates/vos-store/src/guard.rs          [score: 0.112 | in:4 out:5]
   pub fn check_guard_rules, pub fn preflight`
    },
    callers: {
      cmd: 'vos callers dispatch_http_mcp_frame --project vos',
      out: `Symbol Callers for \`dispatch_http_mcp_frame\` (project: vos):
  1. crates/vos-mcp/src/http.rs:105   in fn handle_http_connection  [call, conf 0.95]
  2. crates/vos-mcp/src/http.rs:268   in fn streamable_http_handles_auth_notifications_batches_and_core_profile [call, conf 0.95]`
    },
    preflight: {
      cmd: 'vos preflight vos crates/vos-store/src/guard.rs',
      out: `Preflight for vos (targets: crates/vos-store/src/guard.rs):
  Blast: 2 direct dependent(s), 28 transitive dependent(s)
    <- crates/vos-store/src/lib.rs
    <- apps/vos-cli/src/ui.rs
  AST Symbol Callers: 4
    <- apps/vos-cli/src/main.rs:1380 (execute_cli -> check_guard_rules)
    <- crates/vos-mcp/src/tools.rs:912 (call_tool -> preflight)
  Affected tests: 3
    - [d2] apps/vos-cli/tests/cli_e2e.rs
    - [d2] crates/vos-store/tests/lifecycle_edge_cases.rs
    - [d2] scripts/test_24_sessions.ps1`
    },
    guard: {
      cmd: 'vos guard vos --strict',
      out: `PASS: vos (3 rule(s) checked via vos.rules.toml, 0 violations)
  ✓ cli-no-sqlite                    (apps/vos-cli -> forbid rusqlite, store/batch.rs)
  ✓ core-stays-pure                  (crates/vos-core -> forbid vos_store, vos_indexer)
  ✓ store-independent-of-indexer-mcp (crates/vos-store -> forbid vos_indexer, vos_mcp)`
    },
    roi: {
      cmd: 'vos roi --project vos',
      out: `VOS Token ROI Telemetry (project: vos)
  Calls recorded:   42
  Baseline tokens:  618,400 (raw full-file dumps avoided)
  Emitted tokens:    48,920 (budgeted packs, slices & repomaps)
  Tokens saved:     569,480 (92.1% reduction | avg latency: 14.2 ms)`
    },
    ui: {
      cmd: 'vos ui --once',
      out: `VOS CONSTELLATION HUD 2.0 | 14 projects | 3751 objects | 19 dirty files | 0 stale facts
Calibration: 58 scored session(s), avg_quality=4.84/5.0
--------------------------------------------------------------------------------------------
* backend-core   | Medium |  612 objs | dirty: 4 (main)   | stale:0 leases:1 | areas: sdk, runtime
* ml-inference   | Medium |  184 objs | dirty: 3 (main)   | stale:0 leases:0 | areas: src/compute
* vos            | Easy   |   96 objs | dirty: 0 (main)   | stale:0 leases:0 | areas: crates/vos-mcp`
    }
  };

  const RULE_PRESETS = {
    cli: {
      id: 'cli-no-direct-sqlite',
      from: 'apps/vos-cli/**',
      forbid: 'rusqlite, crates/vos-store/src/batch.rs',
      reason: 'CLI layer only parses arguments and formats output; keep SQL inside vos-store.'
    },
    core: {
      id: 'core-domain-stays-pure',
      from: 'crates/vos-core/**',
      forbid: 'vos_store, vos_indexer, vos_mcp, rusqlite',
      reason: 'Domain models must remain 100% storage- and transport-agnostic.'
    },
    ui: {
      id: 'frontend-no-backend-db',
      from: 'src/ui/**',
      forbid: 'src/db/**, prisma, sqlx',
      reason: 'UI components must call service interfaces rather than database drivers.'
    }
  };

  function getLang() {
    const saved = localStorage.getItem('vos_lang');
    return saved === 'ru' ? 'ru' : 'en';
  }

  function applyLang(lang) {
    localStorage.setItem('vos_lang', lang);
    document.documentElement.lang = lang;
    const dict = (window.VOS_I18N && window.VOS_I18N[lang]) || {};
    document.querySelectorAll('[data-i18n]').forEach((el) => {
      const k = el.getAttribute('data-i18n');
      if (dict[k]) el.textContent = dict[k];
    });
    document.querySelectorAll('[data-en][data-ru]').forEach((el) => {
      el.textContent = lang === 'ru' ? el.getAttribute('data-ru') : el.getAttribute('data-en');
    });
    document.querySelectorAll('.lang-toggle button').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-lang') === lang);
    });
    if (typeof window.onVosLangChange === 'function') {
      window.onVosLangChange(lang);
    }
  }

  function initLangToggle() {
    document.querySelectorAll('.lang-toggle button').forEach((btn) => {
      btn.addEventListener('click', () => applyLang(btn.getAttribute('data-lang')));
    });
    applyLang(getLang());
  }

  function initSimulator() {
    const tabs = document.querySelectorAll('.sim-tab');
    const cmdEl = document.getElementById('simCmd');
    const outEl = document.getElementById('simOut');
    if (!tabs.length || !cmdEl || !outEl) return;

    function select(key) {
      const entry = SIM_DATA[key] || SIM_DATA.pack;
      tabs.forEach((t) => t.classList.toggle('active', t.getAttribute('data-sim') === key));
      cmdEl.textContent = '$ ' + entry.cmd;
      outEl.textContent = entry.out;
    }

    tabs.forEach((t) => t.addEventListener('click', () => select(t.getAttribute('data-sim'))));
    select('pack');
  }

  function initCalculator() {
    const turnsEl = document.getElementById('calcTurns');
    const rawEl = document.getElementById('calcRaw');
    const budEl = document.getElementById('calcBudget');
    if (!turnsEl || !rawEl || !budEl) return;

    function update() {
      const turns = Number(turnsEl.value) || 60;
      const raw = Number(rawEl.value) || 28000;
      const budget = Number(budEl.value) || 2000;
      document.getElementById('calcTurnsVal').textContent = String(turns);
      document.getElementById('calcRawVal').textContent = raw.toLocaleString();
      document.getElementById('calcBudgetVal').textContent = budget.toLocaleString();

      // 76% of vos pack is deterministic prefix-stable (cached at 90% discount on frontier APIs)
      const stableShare = 0.76;
      const effectiveBillable = Math.round(budget * (1 - stableShare * 0.9));
      const savedPerTurn = Math.max(0, raw - effectiveBillable);
      const savedDaily = savedPerTurn * turns;
      const monthlyUsd = ((savedDaily * 22) / 1_000_000) * 3.0;

      document.getElementById('calcSavedDay').textContent =
        (savedDaily / 1_000_000 >= 1)
          ? (savedDaily / 1_000_000).toFixed(2) + 'M'
          : Math.round(savedDaily / 1000) + 'K';
      document.getElementById('calcPrefixPct').textContent = Math.round(stableShare * 100) + '%';
      document.getElementById('calcUsdMonth').textContent = '$' + monthlyUsd.toFixed(0);
    }

    [turnsEl, rawEl, budEl].forEach((el) => el.addEventListener('input', update));
    update();
  }

  function initRuleBuilder() {
    const idEl = document.getElementById('ruleId');
    const fromEl = document.getElementById('ruleFrom');
    const forbidEl = document.getElementById('ruleForbid');
    const reasonEl = document.getElementById('ruleReason');
    const outEl = document.getElementById('ruleTomlOut');
    if (!idEl || !fromEl || !forbidEl || !reasonEl || !outEl) return;

    function render() {
      const id = (idEl.value || 'layer-boundary').trim();
      const from = (fromEl.value || 'apps/vos-cli/**').trim();
      const items = (forbidEl.value || 'rusqlite')
        .split(',')
        .map((s) => s.trim())
        .filter(Boolean)
        .map((s) => `"${s.replace(/"/g, '\\"')}"`)
        .join(', ');
      const reason = (reasonEl.value || 'Keep layers decoupled.').trim().replace(/"/g, '\\"');
      outEl.textContent =
        `# vos.rules.toml — enforced via \`vos guard <project> --strict\`\n` +
        `[[rules]]\n` +
        `id = "${id}"\n` +
        `from = "${from}"\n` +
        `forbid = [${items}]\n` +
        `reason = "${reason}"`;
    }

    document.querySelectorAll('[data-rule-preset]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const p = RULE_PRESETS[btn.getAttribute('data-rule-preset')];
        if (!p) return;
        idEl.value = p.id;
        fromEl.value = p.from;
        forbidEl.value = p.forbid;
        reasonEl.value = p.reason;
        render();
      });
    });

    [idEl, fromEl, forbidEl, reasonEl].forEach((el) => el.addEventListener('input', render));
    render();
  }

  window.copyText = function (btn, text) {
    if (!navigator.clipboard) return;
    navigator.clipboard.writeText(text).then(() => {
      const prev = btn.textContent;
      btn.textContent = getLang() === 'ru' ? 'Скопировано' : 'Copied!';
      setTimeout(() => { btn.textContent = prev; }, 1400);
    });
  };

  window.getVosLang = getLang;
  document.addEventListener('DOMContentLoaded', () => {
    initLangToggle();
    initSimulator();
    initCalculator();
    initRuleBuilder();
  });
})();