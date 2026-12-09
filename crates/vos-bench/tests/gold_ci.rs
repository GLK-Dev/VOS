//! CI gate: the frozen gold-context suite in `bench/gold` must pass.

use std::path::PathBuf;

use vos_bench::gold::run_gold_suite_file;

#[test]
fn gold_suite_meets_thresholds() {
    let suite = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/gold/suite.yaml");
    let report = run_gold_suite_file(&suite).unwrap();
    println!(
        "VOS      MRR {:.3}  F1@{} {:.3}  recall {:.3}  yield {:.3}",
        report.vos.mrr,
        report.settings.k,
        report.vos.mean_f1_at_k,
        report.vos.mean_recall_at_k,
        report.vos.mean_budgeted_yield
    );
    println!(
        "baseline MRR {:.3}  F1@{} {:.3}  recall {:.3}  yield {:.3}",
        report.baseline.mrr,
        report.settings.k,
        report.baseline.mean_f1_at_k,
        report.baseline.mean_recall_at_k,
        report.baseline.mean_budgeted_yield
    );
    let a = &report.abstention;
    println!(
        "abstention: false {}/{} {:?}, negatives {}/{} abstained (answered {:?})",
        a.false_abstains.len(),
        a.gold_cases,
        a.false_abstains,
        a.negative_cases - a.answered_negatives.len(),
        a.negative_cases,
        a.answered_negatives
    );
    for run in &report.vos_runs {
        for case in &run.cases {
            println!(
                "  {:<24} RR {:.2}  top {:?}",
                case.id, case.reciprocal_rank, case.top_files
            );
        }
    }
    assert!(report.passed, "gold suite failed: {:?}", report.failures);
}
