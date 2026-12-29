use super::*;
use ut_engine::live_captions::{
    DEFAULT_AGREEMENT, SpokenKind, compare_syntax_trigger_file, replay_conversation_file,
    replay_file, replay_file_has_conversation_script, sweep_file,
};

/// Replay recorded recognition passes through the commit policy, sweep `n = 1..=4`,
/// compare uniform vs. syntax-boundary gated triggers (`--syntax-compare`), or run
/// scripted corrections and the guarded playback ledger (`--playback`).
pub(super) fn run(args: &[String], json: bool) -> UtResult<()> {
    let path = positional(args, 0).ok_or_else(|| UtError::Usage("Choose a passes file.".into()))?;
    let sweep = has_flag(args, "--sweep");
    let syntax_compare = has_flag(args, "--syntax-compare");
    let playback = has_flag(args, "--playback");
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
    if playback && (sweep || syntax_compare) {
        return Err(UtError::Usage(
            "Use --playback by itself (optionally with --n and --json).".into(),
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
    let file_path = Path::new(&path);
    if playback || replay_file_has_conversation_script(file_path)? {
        let report = replay_conversation_file(file_path, n)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        for cue in &report.cues {
            println!(
                "{} r{} [{} to {} ms] {}",
                cue.id,
                cue.revision,
                cue.start_ms,
                cue.end_ms,
                ut_core::sanitize_terminal_text(&cue.text)
            );
            for old in &cue.superseded {
                println!("  superseded: {}", ut_core::sanitize_terminal_text(old));
            }
            for other in &cue.alternatives {
                println!(
                    "  also heard: {} ({})",
                    ut_core::sanitize_terminal_text(&other.text),
                    other.source
                );
            }
        }
        for item in &report.spoken {
            let label = match item.kind {
                SpokenKind::Cue => "cue",
                SpokenKind::Correction => "correction",
            };
            println!(
                "spoken [{}] {} r{}: {}",
                label,
                item.cue_id,
                item.revision,
                ut_core::sanitize_terminal_text(&item.text)
            );
        }
        println!(
            "Playback: cues={}, revisions={}, dropped_unplayed={}, spoken_corrections={}, superseded_played={}",
            report.playback.cues,
            report.playback.revisions,
            report.playback.dropped_unplayed,
            report.playback.spoken_corrections,
            report.playback.superseded_played
        );
        println!(
            "Session guard: suppressed_echo={}, barge_in={}, post_stop_spoken={}, blocked_after_stop={}",
            report.suppressed_echo_count,
            report.barge_in_count,
            report.post_stop_spoken_count,
            report.blocked_post_stop_attempts
        );
        return Ok(());
    }
    let session = replay_file(file_path, n)?;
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
