pub mod cesa;
pub mod index;
pub mod metrics;
pub mod suite;
pub mod twins;

pub use cesa::{BlindCesaItem, CesaCandidateInput, CesaUnblindKeyEntry, export_blind_cesa_jsonl};
pub use metrics::{
    BootstrapComparison, DocClusterScore, chrf_pp, document_cluster_paired_bootstrap,
};
pub use suite::{
    EvalCase, EvalCaseResult, EvalComparisonReport, EvalScorecard, compare_backends,
    default_stress_suite, run_eval_suite,
};
pub use twins::{
    TwinBaseline, TwinCase, TwinCounts, TwinReport, TwinSet, parse_twin_baseline, parse_twin_set,
    run_twin_checks,
};
