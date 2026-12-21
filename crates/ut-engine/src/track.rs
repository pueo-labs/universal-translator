//! Translate a bounded, source-bound annotation track. Never starts capture or ASR.
use crate::{QuickSession, QuickTiming, TranslateJobOptions};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs::File, io::Read, path::Path};
use ut_audio::SubtitleCue;
use ut_core::{CancelToken, Glossary, StyleProfile, UtError, UtResult, Warning};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Still,
    Clip,
    Conversation,
}

/// Largest replay packet `Track::open` accepts.
pub const MAX_PACKET_BYTES: usize = 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub schema_version: u32,
    pub mode: Mode,
    pub source_sha256: ut_core::ContentHash,
    pub recognizer: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub id: String,
    pub text: Option<String>,
    pub rect: Option<[u32; 4]>,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub speaker: Option<String>,
    /// Blocks that show the same physical sign share one value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<String>,
}

fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

pub fn line_ok(text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
}

impl Track {
    pub(crate) fn validate(&self) -> UtResult<()> {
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
                || !id_ok(&b.id)
                || b.occurrence.as_deref().is_some_and(|o| !id_ok(o))
                || !valid_role
                || !valid_time
                || b.text.as_deref().is_some_and(|s| !line_ok(s))
            {
                return Err(UtError::Usage(format!(
                    "Invalid block {:?}. Check unique IDs, occurrence, line text, time order, bounds and speaker.",
                    b.id
                )));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Serialize)]
pub struct Reading {
    pub original: Block,
    pub correction: Option<String>,
    pub from: String,
    pub to: String,
    pub status: &'static str,
    pub translation: Option<String>,
    pub timing: Option<QuickTiming>,
    pub warnings: Vec<Warning>,
}

impl Track {
    pub fn open(packet: &Path, source: &Path) -> UtResult<Self> {
        let f = File::open(packet)?;
        if !f.metadata()?.is_file() {
            return Err(UtError::Usage(
                "Choose a regular replay packet file.".into(),
            ));
        }
        let mut bytes = Vec::new();
        f.take(MAX_PACKET_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_PACKET_BYTES {
            return Err(UtError::Usage("Replay packets must be under 1 MiB.".into()));
        }
        let track: Self = serde_json::from_slice(&bytes)?;
        track.validate()?;
        if !source.is_file() || ut_core::sha256_file(source)? != track.source_sha256 {
            return Err(UtError::UnsupportedInput {
                code: "SOURCE_CHANGED".into(),
                message: "Choose the original media for these annotations.".into(),
            });
        }
        Ok(track)
    }

    pub fn active(&self, at: u64) -> impl Iterator<Item = usize> + '_ {
        self.blocks
            .iter()
            .enumerate()
            .filter(move |(_, b)| {
                b.start_ms.is_none_or(|t| t <= at) && b.end_ms.is_none_or(|t| t > at)
            })
            .map(|(i, _)| i)
    }

    /// Every block of one occurrence, in track order. Empty when the value is unknown.
    pub fn occurrence_blocks(&self, occurrence: &str) -> Vec<usize> {
        (0..self.blocks.len())
            .filter(|&i| self.blocks[i].occurrence.as_deref() == Some(occurrence))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn read_block(
        &self,
        index: usize,
        edit: Option<String>,
        from: &str,
        to: &str,
        backend: &str,
        glossary: Option<&Glossary>,
        session: &mut QuickSession,
        cancel: &CancelToken,
    ) -> UtResult<Reading> {
        let block = self
            .blocks
            .get(index)
            .ok_or_else(|| UtError::Usage("Select one source block.".into()))?;
        if edit.as_deref().is_some_and(|s| !line_ok(s)) {
            return Err(UtError::Usage(
                "Enter a single readable line up to 4096 bytes.".into(),
            ));
        }
        if self.mode == Mode::Conversation && glossary.is_some() {
            return Err(UtError::Usage(
                "Choose a one-direction track for a glossary.".into(),
            ));
        }
        ut_core::validate_lang_code(from, false)?;
        ut_core::validate_lang_code(to, false)?;
        if cancel.is_cancelled() {
            return Err(UtError::Cancelled);
        }
        let (src, tgt) = if block.speaker.as_deref() == Some("B") {
            (to, from)
        } else {
            (from, to)
        };
        let mut result = Reading {
            original: block.clone(),
            correction: edit,
            from: src.into(),
            to: tgt.into(),
            status: if self.mode == Mode::Conversation {
                "inaudible"
            } else {
                "unreadable"
            },
            translation: None,
            timing: None,
            warnings: Vec::new(),
        };
        if let Some(text) = result.correction.as_ref().or(block.text.as_ref()) {
            let output = session.translate(
                "replay",
                text,
                src,
                tgt,
                backend,
                &TranslateJobOptions::default_worker_exe(),
                glossary,
                &StyleProfile::default_for(tgt),
                cancel,
            )?;
            result.status = if src != tgt && output.translation.trim() == text.trim() {
                "unchanged_review"
            } else {
                "committed"
            };
            result.translation = Some(output.translation);
            result.timing = Some(output.timing);
            result.warnings = output.warnings;
        }
        Ok(result)
    }
}

pub fn render_export(mode: Mode, results: &[Reading]) -> String {
    if mode == Mode::Still {
        return results
            .iter()
            .map(|r| {
                format!(
                    "{}\t{}\t{}\n",
                    r.original.id,
                    r.correction
                        .as_ref()
                        .or(r.original.text.as_ref())
                        .map_or("", String::as_str),
                    r.translation.as_deref().unwrap_or("[unreadable]")
                )
            })
            .collect();
    }
    let mut cues = Vec::new();
    let mut ids = Vec::new();
    for r in results {
        let block = &r.original;
        if let (Some(start_ms), Some(end_ms)) = (block.start_ms, block.end_ms) {
            let caption = r
                .translation
                .clone()
                .unwrap_or_else(|| format!("[{}]", r.status));
            let plain = caption.split_whitespace().collect::<Vec<_>>().join(" ");
            ids.push(block.id.as_str());
            cues.push(SubtitleCue {
                index: cues.len() + 1,
                start_ms,
                end_ms,
                speaker: block.speaker.clone(),
                lines: vec![plain],
            });
        }
    }
    ut_audio::subtitles::emit_webvtt_with_ids(&cues, true, &ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_refuses_directory_packets() {
        let dir = std::env::temp_dir().join(format!("ut-track-dir-{}", ut_core::JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let media = dir.join("frame.png");
        std::fs::write(&media, b"png").expect("media");
        assert!(Track::open(&dir, &media).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
