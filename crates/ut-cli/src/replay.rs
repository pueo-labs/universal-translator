//! Translate a bounded, source-bound annotation track. Never starts capture or ASR.
use super::*;
use serde::{Deserialize, Serialize};
use ut_audio::SubtitleCue;

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Still,
    Clip,
    Conversation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Track {
    schema_version: u32,
    mode: Mode,
    source_sha256: ut_core::ContentHash,
    recognizer: String,
    width: Option<u32>,
    height: Option<u32>,
    blocks: Vec<Block>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Block {
    id: String,
    text: Option<String>,
    rect: Option<[u32; 4]>,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    speaker: Option<String>,
}

fn line_ok(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
}

impl Track {
    fn validate(&self) -> UtResult<()> {
        if self.schema_version != 1
            || self.blocks.is_empty()
            || self.blocks.len() > 512
            || !line_ok(&self.recognizer)
        {
            return Err(UtError::Usage(
                "Expected a v1 track of 1 to 512 blocks with recognition provenance.".into(),
            ));
        }
        let mut ids = HashSet::new();
        let mut last = 0;
        for b in &self.blocks {
            let valid_rect = match (self.width, self.height, b.rect) {
                (Some(w), Some(h), Some([x, y, dx, dy])) => {
                    dx > 0
                        && dy > 0
                        && x.checked_add(dx).is_some_and(|right| right <= w)
                        && y.checked_add(dy).is_some_and(|bottom| bottom <= h)
                }
                _ => false,
            };
            let visual = self.mode != Mode::Conversation;
            let valid_role = if visual {
                b.speaker.is_none() && valid_rect
            } else {
                b.rect.is_none() && matches!(b.speaker.as_deref(), Some("A" | "B"))
            };
            let valid_time = match (b.start_ms, b.end_ms) {
                (None, None) => self.mode == Mode::Still,
                (Some(start), Some(end))
                    if self.mode != Mode::Still
                        && start >= last
                        && start < end
                        && end <= 86_400_000 =>
                {
                    last = if visual { start } else { end };
                    true
                }
                _ => false,
            };
            if !ids.insert(&b.id)
                || b.id.is_empty()
                || b.id.len() > 64
                || !b
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                || !valid_role
                || !valid_time
                || b.text.as_deref().is_some_and(|s| !line_ok(s))
            {
                return Err(UtError::Usage(format!(
                    "Invalid block {:?}. Check unique IDs, line text, time order, bounds and speaker.",
                    b.id
                )));
            }
        }
        Ok(())
    }
}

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
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut data)?;
    if data.len() > 1024 * 1024 {
        return Err(UtError::Usage("Replay packets must be under 1 MiB.".into()));
    }
    let track: Track = serde_json::from_slice(&data)?;
    track.validate()?;
    if ut_core::sha256_file(Path::new(&source))? != track.source_sha256 {
        return Err(UtError::UnsupportedInput {
            code: "SOURCE_CHANGED".into(),
            message: "Choose the original media for these annotations.".into(),
        });
    }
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
    if out.is_some() && track.mode == Mode::Still {
        return Err(UtError::Usage(
            "Use --json for side-by-side still results. WebVTT needs a timed track.".into(),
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
    let mut cues = Vec::new();
    let mut results = Vec::new();
    let mut ids = Vec::new();
    let mut session = ut_engine::QuickSession::default();
    for block in &track.blocks {
        if chosen.as_ref().is_some_and(|id| id != &block.id)
            || at.is_some_and(|t| {
                t < block.start_ms.unwrap_or_default() || t >= block.end_ms.unwrap_or_default()
            })
        {
            continue;
        }
        let (src, tgt) = if block.speaker.as_deref() == Some("B") {
            (&to, &from)
        } else {
            (&from, &to)
        };
        let input = edit.as_ref().or(block.text.as_ref());
        let (translation, status, timing, warnings) = match input {
            None => (
                None,
                if track.mode == Mode::Conversation {
                    "inaudible"
                } else {
                    "unreadable"
                },
                None,
                Vec::new(),
            ),
            Some(text) => {
                let result = session.translate(
                    "replay",
                    text,
                    src,
                    tgt,
                    &backend,
                    &TranslateJobOptions::default_worker_exe(),
                    glossary.as_ref(),
                    &StyleProfile::default_for(tgt),
                    &CancelToken::new(),
                )?;
                let status = if src != tgt && result.translation.trim() == text.trim() {
                    "unchanged_review"
                } else {
                    "committed"
                };
                (
                    Some(result.translation),
                    status,
                    Some(result.timing),
                    result.warnings,
                )
            }
        };
        if let (Some(start_ms), Some(end_ms)) = (block.start_ms, block.end_ms) {
            let caption = translation.clone().unwrap_or_else(|| format!("[{status}]"));
            let plain = caption
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            ids.push(block.id.as_str());
            cues.push(SubtitleCue {
                index: cues.len() + 1,
                start_ms,
                end_ms,
                speaker: block.speaker.clone(),
                lines: vec![plain],
            });
        }
        if !json {
            println!(
                "{} [{src} to {tgt}, {status}] {} | {}",
                block.id,
                ut_core::sanitize_terminal_text(input.map_or("", String::as_str)),
                ut_core::sanitize_terminal_text(translation.as_deref().unwrap_or(status))
            );
        }
        results.push(
            serde_json::json!({"original":block,"correction":edit,"from":src,"to":tgt,
            "status":status,"translation":translation,"timing":timing,"warnings":warnings}),
        );
    }
    if let Some(ref file) = out {
        let vtt = ut_audio::subtitles::emit_webvtt_with_ids(&cues, true, &ids);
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
