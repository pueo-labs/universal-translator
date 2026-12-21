//! A review is local to one recording. Only publish complete batches. Each entry
//! is bound to a timed source and the exact translation settings that produced it.
use super::*;
use ut_audio::{Transcript, asr::TranscriptUnitKind as Kind};
use ut_core::ContentHash;

const LIMIT: u64 = 16 * 1024 * 1024;

fn check_size(size: usize) -> UtResult<()> {
    if size as u64 > LIMIT {
        return Err(UtError::UnsupportedInput {
            code: "TRANSCRIPT_TOO_LARGE".into(),
            message: "Transcript exceeds 16 MiB.".into(),
        });
    }
    Ok(())
}

pub fn load(path: &Path) -> UtResult<(Transcript, ContentHash)> {
    let f = File::open(path)?;
    if !f.metadata()?.is_file() {
        return Err(UtError::Usage("Choose a transcript file.".into()));
    }
    let mut bytes = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut bytes)?;
    check_size(bytes.len())?;
    let tr: Transcript = serde_json::from_slice(&bytes)?;
    tr.validate()?;
    Ok((tr, sha256_bytes(&bytes)))
}

pub fn encode(tr: &Transcript) -> UtResult<Vec<u8>> {
    tr.validate()?;
    let bytes = serde_json::to_vec_pretty(tr)?;
    check_size(bytes.len())?;
    Ok(bytes)
}

/// Propose a sentence boundary, then a word or grapheme boundary. The time
/// is only an estimate. The caller must confirm it before changing the track.
pub fn suggest_split(unit: &ut_audio::TranscriptUnit) -> UtResult<(String, String, u64)> {
    use unicode_segmentation::UnicodeSegmentation;
    let text = unit.text.trim();
    let span = unit.end_ms.saturating_sub(unit.start_ms);
    let count = text.graphemes(true).count();
    if unit.kind != Kind::Speech || span < 2 || count < 2 {
        return Err(UtError::Usage("Choose a longer speech caption.".into()));
    }
    let mut previous = "";
    let (n, (at, _)) = text
        .grapheme_indices(true)
        .enumerate()
        .filter(|(_, (_, g))| !g.trim().is_empty())
        .map(|pair| {
            let last = previous;
            previous = pair.1.1;
            (pair, last)
        })
        .skip(1)
        .min_by_key(|((i, (at, _)), last)| {
            let space = text[..*at].ends_with(char::is_whitespace);
            let sentence = "。？！؟।".contains(*last) || (space && ".?!".contains(*last));
            (!sentence, !space, (i * 2).abs_diff(count))
        })
        .map(|(p, _)| p)
        .ok_or_else(|| UtError::Usage("Choose two spoken phrases.".into()))?;
    let left = text[..at].trim_end();
    let right = &text[at..];
    let estimate = unit.start_ms + (span * n as u64 / count as u64).clamp(1, span - 1);
    // Consume each character once, even if an import supplies many word offsets.
    let mut remaining = left.chars().filter(|c| !c.is_whitespace()).peekable();
    'alignment: for pair in unit.words.windows(2) {
        for c in pair[0].text.chars().filter(|c| !c.is_whitespace()) {
            if remaining.next() != Some(c) {
                break 'alignment;
            }
        }
        if remaining.peek().is_none() {
            let boundary = pair[0].end_ms.midpoint(pair[1].start_ms);
            if pair[0].end_ms <= pair[1].start_ms
                && boundary > unit.start_ms
                && boundary < unit.end_ms
            {
                return Ok((left.into(), right.into(), boundary));
            }
        }
    }
    Ok((left.into(), right.into(), estimate))
}

/// Return a new validated transcript, leaving the old one available for undo.
pub fn split(
    tr: &Transcript,
    index: usize,
    left: &str,
    right: &str,
    time: u64,
) -> UtResult<Transcript> {
    use unicode_segmentation::UnicodeSegmentation;
    tr.validate()?;
    let unit = tr
        .units
        .get(index)
        .filter(|u| u.kind == Kind::Speech)
        .ok_or_else(|| UtError::Usage("Select a speech caption.".into()))?;
    if !(unit.start_ms < time && time < unit.end_ms) {
        return Err(UtError::Usage(format!(
            "Enter a time between {} and {} ms.",
            unit.start_ms, unit.end_ms
        )));
    }
    let left = left.trim();
    let right = right.trim();
    let text = unit.text.trim();
    if left.is_empty()
        || right.is_empty()
        || !text
            .strip_prefix(left)
            .is_some_and(|s| s.trim_start() == right)
        || !text.grapheme_indices(true).any(|(i, _)| i == left.len())
    {
        return Err(UtError::Usage(
            "Keep both phrases in order. Make text corrections before splitting.".into(),
        ));
    }
    let mut first = unit.clone();
    first.words.clear();
    first.confidence = 0.0;
    let mut second = first.clone();
    first.end_ms = time;
    first.text = left.into();
    second.id = ut_core::JobId::new().to_string();
    second.start_ms = time;
    second.text = right.into();
    let mut next = tr.clone();
    next.units.splice(index..=index, [first, second]);
    next.warnings.retain(|w| {
        w.code != ut_core::WarningCode::LowAsrConfidence
            || w.locator.as_ref().and_then(|l| l.timestamp_ms) != Some((unit.start_ms, unit.end_ms))
    });
    next.validate()?;
    Ok(next)
}

pub(super) fn check_demo(tr: &Transcript, backend: &str) -> UtResult<()> {
    if tr.demo && backend != "fake" && !backend.starts_with("fake:") {
        return Err(UtError::Usage(
            "These are demo captions. Transcribe the recording with a speech model or choose Demo."
                .into(),
        ));
    }
    Ok(())
}

pub(super) fn render(
    tr: &Transcript,
    texts: &[String],
    src: &str,
    tgt: &str,
    bilingual: bool,
    mode: SubtitleMode,
    ext: &str,
) -> UtResult<(String, Vec<Warning>)> {
    let fmt = match ext {
        "vtt" => SubtitleFormat::WebVtt,
        "srt" => SubtitleFormat::Srt,
        _ => return Err(UtError::Usage("Choose .vtt or .srt for subtitles.".into())),
    };
    let (source, target, mut warnings) = caption_turns(&tr.units, texts, src, tgt, bilingual, mode);
    warnings.extend(tr.warnings.clone());
    let out = if bilingual {
        emit_bilingual_subtitles(&source, &target, fmt).0
    } else if ext == "srt" {
        emit_srt(&target, true)
    } else {
        emit_webvtt(&target, true)
    };
    Ok((out, warnings))
}

#[derive(Clone)]
pub struct Settings {
    pub project: String,
    pub source: String,
    pub target: String,
    pub backend: String,
    pub glossary: Option<Glossary>,
    pub style: StyleProfile,
}

impl Settings {
    fn resolve(&self, tr: &Transcript) -> UtResult<(String, ContentHash)> {
        check_demo(tr, &self.backend)?;
        ut_core::validate_lang_code(&self.target, false)?;
        ut_core::validate_lang_code(&self.source, true)?;
        let source = if self.source.eq_ignore_ascii_case("auto") {
            let speech = tr
                .units
                .iter()
                .filter(|u| u.kind == Kind::Speech)
                .map(|u| u.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            ut_core::identify_text(&speech).source()?.to_owned()
        } else {
            self.source.clone()
        };
        let key = sha256_bytes(&serde_json::to_vec(&(
            &tr.recording_sha256,
            tr.duration_ms,
            tr.demo,
            &self.project,
            &self.source,
            &source,
            &self.target,
            &self.backend,
            &self.glossary,
            &self.style,
        ))?);
        Ok((source, key))
    }
}

#[derive(Clone)]
pub struct Line {
    fingerprint: ContentHash,
    pub text: String,
    pub warnings: Vec<Warning>,
}

#[derive(Default, Clone)]
pub struct Review {
    scope: Option<ContentHash>,
    lines: Vec<Line>,
    pub updated: usize,
    pub reused: usize,
}

fn fingerprint(unit: &ut_audio::TranscriptUnit) -> UtResult<ContentHash> {
    Ok(sha256_bytes(&serde_json::to_vec(unit)?))
}

impl Review {
    pub fn line(&self, index: usize) -> Option<&Line> {
        self.lines.get(index)
    }

    pub fn translate(
        &self,
        tr: &Transcript,
        settings: &Settings,
        session: &mut QuickSession,
        cancel: &CancelToken,
    ) -> UtResult<Self> {
        let worker = TranslateJobOptions::default_worker_exe();
        let mut glossary = settings.glossary.clone();
        let mut bind = settings.source.eq_ignore_ascii_case("auto");
        self.update(tr, settings, cancel, |src, text| {
            if bind && let Some(g) = glossary.as_mut() {
                g.bind_auto_source_locale(src);
                bind = false;
            }
            let out = session.translate(
                &settings.project,
                text,
                src,
                &settings.target,
                &settings.backend,
                &worker,
                glossary.as_ref(),
                &settings.style,
                cancel,
            )?;
            Ok((out.translation, out.warnings))
        })
    }

    fn update(
        &self,
        tr: &Transcript,
        settings: &Settings,
        cancel: &CancelToken,
        mut translate: impl FnMut(&str, &str) -> UtResult<(String, Vec<Warning>)>,
    ) -> UtResult<Self> {
        tr.validate()?;
        let (source, scope) = settings.resolve(tr)?;
        let mut next = Self {
            scope: Some(scope),
            ..Default::default()
        };
        let mut total = 0;
        let cache: std::collections::HashMap<_, _> = self
            .lines
            .iter()
            .map(|line| (&line.fingerprint, line))
            .collect();
        for u in &tr.units {
            if cancel.is_cancelled() {
                return Err(UtError::Cancelled);
            }
            let fingerprint = fingerprint(u)?;
            let (text, warnings) = match u.kind {
                Kind::Silence => (String::new(), vec![]),
                Kind::Inaudible => ("[inaudible]".into(), vec![]),
                Kind::Speech => {
                    if self.scope == next.scope
                        && let Some(saved) = cache.get(&fingerprint)
                    {
                        next.reused += 1;
                        (saved.text.clone(), saved.warnings.clone())
                    } else {
                        next.updated += 1;
                        let result = translate(&source, &u.text)?;
                        if result.0.trim().is_empty() {
                            return Err(UtError::Worker(
                                "An empty translation was returned. Retry the caption.".into(),
                            ));
                        }
                        result
                    }
                }
            };
            total += text.len();
            check_size(total)?;
            next.lines.push(Line {
                fingerprint,
                text,
                warnings,
            });
        }
        if cancel.is_cancelled() {
            return Err(UtError::Cancelled);
        }
        Ok(next)
    }

    pub fn export(
        &self,
        tr: &Transcript,
        settings: &Settings,
        bilingual: bool,
        mode: SubtitleMode,
        ext: &str,
    ) -> UtResult<(String, Vec<Warning>)> {
        tr.validate()?;
        let (source, scope) = settings.resolve(tr)?;
        if self.scope.as_ref() != Some(&scope)
            || self.lines.len() != tr.units.len()
            || tr
                .units
                .iter()
                .zip(&self.lines)
                .any(|(u, line)| fingerprint(u).ok().as_ref() != Some(&line.fingerprint))
        {
            return Err(UtError::Usage(
                "The captions or settings changed. Translate again to review the updated lines."
                    .into(),
            ));
        }
        let texts = self
            .lines
            .iter()
            .map(|l| l.text.clone())
            .collect::<Vec<_>>();
        let (out, mut warnings) =
            render(tr, &texts, &source, &settings.target, bilingual, mode, ext)?;
        warnings.extend(self.lines.iter().flat_map(|l| l.warnings.iter().cloned()));
        Ok((out, warnings))
    }
}

pub fn original(
    tr: &Transcript,
    mode: SubtitleMode,
    ext: &str,
) -> UtResult<(String, Vec<Warning>)> {
    tr.validate()?;
    let texts = tr
        .units
        .iter()
        .map(|u| {
            if u.kind == Kind::Inaudible {
                "[inaudible]".into()
            } else {
                u.text.clone()
            }
        })
        .collect::<Vec<_>>();
    render(
        tr,
        &texts,
        &tr.source_lang,
        &tr.source_lang,
        false,
        mode,
        ext,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionField {
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectiveUndoStatus {
    Applied,
    AlreadyApplied,
    Conflict,
    Unsupported,
}

/// Compact local receipt for a selective caption undo request (no transcript mirror or telemetry).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SelectiveUndoReceipt {
    pub suggestion_id: String,
    pub unit_id: String,
    pub target_revision: u64,
    pub fields_requested: Vec<CaptionField>,
    pub status: SelectiveUndoStatus,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SelectiveUndoPreview {
    pub receipt: SelectiveUndoReceipt,
    pub before_text: String,
    pub after_text: String,
    pub timing_ms: (u64, u64),
    pub can_apply: bool,
}

#[derive(Debug, Clone)]
struct UnitRevisionState {
    text_revision: u64,
    timing_revision: u64,
    ambiguous_identity: bool,
}

#[derive(Debug, Clone)]
struct CaptionSuggestionRecord {
    suggestion_id: String,
    unit_id: String,
    before_text: String,
    suggested_text: String,
    applied_text_revision: u64,
    undone: bool,
}

struct UndoTarget {
    idx: usize,
    before_text: String,
    timing_ms: (u64, u64),
}

/// Tracks per-cue field revisions in memory so an earlier wording suggestion can be
/// selectively undone without reverting independent retiming or edits to other cues.
#[derive(Debug, Clone, Default)]
pub struct CaptionEditLedger {
    units: std::collections::HashMap<String, UnitRevisionState>,
    suggestions: std::collections::HashMap<String, CaptionSuggestionRecord>,
}

impl CaptionEditLedger {
    pub fn new(tr: &Transcript) -> Self {
        let mut units: std::collections::HashMap<String, UnitRevisionState> =
            std::collections::HashMap::with_capacity(tr.units.len());
        for unit in &tr.units {
            units
                .entry(unit.id.clone())
                .and_modify(|state| state.ambiguous_identity = true)
                .or_insert(UnitRevisionState {
                    text_revision: 0,
                    timing_revision: 0,
                    ambiguous_identity: false,
                });
        }
        Self {
            units,
            suggestions: std::collections::HashMap::new(),
        }
    }

    pub fn apply_suggestion(
        &mut self,
        tr: &mut Transcript,
        unit_id: &str,
        suggestion_id: &str,
        suggested_text: &str,
    ) -> UtResult<SelectiveUndoReceipt> {
        tr.validate()?;
        if suggestion_id.trim().is_empty() || self.suggestions.contains_key(suggestion_id) {
            return Err(UtError::Usage(
                "Choose a unique non-empty suggestion ID.".into(),
            ));
        }
        if suggested_text.trim().is_empty()
            || suggested_text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(UtError::Usage(
                "Choose non-empty caption wording without control characters.".into(),
            ));
        }
        let idx = tr
            .units
            .iter()
            .position(|u| u.id == unit_id && u.kind == Kind::Speech)
            .ok_or_else(|| UtError::Usage("Select an editable speech caption.".into()))?;
        let state = self
            .units
            .entry(unit_id.to_string())
            .or_insert(UnitRevisionState {
                text_revision: 0,
                timing_revision: 0,
                ambiguous_identity: false,
            });
        if state.ambiguous_identity {
            return Err(UtError::Usage(
                "Cannot attach a reversible suggestion to a split or ambiguous caption.".into(),
            ));
        }
        let previous = tr.units[idx].clone();
        tr.units[idx].text = suggested_text.to_string();
        tr.units[idx].words.clear();
        tr.units[idx].confidence = 0.0;
        if let Err(err) = tr.validate() {
            tr.units[idx] = previous;
            return Err(err);
        }
        state.text_revision += 1;
        let rev = state.text_revision;
        self.suggestions.insert(
            suggestion_id.to_string(),
            CaptionSuggestionRecord {
                suggestion_id: suggestion_id.to_string(),
                unit_id: unit_id.to_string(),
                before_text: previous.text,
                suggested_text: suggested_text.to_string(),
                applied_text_revision: rev,
                undone: false,
            },
        );
        Ok(SelectiveUndoReceipt {
            suggestion_id: suggestion_id.to_string(),
            unit_id: unit_id.to_string(),
            target_revision: rev,
            fields_requested: vec![CaptionField::Text],
            status: SelectiveUndoStatus::Applied,
            detail: "Applied caption wording suggestion.".into(),
        })
    }

    pub fn retime_cue(
        &mut self,
        tr: &mut Transcript,
        unit_id: &str,
        start_ms: u64,
        end_ms: u64,
    ) -> UtResult<()> {
        tr.validate()?;
        let idx = tr
            .units
            .iter()
            .position(|u| u.id == unit_id)
            .ok_or_else(|| UtError::Usage("Select an existing caption cue.".into()))?;
        let previous = tr.units[idx].clone();
        tr.units[idx].start_ms = start_ms;
        tr.units[idx].end_ms = end_ms;
        tr.units[idx].words.clear();
        if let Err(err) = tr.validate() {
            tr.units[idx] = previous;
            return Err(err);
        }
        self.units
            .entry(unit_id.to_string())
            .and_modify(|s| s.timing_revision += 1)
            .or_insert(UnitRevisionState {
                text_revision: 0,
                timing_revision: 1,
                ambiguous_identity: false,
            });
        Ok(())
    }

    pub fn edit_cue_text(
        &mut self,
        tr: &mut Transcript,
        unit_id: &str,
        new_text: &str,
    ) -> UtResult<()> {
        tr.validate()?;
        let idx = tr
            .units
            .iter()
            .position(|u| u.id == unit_id && u.kind == Kind::Speech)
            .ok_or_else(|| UtError::Usage("Select an editable speech caption.".into()))?;
        if new_text.trim().is_empty()
            || new_text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            return Err(UtError::Usage(
                "Keep non-empty spoken wording in the caption.".into(),
            ));
        }
        let previous = tr.units[idx].clone();
        tr.units[idx].text = new_text.to_string();
        tr.units[idx].words.clear();
        tr.units[idx].confidence = 0.0;
        if let Err(err) = tr.validate() {
            tr.units[idx] = previous;
            return Err(err);
        }
        self.units
            .entry(unit_id.to_string())
            .and_modify(|s| s.text_revision += 1)
            .or_insert(UnitRevisionState {
                text_revision: 1,
                timing_revision: 0,
                ambiguous_identity: false,
            });
        Ok(())
    }

    /// Mark a split or merged cue ID as ambiguous so selective undo never guesses lineage.
    pub fn record_split(&mut self, tr_after: &Transcript, split_unit_id: &str) {
        self.units
            .entry(split_unit_id.to_string())
            .and_modify(|s| s.ambiguous_identity = true)
            .or_insert(UnitRevisionState {
                text_revision: 0,
                timing_revision: 0,
                ambiguous_identity: true,
            });
        for unit in &tr_after.units {
            self.units
                .entry(unit.id.clone())
                .or_insert(UnitRevisionState {
                    text_revision: 0,
                    timing_revision: 0,
                    ambiguous_identity: true,
                });
        }
    }

    fn evaluate_undo(
        &self,
        tr: &Transcript,
        suggestion_id: &str,
    ) -> (SelectiveUndoReceipt, Option<UndoTarget>) {
        let Some(record) = self.suggestions.get(suggestion_id) else {
            return (
                SelectiveUndoReceipt {
                    suggestion_id: suggestion_id.to_string(),
                    unit_id: String::new(),
                    target_revision: 0,
                    fields_requested: vec![CaptionField::Text],
                    status: SelectiveUndoStatus::Unsupported,
                    detail: "Cannot verify field ownership without active session suggestion history (for example, after restart).".into(),
                },
                None,
            );
        };
        let state = self.units.get(&record.unit_id);
        let current_rev = state.map_or(0, |s| s.text_revision);
        if record.undone {
            return (
                SelectiveUndoReceipt {
                    suggestion_id: record.suggestion_id.clone(),
                    unit_id: record.unit_id.clone(),
                    target_revision: current_rev,
                    fields_requested: vec![CaptionField::Text],
                    status: SelectiveUndoStatus::AlreadyApplied,
                    detail: "Suggestion was already undone.".into(),
                },
                None,
            );
        }
        let matches: Vec<(usize, &ut_audio::TranscriptUnit)> = tr
            .units
            .iter()
            .enumerate()
            .filter(|(_, u)| u.id == record.unit_id)
            .collect();
        if matches.len() != 1 || state.is_none_or(|s| s.ambiguous_identity) {
            return (
                SelectiveUndoReceipt {
                    suggestion_id: record.suggestion_id.clone(),
                    unit_id: record.unit_id.clone(),
                    target_revision: current_rev,
                    fields_requested: vec![CaptionField::Text],
                    status: SelectiveUndoStatus::Conflict,
                    detail: "Cue identity changed or was split; refusing to guess field ownership."
                        .into(),
                },
                None,
            );
        }
        let (idx, unit) = matches[0];
        if unit.kind != Kind::Speech
            || current_rev != record.applied_text_revision
            || unit.text != record.suggested_text
        {
            return (
                SelectiveUndoReceipt {
                    suggestion_id: record.suggestion_id.clone(),
                    unit_id: record.unit_id.clone(),
                    target_revision: current_rev,
                    fields_requested: vec![CaptionField::Text],
                    status: SelectiveUndoStatus::Conflict,
                    detail: "A later edit modified this cue's text; selective undo cancelled."
                        .into(),
                },
                None,
            );
        }
        (
            SelectiveUndoReceipt {
                suggestion_id: record.suggestion_id.clone(),
                unit_id: record.unit_id.clone(),
                target_revision: current_rev,
                fields_requested: vec![CaptionField::Text],
                status: SelectiveUndoStatus::Applied,
                detail: "Reverted only the suggested wording while preserving cue timing and other edits.".into(),
            },
            Some(UndoTarget {
                idx,
                before_text: record.before_text.clone(),
                timing_ms: (unit.start_ms, unit.end_ms),
            }),
        )
    }

    pub fn preview_selective_undo(
        &self,
        tr: &Transcript,
        suggestion_id: &str,
    ) -> SelectiveUndoPreview {
        let (receipt, candidate) = self.evaluate_undo(tr, suggestion_id);
        match candidate {
            Some(target) => SelectiveUndoPreview {
                receipt,
                before_text: tr.units[target.idx].text.clone(),
                after_text: target.before_text,
                timing_ms: target.timing_ms,
                can_apply: true,
            },
            None => SelectiveUndoPreview {
                receipt,
                before_text: String::new(),
                after_text: String::new(),
                timing_ms: (0, 0),
                can_apply: false,
            },
        }
    }

    pub fn apply_selective_undo(
        &mut self,
        tr: &mut Transcript,
        suggestion_id: &str,
    ) -> SelectiveUndoReceipt {
        let (mut receipt, candidate) = self.evaluate_undo(tr, suggestion_id);
        let Some(target) = candidate else {
            return receipt;
        };
        if tr.validate().is_err() {
            receipt.status = SelectiveUndoStatus::Conflict;
            receipt.detail =
                "Transcript failed validation before selective undo; wrote nothing.".into();
            return receipt;
        }
        let previous = tr.units[target.idx].clone();
        tr.units[target.idx].text = target.before_text;
        tr.units[target.idx].words.clear();
        tr.units[target.idx].confidence = 0.0;
        if tr.validate().is_err() {
            tr.units[target.idx] = previous;
            receipt.status = SelectiveUndoStatus::Conflict;
            receipt.detail =
                "Reverting wording would invalidate the transcript; wrote nothing.".into();
            return receipt;
        }
        if let Some(state) = self.units.get_mut(&receipt.unit_id) {
            state.text_revision += 1;
            receipt.target_revision = state.text_revision;
        }
        if let Some(rec) = self.suggestions.get_mut(suggestion_id) {
            rec.undone = true;
        }
        receipt
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_audio::asr::{TimedSpeech, transcript_from_speech};

    fn sample() -> Transcript {
        let rows = [
            (0, 60, "Mary"),
            (60, 700, "Hello!"),
            (800, 1100, ""),
            (1500, 2500, "Thank you."),
        ];
        transcript_from_speech(
            rows.into_iter()
                .map(|(start_ms, end_ms, text)| TimedSpeech {
                    start_ms,
                    end_ms,
                    text: text.into(),
                })
                .collect(),
            "en",
            2500,
        )
        .expect("fixture")
    }
    fn options() -> Settings {
        Settings {
            source: "en".into(),
            target: "de".into(),
            project: "room".into(),
            backend: "fake".into(),
            glossary: None,
            style: StyleProfile::default_for("de"),
        }
    }
    fn run(review: &Review, tr: &Transcript, options: &Settings) -> Review {
        review
            .update(tr, options, &CancelToken::new(), |_, text| {
                Ok((format!("Translated {text}"), vec![]))
            })
            .expect("updated")
    }

    #[test]
    fn splitting_reuses_shifted_translations_without_reusing_the_old_timing() {
        let mut tr = sample();
        tr.units[1].text = "Hello! Come in.".into();
        tr.units[1].speaker = Some("Alex".into());
        let old = run(&Review::default(), &tr, &options());
        let (a, b, time) = suggest_split(&tr.units[1]).expect("valid split fixture");
        assert_eq!((&*a, &*b), ("Hello!", "Come in."));
        let next = split(&tr, 1, &a, &b, time).expect("valid split fixture");
        assert!(
            old.export(&next, &options(), true, SubtitleMode::PreserveCues, "srt")
                .is_err()
        );
        let new = run(&old, &next, &options());
        assert_eq!((new.updated, new.reused), (2, 2));
        assert_eq!(next.units[1].start_ms, 60);
        assert_eq!(next.units[2].end_ms, 700);
        assert_eq!(next.units[2].speaker, tr.units[1].speaker);
        assert_eq!(next.units[3..], tr.units[2..]);
        let (vtt, _) = new
            .export(&next, &options(), true, SubtitleMode::PreserveCues, "vtt")
            .expect("valid split fixture");
        let cues = parse_webvtt(&vtt);
        assert_eq!(cues[1].end_ms, time);
        assert_eq!(cues[2].start_ms, time);
        assert_eq!(cues[2].lines[0], b);
    }

    #[test]
    fn suggest_the_gap_only_when_the_sound_and_words_align() {
        let mut unit = sample().units[1].clone();
        unit.text = "Hello! Wait.".into();
        unit.words = [("Hello!", 60, 210), ("Wait.", 250, 700)]
            .into_iter()
            .map(|(text, start_ms, end_ms)| ut_audio::asr::AsrWord {
                text: text.into(),
                start_ms,
                end_ms,
                speaker: None,
                confidence: 1.0,
            })
            .collect();
        assert_eq!(suggest_split(&unit).expect("word gap").2, 230);
        unit.words[0].text = "Hi!".into();
        assert_ne!(suggest_split(&unit).expect("fallback").2, 230);
    }

    #[test]
    fn only_split_inside_speech_without_losing_or_breaking_characters() {
        let mut tr = sample();
        for (index, a, b, t) in [
            (0, "M", "ary", 0),
            (0, "M", "ary", 60),
            (0, "M", "ry", 20),
            (0, "", "Mary", 30),
            (2, "a", "b", 900),
            (999, "A", "B", 1),
        ] {
            assert!(split(&tr, index, a, b, t).is_err());
        }
        tr.units[0].text = "A\u{301}字。明天".into();
        assert!(split(&tr, 0, "A", "\u{301}字。明天", 30).is_err());
        let (a, b, t) = suggest_split(&tr.units[0]).expect("valid split fixture");
        assert_eq!(&b, "明天");
        assert!(split(&tr, 0, &a, &b, t).is_ok());
        tr.units[0].text = "أهلا بك".into();
        assert_eq!(
            suggest_split(&tr.units[0]).expect("valid split fixture").1,
            "بك"
        );
        tr.units[0].end_ms = 1;
        assert!(suggest_split(&tr.units[0]).is_err());
    }

    #[test]
    fn one_change_reuses_only_unchanged_lines_and_scopes_to_effective_settings() {
        let mut tr = sample();
        let mut opts = options();
        let first = run(&Review::default(), &tr, &opts);
        assert_eq!((first.updated, first.reused), (3, 0));
        tr.units[0].text = "Mara".into();
        let once = first
            .update(&tr, &opts, &CancelToken::new(), |_, s| {
                assert_eq!(s, "Mara");
                Ok(("Mara corrected".into(), vec![]))
            })
            .expect("correction");
        assert_eq!((once.updated, once.reused), (1, 2));
        assert!(
            first
                .export(&tr, &opts, true, SubtitleMode::PreserveCues, "vtt")
                .is_err()
        );
        let (vtt, _) = once
            .export(&tr, &opts, true, SubtitleMode::ResegmentTurns, "vtt")
            .expect("review");
        let cues = parse_webvtt(&vtt);
        assert_eq!(cues.len(), 4);
        assert_eq!(cues[0].lines, ["Mara", "Mara corrected"]);
        assert_eq!(cues[2].lines, ["[inaudible]", "[inaudible]"]);
        assert_eq!(cues[3].start_ms, 1500);
        assert!(!vtt.contains("Mary"));
        assert_eq!(run(&once, &tr, &opts).updated, 0);
        for i in 0..6 {
            let mut other = opts.clone();
            match i {
                0 => other.target = "fr".into(),
                1 => other.project.push('2'),
                2 => other.backend = "fake:expand".into(),
                3 => other.source = "fr".into(),
                4 => other.glossary = Some(Glossary::default()),
                _ => other.style = StyleProfile::default_for("fr"),
            }
            assert_eq!(run(&once, &tr, &other).updated, 3);
            assert!(
                once.export(&tr, &other, false, SubtitleMode::PreserveCues, "srt")
                    .is_err()
            );
        }
        tr.recording_sha256 = Some(sha256_bytes(b"new recording"));
        assert_eq!(run(&once, &tr, &opts).updated, 3);
        tr.demo = true;
        opts.backend = "real".into();
        assert!(opts.resolve(&tr).is_err());
    }

    #[test]
    fn cancellation_and_failure_leave_last_complete_review_recoverable() {
        let tr = sample();
        let opts = options();
        let original = run(&Review::default(), &tr, &opts);
        let mut edited = tr.clone();
        edited.units[0].text = "Mara".into();
        edited.units[1].text = "Later".into();
        let token = CancelToken::new();
        assert!(
            original
                .update(&edited, &opts, &token, |_, s| if s == "Later" {
                    Err(UtError::Worker("failed".into()))
                } else {
                    Ok(("partial".into(), vec![]))
                })
                .is_err()
        );
        assert!(
            original
                .update(&edited, &opts, &token, |_, _| Ok((" ".into(), vec![])))
                .is_err()
        );
        assert!(matches!(
            original.update(&edited, &opts, &token, |_, _| {
                token.cancel();
                Ok(("partial".into(), vec![]))
            }),
            Err(UtError::Cancelled)
        ));
        assert_eq!(run(&original, &tr, &opts).updated, 0);
        assert_eq!(original.line(0).expect("original").text, "Translated Mary");
        assert!(
            original
                .export(&tr, &opts, false, SubtitleMode::PreserveCues, "wav")
                .is_err()
        );
    }

    #[test]
    fn plain_text_stays_inside_its_interval_even_for_very_short_cues() {
        let mut tr = sample();
        tr.units[0].text = "<b>Mary & Jo</b> --> ".repeat(12);
        tr.units[0].speaker = Some("A> <v Other".into());
        let review = Review::default()
            .update(&tr, &options(), &CancelToken::new(), |_, _| {
                Ok(("A\n\n00:00.000 --> 00:00.400\n<b>no</b>".into(), vec![]))
            })
            .expect("model");
        for ext in ["vtt", "srt"] {
            let (out, _) = review
                .export(&tr, &options(), false, SubtitleMode::PreserveCues, ext)
                .expect("safe");
            assert_eq!(out.matches("-->").count(), 4);
            assert!(!out.contains("<b>") && !out.contains("<v Other"));
            let (out, _) = original(&tr, SubtitleMode::ResegmentTurns, ext).expect("source");
            assert_eq!(out.matches("-->").count(), 4);
            let cues = if ext == "vtt" {
                parse_webvtt(&out)
            } else {
                parse_srt(&out)
            };
            assert_eq!(
                (cues[0].start_ms, cues[0].end_ms, cues[1].start_ms),
                (0, 60, 60)
            );
            assert!(cues[0].lines.join(" ").contains("<b>Mary & Jo</b>"));
        }
    }

    #[test]
    fn malformed_imports_fail_before_use_and_old_transcripts_still_open() {
        use ut_audio::AsrWord;
        let tr = sample();
        let path =
            std::env::temp_dir().join(format!("{}.ut-transcript.json", JobId::new().as_str()));
        let mut legacy = serde_json::to_value(&tr).expect("json");
        legacy.as_object_mut().expect("object").remove("demo");
        fs::write(&path, legacy.to_string()).expect("legacy");
        let (old, digest) = load(&path).expect("old");
        assert_eq!(old.units, tr.units);
        assert_eq!(digest, sha256_file(&path).expect("hash"));
        assert!(old.recording_sha256.is_none());
        for i in 0..11 {
            let mut bad = tr.clone();
            match i {
                0 => bad.units[1].id = tr.units[0].id.clone(),
                1 => bad.units[1].start_ms = 5,
                2 => bad.units[0].end_ms = 0,
                3 => bad.duration_ms = 1500,
                4 => bad.units[2].text = "hidden".into(),
                5 => bad.units[0].speaker = Some("speaker\n\ninjection".into()),
                6 => bad.units[0].confidence = 1.1,
                7 => bad.units[0].words.push(AsrWord {
                    text: "Mary".into(),
                    start_ms: 10,
                    end_ms: 2000,
                    confidence: 0.5,
                    speaker: None,
                }),
                8 => bad.recording_sha256 = Some(ContentHash("".into())),
                9 => bad.units[0].text = "\0".into(),
                _ => bad.units[3].text = "invented words".into(),
            }
            assert!(encode(&bad).is_err(), "case {i}");
            fs::write(&path, serde_json::to_vec(&bad).expect("serialize")).expect("write");
            assert!(load(&path).is_err());
            assert!(inspect_file(&path, &OoxmlPolicy::default()).is_err());
            assert!(identify_file(&path).is_err());
        }
        let mut overlap = tr;
        overlap.units[1].start_ms = 50;
        overlap.units[1].has_overlap = true;
        assert!(encode(&overlap).is_ok());
        File::create(&path)
            .expect("large")
            .set_len(LIMIT + 1)
            .expect("size");
        assert!(
            matches!(load(&path),Err(UtError::UnsupportedInput{code,..}) if code=="TRANSCRIPT_TOO_LARGE")
        );
        fs::remove_file(&path).expect("cleanup");
    }

    fn three_cue_clip() -> Transcript {
        use ut_audio::asr::TranscriptUnit;
        let units = [
            ("cue-1", 100, 900, "First cue original."),
            ("cue-2", 1100, 1900, "Mara pays 12 euros."),
            ("cue-3", 2100, 2900, "Platform 4 closes soon."),
        ]
        .into_iter()
        .map(|(id, start_ms, end_ms, text)| TranscriptUnit {
            id: id.into(),
            start_ms,
            end_ms,
            kind: Kind::Speech,
            text: text.into(),
            speaker: None,
            has_overlap: false,
            confidence: 0.9,
            words: Vec::new(),
            alternatives: Vec::new(),
        })
        .collect();
        Transcript {
            recording_sha256: Some(sha256_bytes(b"synthetic-three-cue-wav")),
            demo: false,
            source_lang: "en".into(),
            duration_ms: 3200,
            units,
            warnings: vec![Warning {
                code: WarningCode::AmbiguousSlashDate,
                severity: Severity::Info,
                locator: None,
                message: "Unrelated warning preserved.".into(),
                detail: None,
            }],
        }
    }

    fn compare_vtt_against_baseline(actual_vtt: &str, expected_vtt: &str) -> Result<(), String> {
        let actual_cues = parse_webvtt(actual_vtt);
        let expected_cues = parse_webvtt(expected_vtt);
        if actual_cues.len() != expected_cues.len() {
            return Err(format!(
                "Cue count mismatch: actual={} expected={}",
                actual_cues.len(),
                expected_cues.len()
            ));
        }
        for (i, (a, e)) in actual_cues.iter().zip(&expected_cues).enumerate() {
            if (a.start_ms, a.end_ms, &a.lines) != (e.start_ms, e.end_ms, &e.lines) {
                return Err(format!(
                    "Cue {} mismatch: actual=({}..{}, {:?}) expected=({}..{}, {:?})",
                    i + 1,
                    a.start_ms,
                    a.end_ms,
                    a.lines,
                    e.start_ms,
                    e.end_ms,
                    e.lines
                ));
            }
        }
        Ok(())
    }

    #[test]
    fn selective_caption_undo_preserves_retimed_cues_and_catches_planted_timing_rollback() {
        let original_tr = three_cue_clip();
        let original_digest = sha256_bytes(&encode(&original_tr).expect("encode"));
        let mut working = original_tr.clone();
        let mut ledger = CaptionEditLedger::new(&working);

        // Apply deterministic suggestion to cue-2, independently retime cue-2, and edit cue-3.
        let applied = ledger
            .apply_suggestion(&mut working, "cue-2", "sugg-1", "Nora pays 12 euros.")
            .expect("apply suggestion");
        assert_eq!(applied.status, SelectiveUndoStatus::Applied);
        ledger
            .retime_cue(&mut working, "cue-2", 1150, 2050)
            .expect("retime cue-2");
        ledger
            .edit_cue_text(&mut working, "cue-3", "Platform 7 closes soon.")
            .expect("edit cue-3");

        // Preview and cancel must change nothing.
        let before_preview = encode(&working).expect("encode before preview");
        let preview = ledger.preview_selective_undo(&working, "sugg-1");
        assert!(preview.can_apply);
        assert_eq!(preview.before_text, "Nora pays 12 euros.");
        assert_eq!(preview.after_text, "Mara pays 12 euros.");
        assert_eq!(preview.timing_ms, (1150, 2050));
        assert_eq!(
            encode(&working).expect("encode after preview"),
            before_preview
        );

        // Apply selective undo and verify only cue-2's text reverted.
        let receipt = ledger.apply_selective_undo(&mut working, "sugg-1");
        assert_eq!(receipt.status, SelectiveUndoStatus::Applied);
        assert_eq!(receipt.unit_id, "cue-2");
        assert_eq!(receipt.fields_requested, vec![CaptionField::Text]);
        assert_eq!(
            working
                .units
                .iter()
                .map(|u| u.id.as_str())
                .collect::<Vec<_>>(),
            ["cue-1", "cue-2", "cue-3"]
        );
        assert_eq!(working.units[1].text, "Mara pays 12 euros.");
        assert_eq!(
            (working.units[1].start_ms, working.units[1].end_ms),
            (1150, 2050)
        );
        assert_eq!(working.units[2].text, "Platform 7 closes soon.");
        assert_eq!(working.warnings, original_tr.warnings);
        assert_eq!(
            sha256_bytes(&encode(&original_tr).expect("orig")),
            original_digest
        );

        // Hand-authored expected WebVTT independent of the edit code.
        let expected_vtt = "\
WEBVTT

00:00:00.100 --> 00:00:00.900
First cue original.

00:00:01.150 --> 00:00:02.050
Mara pays 12 euros.

00:00:02.100 --> 00:00:02.900
Platform 7 closes soon.
";
        let (actual_vtt, _) =
            original(&working, SubtitleMode::PreserveCues, "vtt").expect("export vtt");
        compare_vtt_against_baseline(&actual_vtt, expected_vtt)
            .expect("exported WebVTT matches baseline");

        // Reopen saved edit from JSON and confirm exact timing & text survived.
        let path = std::env::temp_dir().join(format!(
            "selective-undo-{}.ut-transcript.json",
            JobId::new().as_str()
        ));
        fs::write(&path, encode(&working).expect("encode saved")).expect("write");
        let (reopened, _) = load(&path).expect("reload");
        let (reopened_vtt, _) =
            original(&reopened, SubtitleMode::PreserveCues, "vtt").expect("reopened vtt");
        compare_vtt_against_baseline(&reopened_vtt, expected_vtt)
            .expect("reopened WebVTT matches baseline");

        // Meta-check: a planted silent timing rollback parses as valid WebVTT and MUST fail comparison.
        let planted_wrong_vtt = expected_vtt.replace(
            "00:00:01.150 --> 00:00:02.050",
            "00:00:01.100 --> 00:00:01.900",
        );
        assert!(!parse_webvtt(&planted_wrong_vtt).is_empty());
        assert!(compare_vtt_against_baseline(&planted_wrong_vtt, expected_vtt).is_err());

        // Repeated request must report AlreadyApplied and write nothing.
        let before_repeat = encode(&working).expect("encode");
        let repeat = ledger.apply_selective_undo(&mut working, "sugg-1");
        assert_eq!(repeat.status, SelectiveUndoStatus::AlreadyApplied);
        assert_eq!(encode(&working).expect("after repeat"), before_repeat);

        // Restart loses in-memory field ledger -> fresh ledger refuses with Unsupported and writes nothing.
        let mut restarted_ledger = CaptionEditLedger::new(&reopened);
        let restarted = restarted_ledger.apply_selective_undo(&mut working, "sugg-1");
        assert_eq!(restarted.status, SelectiveUndoStatus::Unsupported);
        assert_eq!(encode(&working).expect("after restart"), before_repeat);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn selective_caption_undo_refuses_later_human_roundtrip_and_split_ambiguity() {
        // Case A: human edits away and back to the exact suggested string -> Conflict!
        let mut tr_roundtrip = three_cue_clip();
        let mut ledger_a = CaptionEditLedger::new(&tr_roundtrip);
        ledger_a
            .apply_suggestion(&mut tr_roundtrip, "cue-2", "sugg-a", "Nora pays 12 euros.")
            .expect("apply");
        ledger_a
            .edit_cue_text(&mut tr_roundtrip, "cue-2", "Someone pays 12 euros.")
            .expect("edit away");
        ledger_a
            .edit_cue_text(&mut tr_roundtrip, "cue-2", "Nora pays 12 euros.")
            .expect("edit back to same displayed text");
        let snapshot_a = encode(&tr_roundtrip).expect("snapshot a");
        let conflict_a = ledger_a.apply_selective_undo(&mut tr_roundtrip, "sugg-a");
        assert_eq!(conflict_a.status, SelectiveUndoStatus::Conflict);
        assert_eq!(encode(&tr_roundtrip).expect("unchanged a"), snapshot_a);

        // Case B: cue is split (ambiguous identity) -> Conflict!
        let mut tr_split = three_cue_clip();
        let mut ledger_b = CaptionEditLedger::new(&tr_split);
        ledger_b
            .apply_suggestion(&mut tr_split, "cue-2", "sugg-b", "Nora pays. Wait.")
            .expect("apply");
        let mut split_tr = split(&tr_split, 1, "Nora pays.", "Wait.", 1500).expect("split");
        ledger_b.record_split(&split_tr, "cue-2");
        let snapshot_b = encode(&split_tr).expect("snapshot b");
        let conflict_b = ledger_b.apply_selective_undo(&mut split_tr, "sugg-b");
        assert_eq!(conflict_b.status, SelectiveUndoStatus::Conflict);
        assert_eq!(encode(&split_tr).expect("unchanged b"), snapshot_b);
    }
}
