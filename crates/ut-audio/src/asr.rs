use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use ut_core::{Locator, Severity, UtError, UtResult, Warning, WarningCode};

use crate::ingest::{TARGET_SAMPLE_RATE, write_wav_16k_mono};
use crate::vad::{VadEngine, VadSpanKind};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrWord {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confidence: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsrSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub avg_logprob: f32,
    pub compression_ratio: f32,
    pub words: Vec<AsrWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiarizationSpan {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptUnitKind {
    Speech,
    Inaudible,
    Silence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptUnit {
    pub id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub kind: TranscriptUnitKind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    pub has_overlap: bool,
    pub confidence: f32,
    pub words: Vec<AsrWord>,
    /// Other readings of this span. The unit text stays the reading in use.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<UnitAlternative>,
}

pub const MAX_ALTERNATIVES: usize = 4;

/// A second reading of the same span, such as "bag" where the unit says "bank".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitAlternative {
    pub text: String,
    /// Where the reading came from, for example "earlier pass".
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transcript {
    /// Digest of the recording, never a path or permission to open one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_sha256: Option<ut_core::ContentHash>,
    #[serde(default)]
    pub demo: bool,
    pub source_lang: String,
    pub duration_ms: u64,
    pub units: Vec<TranscriptUnit>,
    pub warnings: Vec<Warning>,
}

impl Transcript {
    pub fn validate(&self) -> UtResult<()> {
        use TranscriptUnitKind::*;
        let invalid = |message: String| UtError::UnsupportedInput {
            code: "INVALID_TRANSCRIPT".into(),
            message,
        };
        ut_core::validate_lang_code(&self.source_lang, true)?;
        if self.duration_ms == 0
            || self.duration_ms > 86_400_000
            || self.units.len() > 16385
            || self
                .recording_sha256
                .as_ref()
                .is_some_and(|h| !h.is_valid_sha256_hex())
        {
            return Err(invalid("Check the audio digest and duration. Use up to 24 hours and 16,385 intervals per transcript.".into()));
        }
        let label = |s: &str| s.len() <= 256 && !s.chars().any(char::is_control);
        let mut seen = std::collections::HashSet::new();
        let mut previous_start = 0;
        let mut last_end = 0;
        for (i, u) in self.units.iter().enumerate() {
            let bad = || {
                invalid(format!(
                    "Check interval {} for duplicate IDs, timing, text or invalid word data.",
                    i + 1
                ))
            };
            if !label(&u.id)
                || u.id.trim().is_empty()
                || !seen.insert(&u.id)
                || u.start_ms < previous_start
                || (u.start_ms < last_end && !u.has_overlap)
                || u.end_ms <= u.start_ms
                || u.end_ms > self.duration_ms
                || !(0.0..=1.0).contains(&u.confidence)
                || !u.speaker.as_deref().is_none_or(label)
                || u.text.len() > 16384
                || u.text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                || (u.kind != Speech && !(u.words.is_empty() && u.alternatives.is_empty()))
                || u.alternatives.len() > MAX_ALTERNATIVES
                || u.alternatives.iter().any(|a| {
                    a.text.trim().is_empty()
                        || a.text.len() > 16384
                        || a.text
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                        || a.source.trim().is_empty()
                        || !label(&a.source)
                        || a.confidence.is_some_and(|c| !(0.0..=1.0).contains(&c))
                })
                || match u.kind {
                    Silence => !u.text.is_empty(),
                    Inaudible => !matches!(u.text.as_str(), "" | "[inaudible]"),
                    Speech => u.text.trim().is_empty(),
                }
            {
                return Err(bad());
            }
            for word in &u.words {
                if word.start_ms < u.start_ms
                    || word.end_ms <= word.start_ms
                    || word.end_ms > u.end_ms
                    || !(0.0..=1.0).contains(&word.confidence)
                    || !word.speaker.as_deref().is_none_or(label)
                    || word.text.chars().any(char::is_control)
                {
                    return Err(bad());
                }
            }
            previous_start = u.start_ms;
            last_end = last_end.max(u.end_ms);
        }
        Ok(())
    }
}

/// Pluggable ASR trait (transcription only — arbitrary target languages always route through UT's text MT engine!).
pub trait AsrBackend {
    fn transcribe_span(
        &mut self,
        samples_16k: &[f32],
        span_offset_ms: u64,
        source_lang: Option<&str>,
    ) -> UtResult<Vec<AsrSegment>>;
}

/// Deterministic offline fake ASR backend for Wave 3 testing (supports simulating silence hallucinations & muffled spans).
pub struct FakeAsrBackend {
    pub scripted_phrases: Vec<String>,
    pub simulate_muffled: bool,
    pub simulate_whisper_hallucination: bool,
    idx: usize,
}

impl FakeAsrBackend {
    pub fn new(phrases: Vec<String>) -> Self {
        Self {
            scripted_phrases: phrases,
            simulate_muffled: false,
            simulate_whisper_hallucination: false,
            idx: 0,
        }
    }
}

impl AsrBackend for FakeAsrBackend {
    fn transcribe_span(
        &mut self,
        samples_16k: &[f32],
        span_offset_ms: u64,
        _source_lang: Option<&str>,
    ) -> UtResult<Vec<AsrSegment>> {
        let dur_ms = ((samples_16k.len() as u64) * 1000) / TARGET_SAMPLE_RATE as u64;
        if self.simulate_muffled {
            return Ok(Vec::new());
        }
        if self.simulate_whisper_hallucination {
            return Ok(vec![AsrSegment {
                start_ms: span_offset_ms,
                end_ms: span_offset_ms + dur_ms,
                text: "Thank you for watching! Subtitles by the Amara.org community.".into(),
                avg_logprob: -1.45,
                compression_ratio: 2.9,
                words: Vec::new(),
            }]);
        }
        let phrase = self
            .scripted_phrases
            .get(self.idx)
            .cloned()
            .unwrap_or_else(|| format!("Spoken segment {}", self.idx + 1));
        self.idx += 1;

        let raw_words: Vec<&str> = phrase.split_whitespace().collect();
        let step = if raw_words.is_empty() {
            dur_ms
        } else {
            (dur_ms / raw_words.len() as u64).max(1)
        };
        let words: Vec<AsrWord> = raw_words
            .iter()
            .enumerate()
            .map(|(i, w)| AsrWord {
                text: (*w).to_string(),
                start_ms: span_offset_ms + i as u64 * step,
                end_ms: (span_offset_ms + (i as u64 + 1) * step).min(span_offset_ms + dur_ms),
                confidence: 0.94,
                speaker: None,
            })
            .collect();

        Ok(vec![AsrSegment {
            start_ms: span_offset_ms,
            end_ms: span_offset_ms + dur_ms,
            text: phrase,
            avg_logprob: -0.18,
            compression_ratio: 1.3,
            words,
        }])
    }
}

/// Out-of-process `whisper-cli` ASR backend enforcing `-mc 0` (`condition_on_previous_text=false`)
/// and NEVER invoking Whisper's broken/EN-only `--translate` flag.
pub struct WhisperCppCliBackend {
    pub whisper_bin: PathBuf,
    pub model_path: PathBuf,
}

impl WhisperCppCliBackend {
    pub fn new(model_path: PathBuf) -> UtResult<Self> {
        if !model_path.exists() {
            return Err(UtError::ModelNotInstalled(format!(
                "Whisper GGML model not found at '{}'",
                model_path.display()
            )));
        }
        let whisper_bin = std::env::var_os("UT_WHISPER_CLI")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("whisper-cli"));
        Ok(Self {
            whisper_bin,
            model_path,
        })
    }
}

impl AsrBackend for WhisperCppCliBackend {
    fn transcribe_span(
        &mut self,
        samples_16k: &[f32],
        span_offset_ms: u64,
        source_lang: Option<&str>,
    ) -> UtResult<Vec<AsrSegment>> {
        let tmp_wav =
            std::env::temp_dir().join(format!("ut_asr_span_{}.wav", ut_core::csprng_hex(16)));
        struct WavCleanup(PathBuf);
        impl Drop for WavCleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let _cleanup = WavCleanup(tmp_wav.clone());
        write_wav_16k_mono(&tmp_wav, samples_16k)?;

        let mut cmd = Command::new(&self.whisper_bin);
        cmd.arg("-m")
            .arg(&self.model_path)
            .arg("-f")
            .arg(&tmp_wav)
            .arg("-mc")
            .arg("0") // disable condition_on_previous_text to prevent hallucination loops
            .arg("-nt")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(lang) = source_lang {
            cmd.arg("-l").arg(lang);
        }

        let output = cmd.output().map_err(|e| {
            UtError::ModelNotInstalled(format!(
                "Failed to run '{}' ({e}). Install whisper.cpp or set UT_WHISPER_CLI.",
                self.whisper_bin.display()
            ))
        })?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(UtError::Worker(format!(
                "whisper-cli exited with {}: {}",
                output.status,
                err.trim()
            )));
        }

        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let dur_ms = ((samples_16k.len() as u64) * 1000) / TARGET_SAMPLE_RATE as u64;
        if text.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![AsrSegment {
            start_ms: span_offset_ms,
            end_ms: span_offset_ms + dur_ms,
            text,
            avg_logprob: -0.3,
            compression_ratio: estimate_repetition_ratio(&String::from_utf8_lossy(&output.stdout)),
            words: Vec::new(),
        }])
    }
}

/// Run front-end VAD -> ASR on speech spans ONLY -> hallucination/entropy rejection -> explicit `[inaudible]` marking.
pub fn transcribe_pcm_with_guardrails<V: VadEngine + ?Sized, A: AsrBackend + ?Sized>(
    samples_16k: &[f32],
    source_lang: &str,
    vad: &V,
    asr: &mut A,
) -> UtResult<Transcript> {
    let duration_ms = ((samples_16k.len() as u64) * 1000) / TARGET_SAMPLE_RATE as u64;
    let spans = vad.segment(samples_16k);
    let mut units = Vec::new();
    let mut warnings = Vec::new();
    let mut idx = 0usize;

    for span in spans {
        if span.kind == VadSpanKind::Silence {
            idx += 1;
            units.push(TranscriptUnit {
                id: format!("u-{idx:04}"),
                start_ms: span.start_ms,
                end_ms: span.end_ms,
                kind: TranscriptUnitKind::Silence,
                text: String::new(),
                speaker: None,
                has_overlap: false,
                confidence: 1.0,
                words: Vec::new(),
                alternatives: Vec::new(),
            });
            continue;
        }

        let start_sample = ((span.start_ms * TARGET_SAMPLE_RATE as u64) / 1000) as usize;
        let end_sample =
            (((span.end_ms * TARGET_SAMPLE_RATE as u64) / 1000) as usize).min(samples_16k.len());
        if end_sample <= start_sample {
            continue;
        }
        let slice = &samples_16k[start_sample..end_sample];
        let asr_segs = asr.transcribe_span(slice, span.start_ms, Some(source_lang))?;

        let mut kept_any = false;
        for seg in asr_segs {
            let trimmed = seg.text.trim();
            let rep_ratio = seg
                .compression_ratio
                .max(estimate_repetition_ratio(trimmed));
            let is_hallucination = trimmed.is_empty()
                || rep_ratio > 2.4
                || (seg.avg_logprob < -1.0 && looks_like_whisper_hallucination_artifact(trimmed));
            if is_hallucination {
                continue;
            }
            kept_any = true;
            idx += 1;
            let conf = seg.avg_logprob.exp().clamp(0.0, 1.0);
            if seg.avg_logprob < -0.75 {
                warnings.push(Warning {
                    code: WarningCode::LowAsrConfidence,
                    severity: Severity::Warning,
                    locator: Some(audio_locator(seg.start_ms, seg.end_ms)),
                    message: format!("Low ASR confidence ({conf:.2}) on segment '{trimmed}'"),
                    detail: None,
                });
            }
            units.push(TranscriptUnit {
                id: format!("u-{idx:04}"),
                start_ms: seg.start_ms,
                end_ms: seg.end_ms,
                kind: TranscriptUnitKind::Speech,
                text: trimmed.to_string(),
                speaker: None,
                has_overlap: false,
                confidence: conf,
                words: seg.words,
                alternatives: Vec::new(),
            });
        }

        // Honest `[inaudible]` rule: active speech >= 400ms produced empty or rejected hallucination!
        if !kept_any && span.end_ms.saturating_sub(span.start_ms) >= 400 {
            idx += 1;
            warnings.push(Warning {
                code: WarningCode::InaudibleSpan,
                severity: Severity::Warning,
                locator: Some(audio_locator(span.start_ms, span.end_ms)),
                message: format!(
                    "Unintelligible or rejected speech at {}..{} ms marked as [inaudible]",
                    span.start_ms, span.end_ms
                ),
                detail: None,
            });
            units.push(TranscriptUnit {
                id: format!("u-{idx:04}"),
                start_ms: span.start_ms,
                end_ms: span.end_ms,
                kind: TranscriptUnitKind::Inaudible,
                text: "[inaudible]".into(),
                speaker: None,
                has_overlap: false,
                confidence: 0.0,
                words: Vec::new(),
                alternatives: Vec::new(),
            });
        }
    }

    Ok(Transcript {
        recording_sha256: None,
        demo: false,
        source_lang: source_lang.to_string(),
        duration_ms,
        units,
        warnings,
    })
}

/// Assign speakers at **word-level overlap granularity** (never coarse 15s segments) and flag `[overlap]` crosstalk.
pub fn assign_speakers_by_word_overlap(
    transcript: &mut Transcript,
    diarization: &[DiarizationSpan],
) {
    for unit in &mut transcript.units {
        if unit.kind != TranscriptUnitKind::Speech {
            continue;
        }
        let mut active_speakers: HashMap<String, u64> = HashMap::new();
        let mut overlap_detected = false;

        if unit.words.is_empty() {
            for d in diarization {
                let ov = overlap_ms(unit.start_ms, unit.end_ms, d.start_ms, d.end_ms);
                if ov > 0 {
                    *active_speakers.entry(d.speaker.clone()).or_insert(0) += ov;
                }
            }
            if active_speakers.len() > 1 {
                overlap_detected = true;
            }
        } else {
            for word in &mut unit.words {
                let mut best_spk: Option<(String, u64)> = None;
                let mut overlapping_count = 0usize;
                for d in diarization {
                    let ov = overlap_ms(word.start_ms, word.end_ms, d.start_ms, d.end_ms);
                    if ov > 0 {
                        overlapping_count += 1;
                        *active_speakers.entry(d.speaker.clone()).or_insert(0) += ov;
                        if best_spk.as_ref().is_none_or(|(_, best)| ov > *best) {
                            best_spk = Some((d.speaker.clone(), ov));
                        }
                    }
                }
                if overlapping_count > 1 {
                    overlap_detected = true;
                }
                word.speaker = best_spk.map(|(s, _)| s);
            }
        }

        unit.speaker = active_speakers
            .into_iter()
            .max_by_key(|(_, ms)| *ms)
            .map(|(s, _)| s);
        unit.has_overlap = overlap_detected;
        if overlap_detected {
            transcript.warnings.push(Warning {
                code: WarningCode::SpeakerOverlap,
                severity: Severity::Warning,
                locator: Some(audio_locator(unit.start_ms, unit.end_ms)),
                message: "Overlapping speakers (crosstalk) detected — verify attribution".into(),
                detail: None,
            });
        }
    }
}

fn overlap_ms(a_start: u64, a_end: u64, b_start: u64, b_end: u64) -> u64 {
    let s = a_start.max(b_start);
    let e = a_end.min(b_end);
    e.saturating_sub(s)
}

fn estimate_repetition_ratio(text: &str) -> f32 {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() >= 6 {
        let unique: std::collections::HashSet<&str> = words.iter().copied().collect();
        return words.len() as f32 / unique.len().max(1) as f32;
    }
    // Spaceless CJK repetition loop detection using character 3-grams
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() >= 18 {
        let ngrams: Vec<[char; 3]> = chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect();
        let unique: std::collections::HashSet<[char; 3]> = ngrams.iter().copied().collect();
        return ngrams.len() as f32 / unique.len().max(1) as f32;
    }
    1.0
}

fn looks_like_whisper_hallucination_artifact(text: &str) -> bool {
    let l = text.to_ascii_lowercase();
    let artifacts = [
        "thank you for watching",
        "thanks for watching",
        "subtitles by",
        "amara.org",
        "subscribe to my channel",
        "please subscribe",
    ];
    artifacts.iter().any(|p| l.contains(p))
}

fn audio_locator(start_ms: u64, end_ms: u64) -> Locator {
    Locator {
        part_path: "audio".into(),
        timestamp_ms: Some((start_ms, end_ms)),
        display: format!("{start_ms}ms..{end_ms}ms"),
        ..Default::default()
    }
}

/// The helper reports only the observed interval and words, never a speaker or a score.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedSpeech {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Keep time on the original recording, including gaps. A zero confidence in
/// this adapter means unscored. No word offsets are synthesized.
pub fn transcript_from_speech(
    rows: Vec<TimedSpeech>,
    source: &str,
    duration_ms: u64,
) -> UtResult<Transcript> {
    use TranscriptUnitKind::{Inaudible, Silence, Speech};
    let invalid =
        || UtError::Worker("Invalid or overlapping timing from the speech helper.".into());
    if rows.len() > 8192 || duration_ms == 0 {
        return Err(invalid());
    }
    let mut units = Vec::new();
    let mut warnings = Vec::new();
    let mut last = 0;
    let mut push = |start_ms, end_ms, kind, text: &str| {
        units.push(TranscriptUnit {
            id: format!("u-{:04}", units.len() + 1),
            start_ms,
            end_ms,
            kind,
            text: text.into(),
            speaker: None,
            has_overlap: false,
            confidence: 0.0,
            words: vec![],
            alternatives: Vec::new(),
        });
    };
    for TimedSpeech {
        start_ms,
        end_ms,
        text,
    } in rows
    {
        if start_ms < last
            || end_ms <= start_ms
            || end_ms > duration_ms
            || text.len() > 16384
            || text.chars().any(char::is_control)
        {
            return Err(invalid());
        }
        if start_ms > last {
            push(last, start_ms, Silence, "");
        }
        let cleaned = text.trim();
        if cleaned.is_empty()
            || estimate_repetition_ratio(cleaned) > 2.4
            || cleaned == "[inaudible]"
        {
            push(start_ms, end_ms, Inaudible, "[inaudible]");
            warnings.push(Warning {
                code: WarningCode::InaudibleSpan,
                severity: Severity::Warning,
                locator: Some(audio_locator(start_ms, end_ms)),
                message: "Speech was detected but no reliable words were recovered.".into(),
                detail: None,
            });
        } else {
            push(start_ms, end_ms, Speech, cleaned);
        }
        last = end_ms;
    }
    if duration_ms > last {
        push(last, duration_ms, Silence, "");
    }
    Ok(Transcript {
        recording_sha256: None,
        demo: false,
        source_lang: source.to_string(),
        duration_ms,
        units,
        warnings,
    })
}

#[cfg(test)]
mod timed_tests {
    use super::*;
    fn row(start_ms: u64, end_ms: u64, text: &str) -> TimedSpeech {
        TimedSpeech {
            start_ms,
            end_ms,
            text: text.into(),
        }
    }
    #[test]
    fn boundaries_preserve_gaps_and_abstention() {
        let t = transcript_from_speech(vec![row(80, 500, " Hi "), row(600, 950, "")], "en", 1000)
            .expect("timed");
        assert_eq!(t.units.len(), 5);
        assert_eq!(t.units[1].text, "Hi");
        assert!(t.units[1].words.is_empty());
        assert!(t.units.windows(2).all(|p| p[0].end_ms == p[1].start_ms));
        assert_eq!(t.units[3].kind, TranscriptUnitKind::Inaudible);
        assert_eq!(t.warnings[0].code, WarningCode::InaudibleSpan);
        let t = transcript_from_speech(vec![], "auto", 1000).expect("silence");
        assert_eq!(t.units[0].kind, TranscriptUnitKind::Silence);
    }
    #[test]
    fn alternatives_are_optional_bounded_and_follow_the_text_rules() {
        let mut t = transcript_from_speech(vec![row(0, 500, "the bank")], "en", 1000).expect("t");
        assert!(t.units.iter().all(|u| u.alternatives.is_empty()));
        let alt = |text: &str, source: &str, confidence| UnitAlternative {
            text: text.into(),
            source: source.into(),
            confidence,
        };
        t.units[0].alternatives = vec![alt("the bag", "earlier pass", Some(0.4))];
        t.validate().expect("one alternative");
        for bad in [
            vec![alt(" ", "earlier pass", None)],
            vec![alt("line\u{7}", "earlier pass", None)],
            vec![alt("bag", "", None)],
            vec![alt("bag", "earlier pass", Some(1.5))],
            vec![alt("bag", "earlier pass", None); MAX_ALTERNATIVES + 1],
        ] {
            t.units[0].alternatives = bad;
            assert!(t.validate().is_err());
        }
        // Silence carries no reading, so it carries no second reading either.
        t.units[0].alternatives.clear();
        t.units[1].alternatives = vec![alt("bag", "earlier pass", None)];
        assert!(t.validate().is_err());
    }
    #[test]
    fn invalid_timelines_fail_as_a_whole() {
        for bad in [
            row(1, 1, "x"),
            row(8, 7, "x"),
            row(50, 101, "x"),
            row(49, 70, "x"),
            row(50, 60, "line\nbreak"),
        ] {
            assert!(transcript_from_speech(vec![row(1, 50, "a"), bad], "en", 100).is_err());
        }
    }
}
