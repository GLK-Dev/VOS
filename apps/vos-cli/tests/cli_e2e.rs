use std::fs;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

fn run_vos(db: &Path, args: &[&str]) -> (bool, String, String) {
    let bin = env!("CARGO_BIN_EXE_vos");
    let out = Command::new(bin)
        .arg("--db")
        .arg(db)
        .args(args)
        .output()
        .expect("execute vos binary");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn assert_vos_ok(db: &Path, args: &[&str]) -> String {
    let (ok, stdout, stderr) = run_vos(db, args);
    assert!(
        ok,
        "vos {:?} failed.\nstdout:\n{stdout}\nstderr:\n{stderr}",
        args
    );
    stdout
}

#[test]
fn cli_full_v1_workflow_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("alpha");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::create_dir_all(proj.join("docs")).unwrap();
    fs::create_dir_all(proj.join("config")).unwrap();

    fs::write(
        proj.join("README.md"),
        "# Alpha\nAlpha is a deterministic project memory engine.",
    )
    .unwrap();
    fs::write(
        proj.join("docs/ROADMAP.md"),
        "# Roadmap\n- [ ] Build scheduler fairness tests\nOPEN QUESTION: keep WAL?",
    )
    .unwrap();
    fs::write(
        proj.join("src/scheduler.rs"),
        "pub fn schedule_task() {\n    // fair queue scheduler\n}\n",
    )
    .unwrap();
    fs::write(
        proj.join("config/concepts.yaml"),
        "event log:\n  - scheduler\n",
    )
    .unwrap();

    let created = assert_vos_ok(
        &db,
        &[
            "project",
            "create",
            "alpha",
            proj.to_str().unwrap(),
            "--description",
            "Alpha workspace",
        ],
    );
    assert!(created.contains("Created project 'alpha'"));

    let indexed = assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "alpha"],
    );
    assert!(indexed.contains("Scanned:   4"));
    assert!(indexed.contains("added: 4"));

    // Repeat index must be 100% unchanged.
    let reindexed = assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "alpha"],
    );
    assert!(reindexed.contains("Unchanged: 4"));

    let list = assert_vos_ok(&db, &["project", "list"]);
    assert!(list.contains("alpha"));

    let search = assert_vos_ok(&db, &["search", "scheduler", "--explain"]);
    assert!(search.contains("scheduler.rs"));
    assert!(search.contains("signals:"));

    let tag_out = assert_vos_ok(&db, &["tag", "scheduler.rs", "kernel", "core"]);
    assert!(tag_out.contains("Tagged 'scheduler.rs'"));

    let show_out = assert_vos_ok(&db, &["show", "scheduler.rs"]);
    assert!(show_out.contains("kernel (manual)"));

    let why_out = assert_vos_ok(&db, &["why", "scheduler.rs"]);
    assert!(why_out.contains("Why it matters:"));

    let rel_out = assert_vos_ok(&db, &["related", "scheduler"]);
    assert!(rel_out.contains("scheduler.rs"));

    let resume_out = assert_vos_ok(&db, &["resume", "alpha"]);
    assert!(resume_out.contains("Suggested starting points:"));

    let start_out = assert_vos_ok(&db, &["start", "alpha"]);
    assert!(start_out.contains("Open questions:"));
    assert!(start_out.contains("keep WAL?"));

    let cont_out = assert_vos_ok(&db, &["continue", "alpha"]);
    assert!(cont_out.contains("Continue from:"));

    let ctx_out = assert_vos_ok(&db, &["context", "alpha"]);
    assert!(ctx_out.contains("Important recent files:"));

    let act_out = assert_vos_ok(&db, &["activity", "alpha", "--days", "7"]);
    assert!(act_out.contains("added"));

    let tl_out = assert_vos_ok(&db, &["timeline", "alpha"]);
    assert!(tl_out.contains("scheduler.rs"));

    let status_out = assert_vos_ok(&db, &["status", "alpha"]);
    assert!(status_out.contains("Health: Active"));
    assert!(status_out.contains("Pending work:"));

    let explain_out = assert_vos_ok(&db, &["explain", "project memory", "--project", "alpha"]);
    assert!(explain_out.contains("Files contributing:"));

    let evo_out = assert_vos_ok(&db, &["evolution", "alpha", "--since", "30d"]);
    assert!(evo_out.contains("Evolution: alpha"));

    let drift_out = assert_vos_ok(&db, &["drift", "alpha"]);
    assert!(drift_out.contains("roadmap drift"));

    let cs_out = assert_vos_ok(&db, &["changed-since", "7d", "alpha"]);
    assert!(cs_out.contains("Added (4):"));

    // Run YAML benchmark & save history
    let bench_yaml = tmp.path().join("bench.yaml");
    fs::write(
        &bench_yaml,
        "- query: scheduler\n  expected_top1:\n    - src/scheduler.rs\n",
    )
    .unwrap();
    let bench_out = assert_vos_ok(
        &db,
        &[
            "benchmark",
            "search",
            "--config",
            bench_yaml.to_str().unwrap(),
            "--save",
        ],
    );
    assert!(bench_out.contains("Top-1: 1/1 (100.0%)"));

    let hist_out = assert_vos_ok(&db, &["benchmark", "history"]);
    assert!(hist_out.contains("bench.yaml"));
}

#[test]
fn cli_handles_soft_delete_and_restore_idempotently() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("repo");
    fs::create_dir_all(&proj).unwrap();
    let note = proj.join("notes.md");
    fs::write(&note, "# Notes\nunique_token_alpha\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "repo", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "repo"]);
    assert!(assert_vos_ok(&db, &["search", "unique_token_alpha"]).contains("notes.md"));

    // Delete file and re-index -> hidden from search.
    fs::remove_file(&note).unwrap();
    let del_idx = assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "repo"]);
    assert!(del_idx.contains("Deleted:   1"));
    assert!(assert_vos_ok(&db, &["search", "unique_token_alpha"]).contains("No matches found"));

    // Recreate file and re-index -> restored and searchable again.
    fs::write(&note, "# Notes\nunique_token_alpha restored\n").unwrap();
    let rest_idx = assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "repo"]);
    assert!(rest_idx.contains("restored: 1"));
    assert!(assert_vos_ok(&db, &["search", "unique_token_alpha"]).contains("notes.md"));
    assert!(assert_vos_ok(&db, &["timeline", "repo"]).contains("restored:"));
}

#[test]
fn cli_disambiguates_shared_filenames_by_project_flag() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("README.md"), "# A").unwrap();
    fs::write(b.join("README.md"), "# B").unwrap();

    assert_vos_ok(&db, &["project", "create", "a", a.to_str().unwrap()]);
    assert_vos_ok(&db, &["project", "create", "b", b.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", a.to_str().unwrap(), "--project", "a"]);
    assert_vos_ok(&db, &["index", b.to_str().unwrap(), "--project", "b"]);

    let (ok, _, stderr) = run_vos(&db, &["why", "README.md"]);
    assert!(!ok);
    assert!(stderr.contains("ambiguous object"));

    let scoped = assert_vos_ok(&db, &["why", "README.md", "--project", "a"]);
    assert!(scoped.contains("Project:\n  a"));
}

#[test]
fn cli_builds_and_queries_dependency_graph() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("engine");
    fs::create_dir_all(proj.join("src/transformer")).unwrap();
    fs::create_dir_all(proj.join("docs")).unwrap();

    fs::write(
        proj.join("README.md"),
        "# Engine\nSee [Design](docs/DESIGN.md).\n",
    )
    .unwrap();
    fs::write(
        proj.join("docs/DESIGN.md"),
        "# Design\nDetails for `kv_cache.rs`.\n",
    )
    .unwrap();
    fs::write(proj.join("src/lib.rs"), "pub mod transformer;\n").unwrap();
    fs::write(
        proj.join("src/transformer/mod.rs"),
        "pub mod kv_cache;\npub mod attention;\n",
    )
    .unwrap();
    fs::write(proj.join("src/transformer/kv_cache.rs"), "pub struct Kv;\n").unwrap();
    fs::write(
        proj.join("src/transformer/attention.rs"),
        "use super::kv_cache;\n",
    )
    .unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "engine", proj.to_str().unwrap()],
    );
    let idx_out = assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "engine"],
    );
    assert!(idx_out.contains("Relations:"));

    let graph_out = assert_vos_ok(&db, &["graph", "engine"]);
    assert!(graph_out.contains("Graph: engine"));
    assert!(graph_out.contains("transformer"));

    let focused = assert_vos_ok(
        &db,
        &[
            "graph",
            "engine",
            "--target",
            "transformer/mod.rs",
            "--direction",
            "both",
            "--depth",
            "2",
        ],
    );
    assert!(focused.contains("kv_cache.rs [rust_mod]"));
    assert!(focused.contains("attention.rs [rust_mod]"));
    assert!(focused.contains("lib.rs [rust_mod]"));

    let why_out = assert_vos_ok(&db, &["why", "transformer/mod.rs", "--project", "engine"]);
    assert!(why_out.contains("Dependencies:"));
    assert!(why_out.contains("Referenced by:"));
}

#[test]
fn cli_reports_activity_ownership_and_relation_weighted_coverage() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("insight");
    fs::create_dir_all(proj.join("docs")).unwrap();
    fs::create_dir_all(proj.join("src/core")).unwrap();
    fs::create_dir_all(proj.join("src/net")).unwrap();

    fs::write(
        proj.join("docs/GUIDE.md"),
        "# Guide\nCore entrypoint: [engine.rs](../src/core/engine.rs).\n",
    )
    .unwrap();
    fs::write(proj.join("src/core/engine.rs"), "pub fn run() {}\n").unwrap();
    fs::write(proj.join("src/net/socket.rs"), "pub fn listen() {}\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "insight", proj.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "insight"],
    );

    let own_out = assert_vos_ok(&db, &["ownership", "insight", "--days", "14"]);
    assert!(own_out.contains("Ownership: insight"));
    assert!(own_out.contains("Most Active Areas"));
    assert!(own_out.contains("Recently Active (14d)"));
    assert!(own_out.contains("Most Stable Areas"));

    let cov_out = assert_vos_ok(&db, &["coverage", "insight"]);
    assert!(cov_out.contains("Code Files: 2"));
    assert!(cov_out.contains("Docs Files: 1"));
    assert!(cov_out.contains("Coverage:   50.0%"));
    assert!(cov_out.contains("Well Covered"));
    assert!(cov_out.contains("src/core"));
    assert!(cov_out.contains("Underdocumented"));
    assert!(cov_out.contains("src/net"));
}

#[test]
fn cli_continue_status_and_drift_surface_insight_layer_signals() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("hubrepo");
    fs::create_dir_all(proj.join("src/engine")).unwrap();

    fs::write(proj.join("README.md"), "# HubRepo\nOverview doc.\n").unwrap();
    fs::write(
        proj.join("src/engine/mod.rs"),
        "pub mod a;\npub mod b;\npub mod c;\n",
    )
    .unwrap();
    fs::write(proj.join("src/engine/a.rs"), "pub fn a() {}\n").unwrap();
    fs::write(proj.join("src/engine/b.rs"), "pub fn b() {}\n").unwrap();
    fs::write(proj.join("src/engine/c.rs"), "pub fn c() {}\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "hubrepo", proj.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "hubrepo"],
    );

    let cont_out = assert_vos_ok(&db, &["continue", "hubrepo"]);
    assert!(cont_out.contains("Hub node (3 relations)"));
    assert!(cont_out.contains("Ownership hotspots"));
    assert!(cont_out.contains("Coverage warnings"));
    assert!(cont_out.contains("Dependency hubs"));

    let status_out = assert_vos_ok(&db, &["status", "hubrepo"]);
    assert!(status_out.contains("Critical Risks:"));
    assert!(status_out.contains("Documentation Health:"));
    assert!(status_out.contains("high activity + low coverage"));

    let drift_out = assert_vos_ok(&db, &["drift", "hubrepo"]);
    assert!(drift_out.contains("[structural risk drift]"));
    assert!(drift_out.contains("src/engine"));
}

#[test]
fn cli_promotes_high_risk_hub_with_open_todos_to_critical_risk() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("critrepo");
    fs::create_dir_all(proj.join("src/compute")).unwrap();

    fs::write(proj.join("README.md"), "# CritRepo\nOverview.\n").unwrap();
    fs::write(
        proj.join("src/compute/mod.rs"),
        "// TODO: stabilize batching API\npub mod a;\npub mod b;\npub mod c;\npub mod d;\npub mod e;\npub mod f;\n",
    )
    .unwrap();
    for ch in ['a', 'b', 'c', 'd', 'e', 'f'] {
        fs::write(
            proj.join(format!("src/compute/{ch}.rs")),
            format!("// FIXME: check bounds in {ch}\npub fn fn_{ch}() {{}}\n"),
        )
        .unwrap();
    }

    assert_vos_ok(
        &db,
        &["project", "create", "critrepo", proj.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "critrepo"],
    );

    let status_out = assert_vos_ok(&db, &["status", "critrepo"]);
    assert!(status_out.contains("Critical Risks: 1"));
    assert!(status_out.contains("Critical Areas:"));
    assert!(status_out.contains("src/compute"));
    assert!(status_out.contains("TODOs:"));

    let drift_out = assert_vos_ok(&db, &["drift", "critrepo"]);
    assert!(drift_out.contains("[critical risk]"));
    assert!(drift_out.contains("Critical Risk"));
}
#[test]
fn cli_status_experimental_predictor_is_opt_in_and_explainable() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("expproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("README.md"),
        "# ExpProj\nOPEN QUESTION: keep cache?\n",
    )
    .unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn init() {}\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "expproj", proj.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "expproj"],
    );

    // Default `vos status` must stay untouched.
    let baseline = assert_vos_ok(&db, &["status", "expproj"]);
    assert!(!baseline.contains("Experimental Insights:"));
    assert!(!baseline.contains("Recovery Difficulty:"));

    // `--experimental` enables the predictor.
    let exp_out = assert_vos_ok(&db, &["status", "expproj", "--experimental"]);
    assert!(exp_out.contains("Experimental Insights:"));
    assert!(exp_out.contains("Recovery Difficulty:"));
    assert!(exp_out.contains("Factors:"));

    // `VOS_EXPERIMENTAL=1` also enables it cleanly.
    let bin = env!("CARGO_BIN_EXE_vos");
    let env_out = Command::new(bin)
        .env("VOS_EXPERIMENTAL", "1")
        .arg("--db")
        .arg(&db)
        .args(["status", "expproj"])
        .output()
        .expect("execute vos with VOS_EXPERIMENTAL");
    assert!(env_out.status.success());
    let stdout = String::from_utf8_lossy(&env_out.stdout);
    assert!(stdout.contains("Recovery Difficulty:"));

    fs::write(
        proj.join("README.md"),
        "# ExpProj\nSee [lib](src/lib.rs).\n",
    )
    .unwrap();
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "expproj"],
    );

    let graph_exp = assert_vos_ok(&db, &["graph", "expproj", "--experimental"]);
    assert!(graph_exp.contains("Experimental Hub Importance:"));
    assert!(graph_exp.contains("Hub Score:"));

    let cov_exp = assert_vos_ok(&db, &["coverage", "expproj", "--experimental"]);
    assert!(cov_exp.contains("Experimental Documentation Quality:"));
    assert!(cov_exp.contains("Mean Quality Score:"));
}

#[test]
fn cli_snapshot_compare_and_session_tracking_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("mem");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# Mem\n- [ ] Task one\n").unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn base() {}\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "mem", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "mem"]);

    let snap1 = assert_vos_ok(&db, &["snapshot", "mem", "--label", "start"]);
    assert!(snap1.contains("Saved snapshot #1 [start]"));

    let sess_start = assert_vos_ok(&db, &["session", "start", "mem", "--note", "resume work"]);
    assert!(sess_start.contains("Predicted Difficulty:"));

    fs::write(proj.join("src/engine.rs"), "pub fn engine() {}\n").unwrap();
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "mem"]);

    let sess_stop = assert_vos_ok(
        &db,
        &["session", "stop", "mem", "--quality", "5", "--note", "done"],
    );
    assert!(sess_stop.contains("Actual Quality: 5/5"));

    let snap2 = assert_vos_ok(&db, &["snapshot", "mem", "--label", "after"]);
    assert!(snap2.contains("Saved snapshot #2 [after]"));

    let diff_out = assert_vos_ok(&db, &["compare-snapshot", "1", "2"]);
    assert!(diff_out.contains("Active Files:   3 (+1)"));

    let stats_out = assert_vos_ok(&db, &["session", "stats", "mem"]);
    assert!(stats_out.contains("total=1 completed=1 active=0"));
    assert!(stats_out.contains("Mean Recovery Quality: 5.00 / 5.0"));
}

#[test]
fn cli_json_output_and_why_experimental_blast_radius_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("jsonproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("README.md"),
        "# JsonProj\nSee [api](src/api.rs).\n",
    )
    .unwrap();
    fs::write(proj.join("benchmark_output.txt"), "Run 1\nPass\n").unwrap();
    fs::write(proj.join("src/core.rs"), "pub fn core_fn() {}\n").unwrap();
    fs::write(
        proj.join("src/api.rs"),
        "use crate::core;\npub fn call() {}\n",
    )
    .unwrap();
    fs::write(proj.join("src/cli.rs"), "use crate::api;\n").unwrap();

    let proj_json = assert_vos_ok(
        &db,
        &[
            "project",
            "create",
            "jsonproj",
            proj.to_str().unwrap(),
            "--json",
        ],
    );
    let proj_val: serde_json::Value = serde_json::from_str(&proj_json).expect("project json");
    assert_eq!(proj_val["name"], "jsonproj");

    let idx_json = assert_vos_ok(
        &db,
        &[
            "index",
            proj.to_str().unwrap(),
            "--project",
            "jsonproj",
            "--json",
        ],
    );
    let idx_val: serde_json::Value = serde_json::from_str(&idx_json).expect("index json");
    assert_eq!(idx_val["added"], 5);

    // Log/benchmark output files must not be classified as markdown/note docs in DocQualityReport.
    let cov_json = assert_vos_ok(&db, &["coverage", "jsonproj", "--experimental", "--json"]);
    let cov_val: serde_json::Value = serde_json::from_str(&cov_json).expect("coverage json");
    assert_eq!(cov_val["doc_quality"]["total_docs"], 1);

    // Baseline `vos why` omits experimental blast radius; `--experimental` enables it.
    let why_base = assert_vos_ok(&db, &["why", "core.rs", "--project", "jsonproj"]);
    assert!(!why_base.contains("Experimental Blast Radius:"));

    let why_exp = assert_vos_ok(
        &db,
        &["why", "core.rs", "--project", "jsonproj", "--experimental"],
    );
    assert!(why_exp.contains("Experimental Blast Radius:"));
    assert!(why_exp.contains("Dependents: 1 direct / 3 transitive"));

    let why_json = assert_vos_ok(
        &db,
        &[
            "why",
            "core.rs",
            "--project",
            "jsonproj",
            "--experimental",
            "--json",
        ],
    );
    let why_val: serde_json::Value = serde_json::from_str(&why_json).expect("why json");
    assert_eq!(why_val["experimental_impact"]["direct_dependents"], 1);
    assert_eq!(why_val["experimental_impact"]["transitive_dependents"], 3);

    let status_json = assert_vos_ok(&db, &["status", "jsonproj", "--experimental", "--json"]);
    let st_val: serde_json::Value = serde_json::from_str(&status_json).expect("status json");
    assert!(st_val["recovery_prediction"]["difficulty"].is_string());

    let sess_json = assert_vos_ok(&db, &["session", "start", "jsonproj", "--json"]);
    let s_val: serde_json::Value = serde_json::from_str(&sess_json).expect("session json");
    assert_eq!(s_val["project_name"], "jsonproj");

    assert_vos_ok(
        &db,
        &[
            "session",
            "stop",
            "jsonproj",
            "--quality",
            "5",
            "--note",
            "Next: finalize CLI",
        ],
    );

    let cont_base = assert_vos_ok(&db, &["continue", "jsonproj"]);
    assert!(cont_base.contains("Last work session:"));
    assert!(cont_base.contains("Next: finalize CLI"));
    assert!(!cont_base.contains("Experimental Insights:"));

    let cont_exp_json = assert_vos_ok(&db, &["continue", "jsonproj", "--experimental", "--json"]);
    let cont_val: serde_json::Value = serde_json::from_str(&cont_exp_json).expect("continue json");
    assert_eq!(cont_val["last_session"]["stop_note"], "Next: finalize CLI");
    assert!(cont_val["recovery_prediction"]["difficulty"].is_string());
}

#[test]
fn cli_all_index_status_and_live_snapshot_diff_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let p1 = tmp.path().join("alpha");
    let p2 = tmp.path().join("beta");
    fs::create_dir_all(p1.join("src")).unwrap();
    fs::create_dir_all(p2.join("src")).unwrap();
    fs::write(p1.join("README.md"), "# Alpha\n").unwrap();
    fs::write(p1.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
    fs::write(p2.join("src/main.rs"), "fn main() {}\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "alpha", p1.to_str().unwrap()]);
    assert_vos_ok(&db, &["project", "create", "beta", p2.to_str().unwrap()]);

    let idx_all_json = assert_vos_ok(&db, &["index", "--all", "--json"]);
    let idx_val: serde_json::Value = serde_json::from_str(&idx_all_json).expect("index --all json");
    assert_eq!(idx_val["total_added"], 3);

    let st_all_json = assert_vos_ok(&db, &["status", "--all", "--experimental", "--json"]);
    let st_arr: Vec<serde_json::Value> =
        serde_json::from_str(&st_all_json).expect("status --all json");
    assert_eq!(st_arr.len(), 2);
    assert!(st_arr[0]["recovery_prediction"]["difficulty"].is_string());

    assert_vos_ok(&db, &["snapshot", "alpha", "--label", "before"]);
    fs::write(p1.join("README.md"), "# Alpha\n- [ ] Expand alpha\n").unwrap();
    fs::write(p1.join("src/extra.rs"), "pub fn b() {}\n").unwrap();
    assert_vos_ok(&db, &["index", "--all"]);

    let live_diff = assert_vos_ok(&db, &["compare-snapshot", "--project", "alpha", "--live"]);
    assert!(live_diff.contains("-> LIVE (alpha,"));
    assert!(live_diff.contains("Active Files:   3 (+1)"));
    assert!(live_diff.contains("New pending work (1):"));

    let snaps_json = assert_vos_ok(&db, &["snapshots", "alpha", "--json"]);
    let snaps_arr: Vec<serde_json::Value> =
        serde_json::from_str(&snaps_json).expect("snapshots json");
    assert_eq!(snaps_arr.len(), 1);
}

#[test]
fn cli_session_stop_auto_reindexes_disk_edits_unless_no_index_is_set() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("sessproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# SessProj\n").unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn v1() {}\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "sessproj", proj.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "sessproj"],
    );
    std::thread::sleep(std::time::Duration::from_millis(1050));

    assert_vos_ok(
        &db,
        &[
            "session",
            "start",
            "sessproj",
            "--note",
            "auto-refresh test",
        ],
    );
    // Sleep across a 1-second boundary so file mtime and index event strictly follow started_at.
    std::thread::sleep(std::time::Duration::from_millis(1050));
    fs::write(proj.join("src/new_mod.rs"), "pub fn added() {}\n").unwrap();

    let stop_auto = assert_vos_ok(
        &db,
        &["session", "stop", "sessproj", "--quality", "5", "--json"],
    );
    let val_auto: serde_json::Value = serde_json::from_str(&stop_auto).expect("stop auto json");
    assert_eq!(val_auto["files_changed_count"], 1);
    assert_eq!(val_auto["productive_areas"], serde_json::json!(["src"]));

    // With `--no-index`, unindexed disk edits are ignored until next `vos index`.
    std::thread::sleep(std::time::Duration::from_millis(1050));
    assert_vos_ok(&db, &["session", "start", "sessproj", "--no-index"]);
    std::thread::sleep(std::time::Duration::from_millis(1050));
    fs::write(proj.join("src/ignored_mod.rs"), "pub fn later() {}\n").unwrap();

    let stop_no_idx = assert_vos_ok(
        &db,
        &[
            "session",
            "stop",
            "sessproj",
            "--no-index",
            "--quality",
            "4",
            "--json",
        ],
    );
    let val_no_idx: serde_json::Value =
        serde_json::from_str(&stop_no_idx).expect("stop no-index json");
    assert_eq!(val_no_idx["files_changed_count"], 0);
}

#[test]
fn cli_show_tag_and_untag_disambiguate_with_project_flag() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let p1 = tmp.path().join("repo1");
    let p2 = tmp.path().join("repo2");
    fs::create_dir_all(p1.join("src")).unwrap();
    fs::create_dir_all(p2.join("src")).unwrap();
    fs::write(p1.join("src/lib.rs"), "pub fn one() {}\n").unwrap();
    fs::write(p2.join("src/lib.rs"), "pub fn two() {}\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "repo1", p1.to_str().unwrap()]);
    assert_vos_ok(&db, &["project", "create", "repo2", p2.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", "--all"]);

    assert_vos_ok(&db, &["tag", "lib.rs", "--project", "repo1", "core", "api"]);
    let shown = assert_vos_ok(&db, &["show", "lib.rs", "--project", "repo1", "--json"]);
    let shown_val: serde_json::Value = serde_json::from_str(&shown).expect("show json");
    assert_eq!(shown_val["project_name"], "repo1");
    assert_eq!(shown_val["tags"].as_array().unwrap().len(), 2);

    assert_vos_ok(&db, &["untag", "lib.rs", "--project", "repo1", "api"]);
    let after_untag = assert_vos_ok(&db, &["show", "lib.rs", "--project", "repo1", "--json"]);
    let after_val: serde_json::Value =
        serde_json::from_str(&after_untag).expect("show json after untag");
    assert_eq!(after_val["tags"].as_array().unwrap().len(), 1);
    assert_eq!(after_val["tags"][0][0], "core");

    let tags_json = assert_vos_ok(&db, &["tags", "--project", "repo1", "--json"]);
    let tags_arr: Vec<serde_json::Value> = serde_json::from_str(&tags_json).expect("tags json");
    assert_eq!(tags_arr.len(), 1);
    assert_eq!(tags_arr[0]["tag"], "core");

    let by_tag_json = assert_vos_ok(
        &db,
        &["search", "--tag", "core", "--project", "repo1", "--json"],
    );
    let by_tag_arr: Vec<serde_json::Value> =
        serde_json::from_str(&by_tag_json).expect("search --tag json");
    assert_eq!(by_tag_arr.len(), 1);
    assert_eq!(by_tag_arr[0]["title"], "lib.rs");

    let by_q_tag = assert_vos_ok(
        &db,
        &[
            "search",
            "one",
            "--tag",
            "core",
            "--project",
            "repo1",
            "--json",
        ],
    );
    let by_q_arr: Vec<serde_json::Value> =
        serde_json::from_str(&by_q_tag).expect("search query --tag json");
    assert_eq!(by_q_arr.len(), 1);

    let by_kind_code = assert_vos_ok(
        &db,
        &["search", "--kind", "code", "--project", "repo1", "--json"],
    );
    let kind_arr: Vec<serde_json::Value> =
        serde_json::from_str(&by_kind_code).expect("search --kind json");
    assert_eq!(kind_arr.len(), 1);
    assert_eq!(kind_arr[0]["kind"], "Code");

    let by_kind_note = assert_vos_ok(
        &db,
        &[
            "search",
            "one",
            "--kind",
            "note",
            "--project",
            "repo1",
            "--json",
        ],
    );
    assert!(
        serde_json::from_str::<Vec<serde_json::Value>>(&by_kind_note)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn cli_project_remove_purges_objects_fts_snapshots_and_sessions() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let p1 = tmp.path().join("tempproj");
    fs::create_dir_all(p1.join("src")).unwrap();
    fs::write(p1.join("README.md"), "# TempProj unique_marker_xyz\n").unwrap();
    fs::write(p1.join("src/lib.rs"), "pub fn unique_fn_xyz() {}\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "tempproj", p1.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", p1.to_str().unwrap(), "--project", "tempproj"],
    );
    assert_vos_ok(&db, &["snapshot", "tempproj", "--label", "tmp"]);
    assert_vos_ok(&db, &["session", "start", "tempproj"]);
    assert_vos_ok(&db, &["session", "stop", "tempproj", "--quality", "4"]);

    let pre_hits = assert_vos_ok(&db, &["search", "unique_marker_xyz", "--json"]);
    assert_eq!(
        serde_json::from_str::<Vec<serde_json::Value>>(&pre_hits)
            .unwrap()
            .len(),
        1
    );

    let rm_out = assert_vos_ok(&db, &["project", "remove", "tempproj", "--json"]);
    let rm_val: serde_json::Value = serde_json::from_str(&rm_out).expect("remove json");
    assert_eq!(rm_val["project"], "tempproj");
    assert_eq!(rm_val["removed_objects"], 2);

    // Ensure FTS5, snapshots, and sessions have no orphaned entries.
    let post_hits = assert_vos_ok(&db, &["search", "unique_marker_xyz", "--json"]);
    assert!(
        serde_json::from_str::<Vec<serde_json::Value>>(&post_hits)
            .unwrap()
            .is_empty()
    );
    let snaps = assert_vos_ok(&db, &["snapshots", "--json"]);
    assert!(
        serde_json::from_str::<Vec<serde_json::Value>>(&snaps)
            .unwrap()
            .is_empty()
    );
    let sess = assert_vos_ok(&db, &["session", "list", "--json"]);
    assert!(
        serde_json::from_str::<Vec<serde_json::Value>>(&sess)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn cli_doctor_reports_healthy_index_and_missing_root_paths() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("doccli");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# DocCli\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "doccli", proj.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "doccli"],
    );

    let doc_json = assert_vos_ok(&db, &["doctor", "--json"]);
    let doc_val: serde_json::Value = serde_json::from_str(&doc_json).expect("doctor json");
    assert_eq!(doc_val["healthy"], true);
    assert_eq!(doc_val["sqlite_ok"], true);
    assert_eq!(doc_val["objects_count"], 1);
    assert_eq!(doc_val["objects_fts_count"], 1);

    let repair_out = assert_vos_ok(&db, &["doctor", "--repair"]);
    assert!(repair_out.contains("VOS Doctor: HEALTHY"));
    assert!(repair_out.contains("Repair applied:"));
}

#[test]
fn cli_since_supports_hours_weeks_today_and_yesterday() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("sinceproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("src").join("lib.rs"),
        "pub fn tick() -> u32 { 1 }\n",
    )
    .unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "sinceproj", proj.to_str().unwrap()],
    );
    assert_vos_ok(
        &db,
        &["index", proj.to_str().unwrap(), "--project", "sinceproj"],
    );

    for since_arg in ["12h", "2w", "today", "yesterday"] {
        let cs_out = assert_vos_ok(&db, &["changed-since", since_arg, "sinceproj", "--json"]);
        let cs_val: serde_json::Value = serde_json::from_str(&cs_out).expect("changed-since json");
        assert_eq!(cs_val["since_label"], since_arg);
        assert!(!cs_val["added"].as_array().unwrap().is_empty());

        let evo_out = assert_vos_ok(
            &db,
            &["evolution", "sinceproj", "--since", since_arg, "--json"],
        );
        let evo_val: serde_json::Value = serde_json::from_str(&evo_out).expect("evolution json");
        assert_eq!(evo_val["project"]["name"], "sinceproj");
        assert_eq!(evo_val["since_label"], since_arg);
        assert!(evo_val["added_count"].as_u64().unwrap() >= 1);
    }

    let bad_out = run_vos(&db, &["changed-since", "-5d", "sinceproj"]);
    assert!(!bad_out.0);
}

#[test]
fn cli_snapshot_all_captures_all_projects_and_rejects_conflicting_args() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");

    let empty_all = assert_vos_ok(&db, &["snapshot", "--all"]);
    assert!(empty_all.contains("No projects registered."));

    let p_a = tmp.path().join("alpha");
    let p_b = tmp.path().join("beta");
    fs::create_dir_all(p_a.join("src")).unwrap();
    fs::create_dir_all(p_b.join("src")).unwrap();
    fs::write(p_a.join("README.md"), "# Alpha\n").unwrap();
    fs::write(p_b.join("src").join("lib.rs"), "pub fn b() {}\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "alpha", p_a.to_str().unwrap()]);
    assert_vos_ok(&db, &["project", "create", "beta", p_b.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", "--all"]);

    let snap_json = assert_vos_ok(
        &db,
        &["snapshot", "--all", "--label", "pre-break", "--json"],
    );
    let snaps: Vec<serde_json::Value> =
        serde_json::from_str(&snap_json).expect("snapshot all json");
    assert_eq!(snaps.len(), 2);
    assert_eq!(snaps[0]["project_name"], "alpha");
    assert_eq!(snaps[1]["project_name"], "beta");
    assert_eq!(snaps[0]["label"], "pre-break");
    assert_eq!(snaps[1]["label"], "pre-break");

    let listed = assert_vos_ok(&db, &["snapshots", "--json"]);
    let listed_arr: Vec<serde_json::Value> = serde_json::from_str(&listed).expect("snapshots json");
    assert_eq!(listed_arr.len(), 2);

    assert!(!run_vos(&db, &["snapshot"]).0);
    assert!(!run_vos(&db, &["snapshot", "--all", "alpha"]).0);
}

#[test]
fn cli_drift_all_audits_portfolio_and_rejects_conflicting_args() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");

    let empty_out = assert_vos_ok(&db, &["drift", "--all"]);
    assert!(empty_out.contains("No projects registered yet."));

    let clean = tmp.path().join("clean");
    fs::create_dir_all(&clean).unwrap();
    fs::write(clean.join("README.md"), "# Clean\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "clean", clean.to_str().unwrap()],
    );
    assert_vos_ok(&db, &["index", "--all"]);

    let all_out = assert_vos_ok(&db, &["drift", "--all"]);
    assert!(all_out.contains("clean"));
    assert!(all_out.contains("Checked 1 project(s):"));

    let json_out = assert_vos_ok(&db, &["drift", "--all", "--json"]);
    let reports: Vec<serde_json::Value> = serde_json::from_str(&json_out).expect("drift all json");
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0]["project"]["name"], "clean");

    assert!(!run_vos(&db, &["drift"]).0);
    assert!(!run_vos(&db, &["drift", "--all", "clean"]).0);
}

#[test]
fn cli_search_since_filters_recent_and_supports_filter_only_mode() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("recentsearch");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("src").join("cache.rs"),
        "pub fn warm_cache() {}\n",
    )
    .unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "recentsearch", proj.to_str().unwrap()],
    );
    assert_vos_ok(&db, &["index", "--all"]);

    let fts_hits = assert_vos_ok(
        &db,
        &[
            "search",
            "cache",
            "--since",
            "12h",
            "--project",
            "recentsearch",
            "--json",
        ],
    );
    let fts_arr: Vec<serde_json::Value> = serde_json::from_str(&fts_hits).expect("fts since json");
    assert_eq!(fts_arr.len(), 1);
    assert_eq!(fts_arr[0]["title"], "cache.rs");

    let meta_hits = assert_vos_ok(
        &db,
        &[
            "search",
            "--since",
            "today",
            "--project",
            "recentsearch",
            "--json",
        ],
    );
    let meta_arr: Vec<serde_json::Value> =
        serde_json::from_str(&meta_hits).expect("meta since json");
    assert_eq!(meta_arr.len(), 1);

    assert!(!run_vos(&db, &["search", "--since", "invalid-date"]).0);
}

#[test]
fn cli_benchmark_search_thresholds_pass_and_fail_cleanly() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("benchproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("src").join("scheduler.rs"),
        "pub fn tick_scheduler() {}\n",
    )
    .unwrap();

    let cfg = tmp.path().join("suite.yaml");
    fs::write(
        &cfg,
        "- query: scheduler\n  category: Code\n  expected_top5: [src/scheduler.rs]\n",
    )
    .unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "benchproj", proj.to_str().unwrap()],
    );
    assert_vos_ok(&db, &["index", "--all"]);

    let pass_json = assert_vos_ok(
        &db,
        &[
            "benchmark",
            "search",
            "--config",
            cfg.to_str().unwrap(),
            "--min-top5",
            "100",
            "--min-mrr",
            "0.9",
            "--json",
        ],
    );
    let parsed: serde_json::Value = serde_json::from_str(&pass_json).expect("bench json");
    assert_eq!(parsed["top5_passed"], 1);

    let (ok, stdout, stderr) = run_vos(
        &db,
        &[
            "benchmark",
            "search",
            "--config",
            cfg.to_str().unwrap(),
            "--min-mrr",
            "1.1",
            "--json",
        ],
    );
    assert!(!ok);
    assert!(stdout.contains("\"top5_passed\": 1"));
    assert!(stderr.contains("--min-mrr"));
}

#[test]
fn cli_project_update_preserves_sessions_when_moving_and_renaming() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let old_dir = tmp.path().join("old_app");
    let new_dir = tmp.path().join("new_app");
    fs::create_dir_all(&old_dir).unwrap();
    fs::write(old_dir.join("README.md"), "# MovedApp\n").unwrap();

    assert_vos_ok(
        &db,
        &["project", "create", "oldapp", old_dir.to_str().unwrap()],
    );
    assert_vos_ok(&db, &["index", "--all"]);
    assert_vos_ok(&db, &["session", "start", "oldapp"]);
    assert_vos_ok(&db, &["session", "stop", "oldapp", "--quality", "5"]);

    fs::rename(&old_dir, &new_dir).unwrap();
    let doc_pre: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["doctor", "--json"])).unwrap();
    assert_eq!(doc_pre["healthy"], false);

    let updated_json = assert_vos_ok(
        &db,
        &[
            "project",
            "update",
            "oldapp",
            "--rename",
            "newapp",
            "--path",
            new_dir.to_str().unwrap(),
            "--description",
            "Relocated project",
            "--json",
        ],
    );
    let updated: serde_json::Value = serde_json::from_str(&updated_json).unwrap();
    assert_eq!(updated["name"], "newapp");
    assert_eq!(updated["description"], "Relocated project");

    let sessions: Vec<serde_json::Value> = serde_json::from_str(&assert_vos_ok(
        &db,
        &["session", "list", "newapp", "--json"],
    ))
    .unwrap();
    assert_eq!(sessions.len(), 1);

    assert_vos_ok(&db, &["index", "--all"]);
    let doc_post: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["doctor", "--json"])).unwrap();
    assert_eq!(doc_post["healthy"], true);
}

#[test]
fn cli_session_stop_log_appends_recovery_row_and_requires_quality() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("logproj");
    fs::create_dir_all(&proj).unwrap();
    fs::write(proj.join("README.md"), "# Log project\n").unwrap();
    let proj_s = proj.to_str().unwrap();
    assert_vos_ok(&db, &["project", "create", "logproj", proj_s]);
    assert_vos_ok(&db, &["index", proj_s, "--project", "logproj"]);
    assert_vos_ok(&db, &["session", "start", "logproj"]);

    let log = tmp.path().join("log.md");
    fs::write(&log, "| header |").unwrap(); // no trailing newline on purpose
    let log_s = log.to_str().unwrap();

    let (ok, _, _) = run_vos(&db, &["session", "stop", "logproj", "--log", log_s]);
    assert!(!ok, "--log without --quality must be rejected");

    assert_vos_ok(
        &db,
        &[
            "session",
            "stop",
            "logproj",
            "--quality",
            "4",
            "--note",
            "a|b",
            "--log",
            log_s,
            "--first-command",
            "Continue",
        ],
    );
    let content = fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(lines.len(), 2, "row must start on its own line: {content}");
    assert!(
        lines[1].contains("| logproj | - | continue |") || lines[1].contains("| logproj | 0 | continue |"),
        "{}",
        lines[1]
    );
    assert!(lines[1].ends_with("| 4 | - | - | a/b |"), "{}", lines[1]);
}

#[test]
fn cli_start_experimental_includes_recovery_prediction() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("startexp");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# StartExp\nOPEN QUESTION: keep cache?\n").unwrap();
    fs::write(proj.join("src").join("lib.rs"), "pub fn ping() {}\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "startexp", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", "--all"]);

    let plain_out = assert_vos_ok(&db, &["start", "startexp"]);
    assert!(!plain_out.contains("Experimental Insights:"));

    let plain_json: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["start", "startexp", "--json"])).unwrap();
    assert!(plain_json.get("recovery_prediction").is_none());

    let exp_out = assert_vos_ok(&db, &["start", "startexp", "--experimental"]);
    assert!(exp_out.contains("Experimental Insights:"));
    assert!(exp_out.contains("Recovery Difficulty:"));

    let exp_json: serde_json::Value = serde_json::from_str(&assert_vos_ok(
        &db,
        &["start", "startexp", "--experimental", "--json"],
    ))
    .unwrap();
    assert!(exp_json["recovery_prediction"]["difficulty"].is_string());
    assert!(exp_json["recovery_prediction"]["score"].is_number());
}

#[test]
fn cli_json_errors_and_compact_flag_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("cmpproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# Compact\nSee `src/lib.rs` and `src/util.rs`.\n").unwrap();
    fs::write(proj.join("src/util.rs"), "pub fn helper() {}\n").unwrap();
    fs::write(
        proj.join("src/lib.rs"),
        "mod util;\npub fn entry() { util::helper(); }\n",
    )
    .unwrap();

    assert_vos_ok(&db, &["project", "create", "cmpproj", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", "--all"]);

    // Structured JSON error on failure when --json is passed
    let (ok, stdout, stderr) = run_vos(&db, &["status", "missing-proj", "--json", "--compact"]);
    assert!(!ok);
    assert!(stdout.trim().is_empty());
    assert_eq!(stderr.trim().lines().count(), 1);
    let err_json: serde_json::Value = serde_json::from_str(&stderr).unwrap();
    assert!(err_json["error"]
        .as_str()
        .unwrap()
        .contains("project not found"));

    // Standard continue --json omits heavy nested outgoing/incoming hub trees
    let std_cont = assert_vos_ok(&db, &["continue", "cmpproj", "--experimental", "--json"]);
    let std_val: serde_json::Value = serde_json::from_str(&std_cont).unwrap();
    let hubs = std_val["dependency_hubs"].as_array().unwrap();
    assert!(!hubs.is_empty());
    assert!(hubs[0].get("outgoing").is_none());
    assert!(hubs[0].get("incoming").is_none());

    // Compact continue & why emit single-line JSON with relative paths
    let cmp_cont = assert_vos_ok(
        &db,
        &["continue", "cmpproj", "--experimental", "--json", "--compact"],
    );
    assert_eq!(cmp_cont.trim().lines().count(), 1);
    let cmp_val: serde_json::Value = serde_json::from_str(&cmp_cont).unwrap();
    assert_eq!(cmp_val["resume"]["project"], "cmpproj");
    assert!(cmp_cont.len() < std_cont.len());

    let cmp_why = assert_vos_ok(
        &db,
        &[
            "why",
            "src/lib.rs",
            "--project",
            "cmpproj",
            "--experimental",
            "--json",
            "--compact",
        ],
    );
    assert_eq!(cmp_why.trim().lines().count(), 1);
    let why_val: serde_json::Value = serde_json::from_str(&cmp_why).unwrap();
    assert_eq!(why_val["object"]["path"], "src/lib.rs");
    assert!(why_val["outgoing_total"].is_u64());
}

#[test]
fn cli_mcp_command_serves_json_rpc_over_stdio_and_exits_on_eof() {
    use std::io::Write;
    use std::process::Stdio;

    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("mcpproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# MCP Project\n").unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn mcp_ready() {}\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "mcpproj", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", "--all"]);

    let mut child = Command::new(env!("CARGO_BIN_EXE_vos"))
        .arg("--db")
        .arg(&db)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut stdin = child.stdin.take().unwrap();
        let reqs = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vos_continue","arguments":{"project":"mcpproj"}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"vos_search","arguments":{"query":"mcp_ready","project":"mcpproj"}}}"#,
        ]
        .join("\n");
        stdin.write_all(reqs.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
    }

    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "vos mcp failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let responses: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(responses.len(), 4);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "vos");
    assert_eq!(responses[2]["result"]["isError"], false);
    assert_eq!(responses[3]["result"]["isError"], false);
}
#[test]
fn cli_init_and_git_context_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("initgit");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# InitGit\n").unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn ready() {}\n").unwrap();

    // Initialize a real git repository when git is present in PATH
    let git_ok = Command::new("git")
        .args(["init"])
        .current_dir(&proj)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if git_ok {
        let _ = Command::new("git")
            .args(["config", "user.email", "vos@example.com"])
            .current_dir(&proj)
            .output();
        let _ = Command::new("git")
            .args(["config", "user.name", "VOS Test"])
            .current_dir(&proj)
            .output();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(&proj)
            .output();
        let _ = Command::new("git")
            .args(["commit", "-m", "initial commit"])
            .current_dir(&proj)
            .output();
    }

    let init_json = assert_vos_ok(&db, &["init", proj.to_str().unwrap(), "--json"]);
    let init_val: serde_json::Value = serde_json::from_str(&init_json).unwrap();
    assert_eq!(init_val["project_created"], true);
    assert_eq!(init_val["project"]["name"], "initgit");
    assert!(proj.join(".mcp.json").exists());
    assert!(proj.join(".vscode").join("mcp.json").exists());

    // Running init a second time is idempotent
    let init_second = assert_vos_ok(&db, &["init", proj.to_str().unwrap(), "--json"]);
    let second_val: serde_json::Value = serde_json::from_str(&init_second).unwrap();
    assert_eq!(second_val["project_created"], false);
    assert_eq!(second_val["mcp_configs"][0]["status"], "unchanged");

    if git_ok {
        let st_compact = assert_vos_ok(&db, &["status", "initgit", "--json", "--compact"]);
        let st_val: serde_json::Value = serde_json::from_str(&st_compact).unwrap();
        assert_eq!(st_val["git"]["last_commit_subject"], "initial commit");
        assert_eq!(st_val["git"]["is_dirty"], true); // .mcp.json untracked!
        assert!(!st_val["git"]["changed_files"].as_array().unwrap().is_empty());

        let cont_text = assert_vos_ok(&db, &["continue", "initgit"]);
        assert!(cont_text.contains("Git:"));
        assert!(cont_text.contains("initial commit"));
    }
}
#[test]
fn cli_init_agent_all_scaffolds_every_agent_quickly() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("agentproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn ok() {}
").unwrap();

    let started = std::time::Instant::now();
    let out = assert_vos_ok(
        &db,
        &["init", proj.to_str().unwrap(), "--agent", "all", "--json"],
    );
    // Phase E success metric: setting up a new agent takes well under 60 s.
    assert!(started.elapsed().as_secs() < 60);
    let val: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(val["agent_configs"].as_array().map(Vec::len), Some(5));
    for rel in [
        ".cursor/mcp.json",
        ".cursor/rules/vos.mdc",
        ".github/instructions/vos.instructions.md",
        ".codex/config.toml",
        "AGENTS.md",
        "CLAUDE.md",
        ".claude/settings.json",
    ] {
        assert!(proj.join(rel).is_file(), "missing {rel}");
    }

    let (ok, _, stderr) = run_vos(&db, &["init", proj.to_str().unwrap(), "--agent", "emacs"]);
    assert!(!ok);
    assert!(stderr.contains("unknown agent"));
}

#[test]
fn cli_archaeology_symbols_and_slice_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("archproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# ArchProj\n\n## Design\nNote\n").unwrap();
    fs::write(
        proj.join("src/lib.rs"),
        "pub struct Engine {\n    n: usize,\n}\n\nimpl Engine {\n    pub fn run_cycle(&self) -> usize {\n        self.n + 42\n    }\n}\n",
    )
    .unwrap();
    fs::write(proj.join("src/partner.rs"), "pub fn paired() {}\n").unwrap();

    let git_ok = Command::new("git")
        .args(["init"])
        .current_dir(&proj)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if git_ok {
        let _ = Command::new("git")
            .args(["config", "user.email", "vos@example.com"])
            .current_dir(&proj)
            .output();
        let _ = Command::new("git")
            .args(["config", "user.name", "VOS Test"])
            .current_dir(&proj)
            .output();
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(&proj)
            .output();
        let _ = Command::new("git")
            .args(["commit", "-m", "feat: add engine and paired module"])
            .current_dir(&proj)
            .output();
    }

    assert_vos_ok(&db, &["init", proj.to_str().unwrap(), "--no-mcp"]);

    let sym_json = assert_vos_ok(&db, &["symbols", "run_cycle", "--project", "archproj", "--json"]);
    let syms: Vec<serde_json::Value> = serde_json::from_str(&sym_json).unwrap();
    assert_eq!(syms[0]["name"], "run_cycle");
    assert_eq!(syms[0]["start_line"], 6);
    assert_eq!(syms[0]["end_line"], 8);

    let slice_json = assert_vos_ok(
        &db,
        &[
            "slice",
            "src/lib.rs",
            "--project",
            "archproj",
            "--symbol",
            "run_cycle",
            "--json",
        ],
    );
    let slice_val: serde_json::Value = serde_json::from_str(&slice_json).unwrap();
    assert_eq!(slice_val["matched_symbol"], "run_cycle");
    assert!(slice_val["content"].as_str().unwrap().contains("self.n + 42"));
    assert!(!slice_val["content"].as_str().unwrap().contains("pub struct Engine"));

    if git_ok {
        let arch_json = assert_vos_ok(
            &db,
            &["archaeology", "src/lib.rs", "--project", "archproj", "--json"],
        );
        let arch_val: serde_json::Value = serde_json::from_str(&arch_json).unwrap();
        assert_eq!(arch_val["commits"][0]["subject"], "feat: add engine and paired module");
        let partners = arch_val["co_change_partners"].as_array().unwrap();
        assert!(partners.iter().any(|p| p["path"] == "src/partner.rs" && p["has_static_relation"] == false));
    }
}
#[test]
fn cli_cognitive_bus_facts_leases_handoffs_and_recall_work_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("cogproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("README.md"), "# CogProj\n").unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn stable() -> i32 { 1 }\n").unwrap();

    assert_vos_ok(&db, &["init", proj.to_str().unwrap(), "--no-mcp"]);

    let fact_json = assert_vos_ok(
        &db,
        &[
            "fact",
            "add",
            "stable() must keep constant 1",
            "--project",
            "cogproj",
            "--file",
            "src/lib.rs",
            "--author",
            "antigravity",
            "--json",
        ],
    );
    let fact_val: serde_json::Value = serde_json::from_str(&fact_json).unwrap();
    let fact_id = fact_val["id"].as_str().unwrap().to_string();
    assert_eq!(fact_val["status"], "Active");

    // Edit bound file -> reindex -> fact automatically transitions to stale
    fs::write(proj.join("src/lib.rs"), "pub fn stable() -> i32 { 2 }\n").unwrap();
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "cogproj"]);

    assert_vos_ok(&db, &["claim", "cogproj", "src", "--agent", "agent-a", "--note", "fix bug"]);
    let (ok_conflict, _, _) = run_vos(&db, &["claim", "cogproj", "src", "--agent", "agent-b"]);
    assert!(!ok_conflict);

    assert_vos_ok(
        &db,
        &[
            "handoff",
            "cogproj",
            "--from",
            "agent-a",
            "--to",
            "agent-b",
            "--summary",
            "Resolved stack overflow edge case",
            "--next",
            "Verify release",
        ],
    );

    let cont_json = assert_vos_ok(&db, &["continue", "cogproj", "--json", "--compact"]);
    let cont_val: serde_json::Value = serde_json::from_str(&cont_json).unwrap();
    assert_eq!(cont_val["stale_facts_count"], 1);
    assert_eq!(cont_val["latest_handoff"]["from_agent"], "agent-a");
    assert!(cont_val.get("active_leases").is_none()); // released by handoff

    let verify_json = assert_vos_ok(&db, &["fact", "verify", &fact_id, "--json"]);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&verify_json).unwrap()["status"], "Active");

    let recall_json = assert_vos_ok(&db, &["recall", "stack overflow", "--json"]);
    let recall_val: serde_json::Value = serde_json::from_str(&recall_json).unwrap();
    assert_eq!(recall_val["no_relevant_memory"], false);
    let recall_arr = recall_val["hits"].as_array().unwrap();
    assert!(recall_arr.iter().any(|r| r["source"] == "handoff"));

    let miss_json = assert_vos_ok(&db, &["recall", "kubernetes ingress certificate", "--json"]);
    let miss_val: serde_json::Value = serde_json::from_str(&miss_json).unwrap();
    assert_eq!(miss_val["no_relevant_memory"], true);
    assert!(miss_val["hits"].as_array().unwrap().is_empty());
}

#[test]
fn cli_preflight_guard_and_affected_tests_work_end_to_end() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("vos.db");
    let proj = dir.path().join("guardproj");

    let core_src = proj.join("crates/core/src");
    let core_tests = proj.join("crates/core/tests");
    let cli_src = proj.join("apps/cli/src");
    fs::create_dir_all(&core_src).unwrap();
    fs::create_dir_all(&core_tests).unwrap();
    fs::create_dir_all(&cli_src).unwrap();

    fs::write(
        proj.join("crates/core/Cargo.toml"),
        "[package]\nname = \"demo-core\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(core_src.join("lib.rs"), "pub fn greet() -> &'static str { \"hi\" }\n").unwrap();
    fs::write(core_tests.join("basic.rs"), "fn checks_greet() {}\n").unwrap();
    fs::write(cli_src.join("main.rs"), "fn main() {}\n").unwrap();
    fs::write(
        proj.join("vos.rules.toml"),
        "[[rule]]\nname = \"cli-no-sqlite\"\nfrom = \"apps/cli\"\nforbid_import = [\"rusqlite\"]\nreason = \"Keep CLI free of SQLite\"\n",
    )
    .unwrap();

    assert_vos_ok(&db, &["project", "create", "guardproj", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "guardproj"]);
    assert_vos_ok(
        &db,
        &["fact", "add", "greet returns hi", "--project", "guardproj", "--file", "crates/core/src/lib.rs"],
    );
    assert_vos_ok(
        &db,
        &["claim", "guardproj", "crates/core/src", "--agent", "agent-x"],
    );

    let guard_ok = assert_vos_ok(&db, &["guard", "guardproj", "--strict", "--json"]);
    let guard_ok_val: serde_json::Value = serde_json::from_str(&guard_ok).unwrap();
    assert_eq!(guard_ok_val["passed"], true);

    let aff_json = assert_vos_ok(
        &db,
        &["affected-tests", "guardproj", "crates/core/src/lib.rs", "--json"],
    );
    let aff_val: serde_json::Value = serde_json::from_str(&aff_json).unwrap();
    assert_eq!(aff_val["affected_tests"][0]["path"], "crates/core/tests/basic.rs");
    assert!(aff_val["suggested_commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "cargo test -p demo-core --test basic"));

    let pre_json = assert_vos_ok(
        &db,
        &["preflight", "guardproj", "crates/core/src/lib.rs", "--json"],
    );
    let pre_val: serde_json::Value = serde_json::from_str(&pre_json).unwrap();
    assert_eq!(pre_val["anchored_facts"].as_array().unwrap().len(), 1);
    assert_eq!(pre_val["active_leases"].as_array().unwrap().len(), 1);
    assert_eq!(pre_val["affected_tests"].as_array().unwrap().len(), 1);

    // Introduce forbidden import and confirm `vos guard --strict` exits non-zero.
    fs::write(cli_src.join("main.rs"), "use rusqlite::Connection;\nfn main() {}\n").unwrap();
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "guardproj"]);
    let (ok, stdout, _) = run_vos(&db, &["guard", "guardproj", "--strict", "--json"]);
    assert!(!ok);
    let fail_val: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(fail_val["passed"], false);
    assert_eq!(fail_val["violations"][0]["rule"], "cli-no-sqlite");
}


#[test]
fn cli_pack_calibrate_and_ui_once_work_end_to_end() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("vos.db");
    let proj = dir.path().join("packproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("src/engine.rs"),
        "pub fn compile_plan(tokens: usize) -> usize {\n    tokens\n}\n",
    )
    .unwrap();
    fs::write(proj.join("README.md"), "# PackProj\nUses `src/engine.rs`.\n").unwrap();

    assert_vos_ok(&db, &["project", "create", "packproj", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "packproj"]);
    assert_vos_ok(
        &db,
        &["fact", "add", "compile_plan strictly honors budget", "--project", "packproj", "--file", "src/engine.rs"],
    );

    let pack_json = assert_vos_ok(
        &db,
        &["pack", "packproj", "compile_plan budget", "--budget", "1200", "--json"],
    );
    let pack_val: serde_json::Value = serde_json::from_str(&pack_json).unwrap();
    assert!(pack_val["used_tokens"].as_u64().unwrap() <= 1200);
    assert!(pack_val["rendered_markdown"]
        .as_str()
        .unwrap()
        .contains("compile_plan"));

    assert_vos_ok(&db, &["session", "start", "packproj", "--note", "v2 check"]);
    assert_vos_ok(&db, &["session", "stop", "packproj", "--quality", "5", "--note", "fast"]);

    let cal_json = assert_vos_ok(&db, &["calibrate", "packproj", "--json"]);
    let cal_val: serde_json::Value = serde_json::from_str(&cal_json).unwrap();
    assert_eq!(cal_val["total_scored_sessions"], 1);

    let ui_json = assert_vos_ok(&db, &["ui", "--once", "--json"]);
    let ui_val: serde_json::Value = serde_json::from_str(&ui_json).unwrap();
    assert_eq!(ui_val["projects"][0]["project_name"], "packproj");
}


#[test]
fn cli_v21_prefix_stable_pack_roi_hooks_and_mcp_resources_work() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let dir = TempDir::new().unwrap();
    let db = dir.path().join("vos.db");
    let proj = dir.path().join("v21proj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::create_dir_all(proj.join(".git/hooks")).unwrap();
    fs::write(
        proj.join("src/cache.rs"),
        "pub fn kv_prefix(key: &str) -> usize {\n    key.len()\n}\n",
    )
    .unwrap();
    fs::write(proj.join("README.md"), "# V21Proj\nUses `src/cache.rs`.\n").unwrap();

    let init_json = assert_vos_ok(&db, &["init", proj.to_str().unwrap(), "--hooks", "--json"]);
    let init_val: serde_json::Value = serde_json::from_str(&init_json).unwrap();
    assert_eq!(init_val["hook_configs"].as_array().unwrap().len(), 3);
    assert!(proj.join(".claude/settings.json").is_file());
    assert!(proj.join(".git/hooks/post-commit").is_file());

    let p1 = assert_vos_ok(&db, &["pack", "v21proj", "kv_prefix", "--budget", "1200", "--json"]);
    let p1_val: serde_json::Value = serde_json::from_str(&p1).unwrap();
    assert_eq!(p1_val["prefix_stable"], true);
    let md1 = p1_val["rendered_markdown"].as_str().unwrap().to_string();
    assert!(md1.contains("<!-- VOS_CACHE_BOUNDARY -->"));

    let roi_json = assert_vos_ok(&db, &["roi", "v21proj", "--json"]);
    let roi_val: serde_json::Value = serde_json::from_str(&roi_json).unwrap();
    assert_eq!(roi_val["total_calls"], 1);
    assert_eq!(roi_val["by_command"][0]["command"], "pack");

    // Verify `vos mcp --profile core` exposes 8 core tools + resources + prompts over stdio.
    let mut child = Command::new(env!("CARGO_BIN_EXE_vos"))
        .args(["--db", db.to_str().unwrap(), "mcp", "--profile", "core"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"resources/read","params":{{"uri":"vos://project/v21proj/pack"}}}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"prompts/get","params":{{"name":"vos_orient","arguments":{{"project":"v21proj"}}}}}}"#
        )
        .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let frames: Vec<serde_json::Value> = stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0]["result"]["tools"].as_array().unwrap().len(), 8);
    assert!(frames[1]["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("VOS Context Pack"));
    assert_eq!(frames[2]["result"]["messages"][0]["role"], "user");
}


#[test]
fn cli_v22_repomap_friction_and_sync_work_end_to_end() {
    let dir = TempDir::new().unwrap();
    let db1 = dir.path().join("vos1.db");
    let db2 = dir.path().join("vos2.db");
    let proj = dir.path().join("syncapp");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(
        proj.join("src/hub.rs"),
        "pub fn central_router(x: i32) -> i32 { x + 1 }\n",
    )
    .unwrap();
    fs::write(
        proj.join("src/main.rs"),
        "mod hub;\nfn main() { let _ = hub::central_router(1); }\n",
    )
    .unwrap();
    fs::write(proj.join("README.md"), "# SyncApp\nSee `src/hub.rs`.\n").unwrap();

    assert_vos_ok(&db1, &["project", "create", "syncapp", proj.to_str().unwrap()]);
    assert_vos_ok(&db1, &["index", proj.to_str().unwrap(), "--project", "syncapp"]);

    let rm_json = assert_vos_ok(&db1, &["repomap", "syncapp", "--focus", "central_router", "--json"]);
    let rm_val: serde_json::Value = serde_json::from_str(&rm_json).unwrap();
    assert!(rm_val["used_tokens"].as_u64().unwrap() <= 2048);
    assert!(rm_val["rendered_markdown"]
        .as_str()
        .unwrap()
        .contains("central_router"));

    assert_vos_ok(
        &db1,
        &[
            "friction",
            "add",
            "syncapp",
            "--symptom",
            "Busy SQLite lock",
            "--avoid",
            "Parallel live DB writes",
            "--file",
            "src/hub.rs",
        ],
    );
    let pre_json = assert_vos_ok(&db1, &["preflight", "syncapp", "src/hub.rs", "--json"]);
    let pre_val: serde_json::Value = serde_json::from_str(&pre_json).unwrap();
    assert_eq!(pre_val["frictions"].as_array().unwrap().len(), 1);

    let exp_json = assert_vos_ok(&db1, &["sync", "export", "syncapp", "--json"]);
    let exp_val: serde_json::Value = serde_json::from_str(&exp_json).unwrap();
    assert_eq!(exp_val["frictions_count"], 1);
    assert!(proj.join(".vos/memory.jsonl").is_file());

    // Import into clean second DB and verify friction arrives automatically.
    assert_vos_ok(&db2, &["project", "create", "syncapp", proj.to_str().unwrap()]);
    assert_vos_ok(&db2, &["index", proj.to_str().unwrap(), "--project", "syncapp"]);
    let imp_json = assert_vos_ok(&db2, &["sync", "import", "syncapp", "--json"]);
    let imp_val: serde_json::Value = serde_json::from_str(&imp_json).unwrap();
    assert_eq!(imp_val["imported_count"], 1);
    let list_json = assert_vos_ok(&db2, &["friction", "list", "--project", "syncapp", "--json"]);
    let list_arr: Vec<serde_json::Value> = serde_json::from_str(&list_json).unwrap();
    assert_eq!(list_arr.len(), 1);
}


#[test]
fn cli_v25_ast_callers_scip_import_and_go_support_work_end_to_end() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("vos.db");
    let proj = dir.path().join("astapp");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::create_dir_all(proj.join("pkg/auth")).unwrap();

    fs::write(
        proj.join("src/engine.rs"),
        "pub fn compute_hash(v: &str) -> usize { v.len() }\n",
    )
    .unwrap();
    fs::write(
        proj.join("src/main.rs"),
        "mod engine;\nfn run_cli() -> usize { engine::compute_hash(\"ok\") }\n",
    )
    .unwrap();
    fs::write(
        proj.join("pkg/auth/verify.go"),
        "package auth\nfunc CheckToken() bool { return true }\n",
    )
    .unwrap();
    fs::write(
        proj.join("pkg/main.go"),
        "package main\nimport \"example.com/astapp/pkg/auth\"\nfunc main() { auth.CheckToken() }\n",
    )
    .unwrap();

    assert_vos_ok(&db, &["project", "create", "astapp", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "astapp"]);

    let rs_callers = assert_vos_ok(&db, &["callers", "compute_hash", "--project", "astapp", "--json"]);
    let rs_arr: Vec<serde_json::Value> = serde_json::from_str(&rs_callers).unwrap();
    assert_eq!(rs_arr.len(), 1);
    assert_eq!(rs_arr[0]["from_symbol"], "run_cli");

    let go_callers = assert_vos_ok(&db, &["callers", "CheckToken", "--project", "astapp", "--json"]);
    let go_arr: Vec<serde_json::Value> = serde_json::from_str(&go_callers).unwrap();
    assert_eq!(go_arr.len(), 1);
    assert_eq!(go_arr[0]["from_symbol"], "main");

    // Preflight surfaces AST symbol callers automatically.
    let pre = assert_vos_ok(&db, &["preflight", "astapp", "src/engine.rs", "--json"]);
    let pre_val: serde_json::Value = serde_json::from_str(&pre).unwrap();
    assert_eq!(pre_val["symbol_callers"].as_array().unwrap().len(), 1);

    // SCIP JSON import works end-to-end.
    let scip_path = dir.path().join("astapp.scip.json");
    fs::write(
        &scip_path,
        r#"{
          "documents": [{
            "relative_path": "src/main.rs",
            "occurrences": [{ "symbol": "rust-analyzer cargo astapp 0.1.0 compute_hash().", "range": [1, 30, 1, 42], "symbol_roles": 0 }]
          }]
        }"#,
    )
    .unwrap();
    let scip_out = assert_vos_ok(
        &db,
        &["index", "--project", "astapp", "--scip", scip_path.to_str().unwrap(), "--json"],
    );
    let scip_val: serde_json::Value = serde_json::from_str(&scip_out).unwrap();
    assert_eq!(scip_val["edges_upserted"], 1);
}

#[test]
fn cli_v30_mcp_streamable_http_works() {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");

    // Pick an available ephemeral localhost port.
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);

    let bin = env!("CARGO_BIN_EXE_vos");
    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let mut guard = ChildGuard(
        Command::new(bin)
            .arg("--db")
            .arg(&db)
            .args([
                "mcp",
                "--http",
                &addr.to_string(),
                "--token",
                "v3secret",
                "--profile",
                "core",
            ])
            .spawn()
            .expect("spawn vos mcp --http"),
    );

    // Wait briefly until port accepts connections.
    let mut connected = false;
    for _ in 0..40 {
        if let Ok(mut s) = TcpStream::connect_timeout(&addr, Duration::from_millis(100)) {
            let req = "GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
            s.write_all(req.as_bytes()).unwrap();
            let mut resp = String::new();
            s.read_to_string(&mut resp).unwrap();
            if resp.contains("200 OK") && resp.contains("streamable-http") {
                connected = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(connected, "vos mcp --http did not come up in time");

    // Unauthorized POST /mcp must return 401.
    {
        let mut s = TcpStream::connect(addr).unwrap();
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("401"), "expected 401, got: {resp}");
    }

    // Authorized POST /mcp with core profile returns 9 tools (8 core + vos_discover).
    {
        let mut s = TcpStream::connect(addr).unwrap();
        let body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer v3secret\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("200 OK"), "expected 200 OK, got: {resp}");
        let json_part = resp.split("\r\n\r\n").nth(1).unwrap_or("");
        let parsed: serde_json::Value = serde_json::from_str(json_part).unwrap();
        let tools = parsed["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 8);
    }

    // Clean shutdown via POST /mcp/shutdown.
    {
        let mut s = TcpStream::connect(addr).unwrap();
        let req = "POST /mcp/shutdown HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer v3secret\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.contains("200 OK"));
    }

    let status = guard.0.wait().unwrap();
    assert!(status.success(), "vos mcp --http exited with {status}");
}
#[test]
fn cli_skill_exports_playbooks_from_successful_sessions() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("skillproj");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/lib.rs"), "pub fn v1() {}\n").unwrap();
    let proj_s = proj.to_str().unwrap();
    assert_vos_ok(&db, &["project", "create", "skillproj", proj_s]);
    assert_vos_ok(&db, &["index", proj_s, "--project", "skillproj"]);

    for (i, note) in ["Ran cargo test before commit", "Kept public API stable"].iter().enumerate() {
        std::thread::sleep(std::time::Duration::from_millis(1050));
        assert_vos_ok(&db, &["session", "start", "skillproj"]);
        std::thread::sleep(std::time::Duration::from_millis(1050));
        fs::write(proj.join(format!("src/m{i}.rs")), "pub fn f() {}\n").unwrap();
        assert_vos_ok(&db, &["session", "stop", "skillproj", "--quality", "5", "--note", note]);
    }

    let list = assert_vos_ok(&db, &["--json", "skill", "list", "skillproj"]);
    let val: serde_json::Value = serde_json::from_str(&list).expect("skill list json");
    assert_eq!(val[0]["name"], "vos-skillproj-src");
    assert_eq!(val[0]["steps"].as_array().map(Vec::len), Some(2));

    let taxonomy = assert_vos_ok(&db, &["--json", "skill", "taxonomy", "skillproj"]);
    let tax: serde_json::Value = serde_json::from_str(&taxonomy).expect("taxonomy json");
    assert_eq!(tax["procedural"], 1);

    assert_vos_ok(&db, &["skill", "export", "skillproj"]);
    let md = fs::read_to_string(proj.join(".claude/skills/vos-skillproj-src/SKILL.md")).unwrap();
    assert!(md.starts_with("---\nname: vos-skillproj-src\n"));
    assert!(md.contains("1. Ran cargo test before commit"));
}

fn git_in(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[test]
fn cli_ripple_merges_callers_tests_and_git_co_change() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("vos.db");
    let proj = dir.path().join("rippleapp");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::create_dir_all(proj.join("tests")).unwrap();
    fs::create_dir_all(proj.join("docs")).unwrap();
    fs::write(
        proj.join("Cargo.toml"),
        "[package]\nname = \"rippleapp\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        proj.join("src/engine.rs"),
        "pub fn compute_hash(v: &str) -> usize { v.len() }\n",
    )
    .unwrap();
    fs::write(
        proj.join("src/main.rs"),
        "mod engine;\nfn run_cli() -> usize { engine::compute_hash(\"ok\") }\n",
    )
    .unwrap();
    fs::write(
        proj.join("tests/engine_smoke.rs"),
        "fn smoke() { let _ = rippleapp::engine::compute_hash(\"x\"); }\n",
    )
    .unwrap();
    fs::write(proj.join("docs/engine.md"), "# Engine\nv1\n").unwrap();

    let git_ok = git_in(&proj, &["init"])
        && git_in(&proj, &["config", "user.email", "vos@example.com"])
        && git_in(&proj, &["config", "user.name", "VOS Test"])
        && git_in(&proj, &["add", "."])
        && git_in(&proj, &["commit", "-m", "initial"]);
    if git_ok {
        fs::write(proj.join("src/engine.rs"), "pub fn compute_hash(v: &str) -> usize { v.len() + 1 }\n").unwrap();
        fs::write(proj.join("docs/engine.md"), "# Engine\nv2\n").unwrap();
        assert!(git_in(&proj, &["commit", "-am", "tweak hash"]));
    }

    assert_vos_ok(&db, &["project", "create", "rippleapp", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "rippleapp"]);

    let out = assert_vos_ok(&db, &["ripple", "compute_hash", "--project", "rippleapp", "--json"]);
    let val: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(val["symbol"], "compute_hash");
    assert_eq!(val["definitions"][0]["path"], "src/engine.rs");
    let callers: Vec<&str> = val["callers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["from_symbol"].as_str())
        .collect();
    assert!(callers.contains(&"run_cli"), "callers: {callers:?}");

    let edit_set = val["edit_set"].as_array().unwrap();
    let defining = edit_set
        .iter()
        .find(|f| f["path"] == "src/engine.rs")
        .expect("definition file in edit set");
    assert!(defining["reasons"].as_array().unwrap().iter().any(|r| r == "defines"));
    let paths: Vec<&str> = edit_set.iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(paths.contains(&"src/main.rs"), "edit set: {paths:?}");
    let tests: Vec<&str> = val["tests"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["path"].as_str())
        .collect();
    assert!(tests.contains(&"tests/engine_smoke.rs"), "tests: {tests:?}");
    if git_ok {
        let co: Vec<&str> = val["co_change"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["path"].as_str())
            .collect();
        assert!(co.contains(&"docs/engine.md"), "co-change: {co:?}");
        assert!(paths.contains(&"docs/engine.md"), "edit set: {paths:?}");
    }

    let text = assert_vos_ok(&db, &["ripple", "compute_hash", "--project", "rippleapp"]);
    assert!(text.contains("Edit set:"));

    let (ok, _, _) = run_vos(&db, &["ripple", "no_such_symbol_xyz", "--project", "rippleapp"]);
    assert!(!ok);
}

#[test]
fn cli_utility_reports_logged_packs() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("vos.db");
    let proj = dir.path().join("utilapp");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src/store.rs"), "pub fn save_record(id: u32) -> bool { id > 0 }\n").unwrap();
    assert_vos_ok(&db, &["init", proj.to_str().unwrap(), "--json"]);

    let before: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["utility", "utilapp", "--json"])).unwrap();
    assert_eq!(before["packs_logged"], 0);
    assert_eq!(before["active"], false);

    assert_vos_ok(&db, &["pack", "utilapp", "save_record", "--budget", "800", "--json"]);
    assert_vos_ok(&db, &["pack", "utilapp", "save_record store", "--budget", "800", "--json"]);
    let after: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["utility", "utilapp", "--json"])).unwrap();
    assert_eq!(after["packs_logged"], 2);
    assert_eq!(after["min_packs"], 3);
    assert_eq!(after["outcome_window_secs"], 7200);
    // Too few outcomes: no factors, so packs carry none.
    let pack: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["pack", "utilapp", "save_record", "--json"])).unwrap();
    assert!(pack.get("utility_factors").is_none());

    let text = assert_vos_ok(&db, &["utility", "utilapp"]);
    assert!(text.contains("VOS pack utilities (utilapp)"));
}

fn run_vos_stdin(db: &Path, args: &[&str], stdin: &str) -> (bool, String) {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_vos"))
        .arg("--db")
        .arg(db)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn vos");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait vos");
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn cli_plugin_export_writes_marketplace_idempotently_and_skips_user_files() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let out = tmp.path().join("market");
    let out_s = out.to_str().unwrap();

    let first: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["plugin", "export", "--out", out_s, "--json"]))
            .unwrap();
    let files = first["files"].as_array().unwrap();
    assert_eq!(files.len(), 7, "{first}");
    assert!(files.iter().all(|f| f["status"] == "created"), "{first}");
    assert_eq!(first["install_commands"][1], "/plugin install vos@vos");

    let plugin = out.join("plugins").join("vos");
    for json_file in [
        out.join(".claude-plugin").join("marketplace.json"),
        plugin.join(".claude-plugin").join("plugin.json"),
        plugin.join("hooks").join("hooks.json"),
    ] {
        let text = fs::read_to_string(&json_file).unwrap();
        serde_json::from_str::<serde_json::Value>(&text).unwrap();
    }
    let manifest: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(plugin.join(".claude-plugin").join("plugin.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["mcpServers"]["vos"]["args"][0], "mcp");
    let hooks = fs::read_to_string(plugin.join("hooks").join("hooks.json")).unwrap();
    assert!(hooks.contains("vos hook session-start"));
    assert!(hooks.contains("vos hook post-edit"));
    assert!(plugin.join("skills").join("vos-memory").join("SKILL.md").exists());

    let second: serde_json::Value =
        serde_json::from_str(&assert_vos_ok(&db, &["plugin", "export", "--out", out_s, "--json"]))
            .unwrap();
    assert!(
        second["files"].as_array().unwrap().iter().all(|f| f["status"] == "unchanged"),
        "{second}"
    );

    let readme = plugin.join("README.md");
    fs::write(&readme, "# my own readme\n").unwrap();
    let third = assert_vos_ok(&db, &["plugin", "export", "--out", out_s, "--force"]);
    assert!(third.contains("skipped (user-authored"), "{third}");
    assert_eq!(fs::read_to_string(&readme).unwrap(), "# my own readme\n");
    assert!(third.contains("/plugin marketplace add"));
}

#[test]
fn cli_hook_session_start_and_post_edit_resolve_project_from_cwd() {
    let tmp = TempDir::new().unwrap();
    let db = tmp.path().join("vos.db");
    let proj = tmp.path().join("hookapp");
    fs::create_dir_all(proj.join("src")).unwrap();
    fs::write(proj.join("src").join("lib.rs"), "pub fn alpha() {}\n").unwrap();
    assert_vos_ok(&db, &["project", "create", "hookapp", proj.to_str().unwrap()]);
    assert_vos_ok(&db, &["index", proj.to_str().unwrap(), "--project", "hookapp"]);

    let payload = serde_json::json!({ "cwd": proj, "hook_event_name": "SessionStart" }).to_string();
    let (ok, stdout) = run_vos_stdin(&db, &["hook", "session-start"], &payload);
    assert!(ok);
    let value: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(value["hookSpecificOutput"]["hookEventName"], "SessionStart");
    let context = value["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(context.contains("hookapp"), "{context}");
    assert!(context.len() <= 9_000);

    // Unknown directory, garbage input and an unopenable database all stay silent and succeed.
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let other = serde_json::json!({ "cwd": elsewhere }).to_string();
    let (ok, stdout) = run_vos_stdin(&db, &["hook", "session-start"], &other);
    assert!(ok && stdout.trim().is_empty(), "{stdout}");
    let (ok, stdout) = run_vos_stdin(&db, &["hook", "post-edit"], "not json");
    assert!(ok && stdout.trim().is_empty(), "{stdout}");
    let bad_db = tmp.path().join("missing-dir").join("x").join("vos.db");
    fs::write(tmp.path().join("missing-dir"), "a file, not a directory").unwrap();
    let (ok, stdout) = run_vos_stdin(&bad_db, &["hook", "session-start"], &payload);
    assert!(ok && stdout.trim().is_empty(), "{stdout}");

    // post-edit re-indexes the edited file (relative path resolved against cwd).
    fs::write(proj.join("src").join("lib.rs"), "pub fn alpha() {}\npub fn beta_marker() {}\n").unwrap();
    let edit = serde_json::json!({
        "cwd": proj,
        "hook_event_name": "PostToolUse",
        "tool_name": "Edit",
        "tool_input": { "file_path": "src/lib.rs" }
    })
    .to_string();
    let (ok, stdout) = run_vos_stdin(&db, &["--json", "hook", "post-edit"], &edit);
    assert!(ok);
    let indexed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(indexed["project"], "hookapp");
    let found = assert_vos_ok(&db, &["search", "beta_marker", "--project", "hookapp"]);
    assert!(found.contains("lib.rs"), "{found}");
}
