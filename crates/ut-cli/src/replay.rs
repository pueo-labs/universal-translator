use super::*;
use ut_engine::track::{self, Mode, Track, line_ok};
pub(super) fn run(args: &[String], json: bool) -> UtResult<()> {
    let path =
        positional(args, 0).ok_or_else(|| UtError::Usage("Choose a replay packet.".into()))?;
    let required = |flag: &str| {
        flag_value(args, flag).ok_or_else(|| UtError::Usage(format!("Missing {flag}")))
    };
    let source = required("--file")?;
    let from = required("--from")?;
    let to = required("--to")?;
    let backend = required("--backend")?;
    ut_core::validate_lang_code(&from, false)?;
    ut_core::validate_lang_code(&to, false)?;
    let track = Track::open(Path::new(&path), Path::new(&source))?;
    let chosen = flag_value(args, "--block");
    let edit = flag_value(args, "--text");
    let at = flag_value(args, "--at-ms")
        .map(|t| {
            t.parse::<u64>()
                .map_err(|_| UtError::Usage("Expected milliseconds.".into()))
        })
        .transpose()?;
    if edit.is_some() && (chosen.is_none() || !line_ok(edit.as_deref().unwrap_or_default()))
        || chosen
            .as_ref()
            .is_some_and(|id| !track.blocks.iter().any(|b| &b.id == id))
        || (at.is_some() && (track.mode == Mode::Still || chosen.is_some()))
    {
        return Err(UtError::Usage(
            "Choose one known --block for correction or use --at-ms on a timed track.".into(),
        ));
    }
    let out = flag_value(args, "--out");
    if out.as_ref().is_some_and(|p| !p.ends_with(".txt")) && track.mode == Mode::Still {
        return Err(UtError::Usage(
            "Use --json or --out result.txt for side-by-side still results. WebVTT needs a timed track.".into(),
        ));
    }
    let glossary = flag_value(args, "--glossary")
        .map(|p| load_glossary_file(&p, &from, &to))
        .transpose()?;
    if glossary.is_some() && track.mode == Mode::Conversation {
        return Err(UtError::Usage(
            "Use a visual track for a one-direction glossary.".into(),
        ));
    }
    let mut results = Vec::new();
    let mut session = ut_engine::QuickSession::default();
    let indices: Vec<_> = if let Some(time) = at {
        track.active(time).collect()
    } else {
        (0..track.blocks.len()).collect()
    };
    for i in indices {
        if chosen.as_ref().is_some_and(|id| id != &track.blocks[i].id) {
            continue;
        }
        let r = track.read_block(
            i,
            edit.clone(),
            &from,
            &to,
            &backend,
            glossary.as_ref(),
            &mut session,
            &CancelToken::new(),
        )?;
        if !json {
            println!(
                "{} [{} to {}, {}] {} | {}",
                r.original.id,
                r.from,
                r.to,
                r.status,
                ut_core::sanitize_terminal_text(
                    r.correction
                        .as_ref()
                        .or(r.original.text.as_ref())
                        .map_or("", String::as_str)
                ),
                ut_core::sanitize_terminal_text(r.translation.as_deref().unwrap_or(r.status))
            );
        }
        results.push(r);
    }
    if let Some(ref file) = out {
        let vtt = track::render_export(track.mode, &results);
        let path = Path::new(file);
        let stage = StagedOutput::write_bytes(path, &ut_core::JobId::new(), vtt.as_bytes())?;
        commit_staged_file(&stage.staged_path, path, CollisionPolicy::Fail)?;
    }
    if json {
        println!(
            "{}",
            serde_json::json!({"schema_version":1,"mode":track.mode,"source_sha256":track.source_sha256,
            "recognizer":track.recognizer,"backend":backend,"width":track.width,"height":track.height,
            "blocks":results,"output":out})
        );
    }
    Ok(())
}
