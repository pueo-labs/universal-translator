use super::*;
use ut_engine::live_captions::{DEFAULT_AGREEMENT, replay_file, sweep_file};

/// Replay recorded recognition passes through the commit policy, or sweep `n = 1..=4`.
pub(super) fn run(args: &[String], json: bool) -> UtResult<()> {
    let path = positional(args, 0).ok_or_else(|| UtError::Usage("Choose a passes file.".into()))?;
    let sweep = has_flag(args, "--sweep");
    let n_flag = flag_value(args, "--n");
    if sweep && n_flag.is_some() {
        return Err(UtError::Usage(
            "Use either --n or --sweep, not both.".into(),
        ));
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
