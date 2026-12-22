use super::*;
use ut_engine::live_captions::{
    DEFAULT_AGREEMENT, compare_syntax_trigger_file, replay_file, sweep_file,
};

/// Replay recorded recognition passes through the commit policy, sweep `n = 1..=4`,
/// or compare uniform vs. syntax-boundary gated triggers (`--syntax-compare`).
pub(super) fn run(args: &[String], json: bool) -> UtResult<()> {
    let path = positional(args, 0).ok_or_else(|| UtError::Usage("Choose a passes file.".into()))?;
    let sweep = has_flag(args, "--sweep");
    let syntax_compare = has_flag(args, "--syntax-compare");
    let n_flag = flag_value(args, "--n");
    if sweep && n_flag.is_some() {
        return Err(UtError::Usage(
            "Use either --n or --sweep, not both.".into(),
        ));
    }
    if sweep && syntax_compare {
        return Err(UtError::Usage(
            "Use either --sweep or --syntax-compare, not both.".into(),
        ));
    }
    if syntax_compare {
        let n = match n_flag {
            Some(value) => value
                .parse()
                .map_err(|_| UtError::Usage("Use --n 1 to 4.".into()))?,
            None => DEFAULT_AGREEMENT,
        };
        let target_lang = flag_value(args, "--to").unwrap_or_else(|| "ja".into());
        let comparison = compare_syntax_trigger_file(Path::new(&path), n, &target_lang)?;
        if json {
            println!(
                "{}",
                serde_json::json!({
                    "schema_version": ut_core::SCHEMA_VERSION,
                    "comparison": comparison
                })
            );
        } else {
            println!(
                "Target {} (agreement n={}):",
                comparison.target_lang, comparison.agreement_n
            );
            println!(
                "  Uniform trigger : {} committed words, median delay {} ms, norm_erasure={:.4}, mid-clause commits={}",
                comparison.uniform_committed_words,
                comparison.uniform_median_delay_ms,
                comparison.uniform_normalized_erasure,
                comparison.uniform_mid_clause_commits
            );
            println!(
                "  Syntax-aware    : {} committed words, median delay {} ms, norm_erasure={:.4}, mid-clause commits={}, cues={}",
                comparison.syntax_committed_words,
                comparison.syntax_median_delay_ms,
                comparison.syntax_normalized_erasure,
                comparison.syntax_mid_clause_commits,
                comparison.syntax_cues
            );
        }
        return Ok(());
    }
    if sweep {
        let rows = sweep_file(Path::new(&path))?;
        if json {
            println!(
                "{}",
                serde_json::json!({"schema_version": 1, "sweep": rows})
            );
        } else {
            println!(" n p50_ms p95_ms max_ms erased norm_erase late cues   rev pareto");
            for r in &rows {
                println!(
                    "{:>2} {:>6} {:>6} {:>6} {:>6} {:>10.4} {:>4} {:>4} {:>5} {}",
                    r.agreement_n,
                    r.median_commit_delay_ms,
                    r.p95_commit_delay_ms,
                    r.max_commit_delay_ms,
                    r.pending_erased,
                    r.normalized_erasure,
                    r.late_disagreements,
                    r.cues,
                    r.revisions,
                    if r.pareto_optimal { "yes" } else { "no" }
                );
            }
        }
        return Ok(());
    }
    let n = match n_flag {
        Some(value) => value
            .parse()
            .map_err(|_| UtError::Usage("Use --n 1 to 4.".into()))?,
        None => DEFAULT_AGREEMENT,
    };
    let session = replay_file(Path::new(&path), n)?;
    let m = session.metrics();
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"cues":session.cues(),
            "committed":session.committed(),"metrics":m})
        );
        return Ok(());
    }
    for cue in session.cues() {
        println!(
            "{} r{} [{} to {} ms] {}",
            cue.id,
            cue.revision,
            cue.start_ms,
            cue.end_ms,
            ut_core::sanitize_terminal_text(&cue.text)
        );
        for other in &cue.alternatives {
            println!(
                "  also heard: {} ({})",
                ut_core::sanitize_terminal_text(&other.text),
                other.source
            );
        }
    }
    println!(
        "{} words committed from {} passes with agreement {}. Commit delay median {} ms, max {} ms.",
        m.committed_words,
        m.passes,
        m.agreement,
        m.commit_delay_median_ms.unwrap_or(0),
        m.commit_delay_max_ms.unwrap_or(0)
    );
    println!(
        "Pending words shown {}, later changed {}. Committed words changed {}. Later readings that contradicted committed text {}.",
        m.pending_shown, m.pending_erased, m.committed_erasure, m.late_disagreements
    );
    Ok(())
}
