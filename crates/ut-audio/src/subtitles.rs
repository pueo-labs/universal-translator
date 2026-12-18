use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use ut_core::glossary::primary_lang;
use ut_core::{Locator, Severity, Warning, WarningCode};

use crate::asr::{TranscriptUnit, TranscriptUnitKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFormat {
    Srt,
    WebVtt,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubtitleMode {
    #[default]
    PreserveCues,
    ResegmentTurns,
}

/// Script-aware subtitle reading-speed & layout profile (Netflix / BBC / EBU rules).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubtitleProfile {
    pub max_lines: usize,
    pub max_cpl: f64,
    pub max_cps: f64,
    pub min_duration_ms: u64,
    pub max_duration_ms: u64,
    pub min_gap_ms: u64,
    pub is_rtl: bool,
    pub is_cjk: bool,
}

impl SubtitleProfile {
    pub fn for_locale(locale: &str) -> Self {
        match primary_lang(locale).to_ascii_lowercase().as_str() {
            "ja" => Self {
                max_lines: 2,
                max_cpl: 13.0,
                max_cps: 4.0,
                min_duration_ms: 833,
                max_duration_ms: 7_000,
                min_gap_ms: 83,
                is_rtl: false,
                is_cjk: true,
            },
            "zh" => Self {
                max_lines: 2,
                max_cpl: 16.0,
                max_cps: 10.0,
                min_duration_ms: 833,
                max_duration_ms: 7_000,
                min_gap_ms: 83,
                is_rtl: false,
                is_cjk: true,
            },
            "ko" => Self {
                max_lines: 2,
                max_cpl: 16.0,
                max_cps: 12.0,
                min_duration_ms: 833,
                max_duration_ms: 7_000,
                min_gap_ms: 83,
                is_rtl: false,
                is_cjk: true,
            },
            "ar" | "he" | "fa" | "ur" => Self {
                max_lines: 2,
                max_cpl: 42.0,
                max_cps: 20.0,
                min_duration_ms: 833,
                max_duration_ms: 7_000,
                min_gap_ms: 83,
                is_rtl: true,
                is_cjk: false,
            },
            _ => Self {
                max_lines: 2,
                max_cpl: 42.0,
                max_cps: 20.0,
                min_duration_ms: 833,
                max_duration_ms: 7_000,
                min_gap_ms: 83,
                is_rtl: false,
                is_cjk: false,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleCue {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    pub lines: Vec<String>,
}

impl SubtitleCue {
    pub fn joined_text(&self) -> String {
        self.lines.join("\n")
    }
}

/// Script-aware character count (Netflix rule: CJK full-width = 1.0, half-width = 0.5; Latin = grapheme count; excludes markup).
pub fn subtitle_char_units(text: &str, profile: &SubtitleProfile) -> f64 {
    let plain = strip_subtitle_markup(text);
    if profile.is_cjk {
        let mut total = 0.0;
        for g in plain.graphemes(true) {
            let w = UnicodeWidthStr::width(g);
            total += if w >= 2 { 1.0 } else { 0.5 };
        }
        total
    } else {
        plain.graphemes(true).count() as f64
    }
}

fn strip_subtitle_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Wrap RTL subtitle cues with Unicode BiDi isolates (RLI/LRI/PDI) while leaving `<...>` markup tags untouched.
pub fn apply_rtl_bidi_isolates(line: &str) -> String {
    if line.is_empty() {
        return String::new();
    }
    let mut out = String::from("\u{2067}"); // RLI
    let mut in_ltr = false;
    let mut in_tag = false;
    let mut buf = String::new();
    for ch in line.chars() {
        if ch == '<' {
            out.push_str(&buf);
            buf.clear();
            if in_ltr {
                out.push('\u{2069}');
                in_ltr = false;
            }
            in_tag = true;
            out.push(ch);
            continue;
        }
        if in_tag {
            out.push(ch);
            if ch == '>' {
                in_tag = false;
            }
            continue;
        }
        let is_ltr_char = ch.is_ascii_alphanumeric();
        if is_ltr_char && !in_ltr {
            out.push_str(&buf);
            buf.clear();
            out.push('\u{2066}'); // LRI
            in_ltr = true;
            buf.push(ch);
        } else if !is_ltr_char && in_ltr && !matches!(ch, '.' | ',' | ':' | '/' | '-' | '_') {
            out.push_str(&buf);
            buf.clear();
            out.push('\u{2069}'); // PDI
            in_ltr = false;
            buf.push(ch);
        } else {
            buf.push(ch);
        }
    }
    out.push_str(&buf);
    if in_ltr {
        out.push('\u{2069}');
    }
    out.push('\u{2069}'); // close RLI
    out
}

/// Merge adjacent fragmented subtitle cues into logical sentence turns so translating
/// across SOV/SVO word-order shifts (e.g. EN -> JA/DE) preserves full sentence meaning
/// before re-segmenting into target-language cues inside the original time envelope.
pub fn merge_cues_to_turns(cues: &[SubtitleCue]) -> Vec<TranscriptUnit> {
    const MAX_MERGE_GAP_MS: u64 = 600;
    const MAX_TURN_DURATION_MS: u64 = 14_000;

    let mut turns: Vec<TranscriptUnit> = Vec::new();

    for cue in cues {
        let cue_text = join_cue_lines(&cue.lines);
        if cue_text.is_empty() {
            continue;
        }
        let has_overlap = cue_text.contains("[overlap]");

        let should_merge = if let Some(prev) = turns.last() {
            let gap = cue.start_ms.saturating_sub(prev.end_ms);
            let combined_dur = cue.end_ms.saturating_sub(prev.start_ms);
            gap <= MAX_MERGE_GAP_MS
                && combined_dur <= MAX_TURN_DURATION_MS
                && prev.speaker == cue.speaker
                && !ends_with_sentence_terminal(&prev.text)
                && !prev.text.contains("[inaudible]")
                && !cue_text.contains("[inaudible]")
        } else {
            false
        };

        if should_merge {
            if let Some(prev) = turns.last_mut() {
                append_segment_text(&mut prev.text, &cue_text);
                prev.end_ms = prev.end_ms.max(cue.end_ms);
                prev.has_overlap |= has_overlap;
            }
        } else {
            let id = format!("turn:{}", turns.len() + 1);
            let kind = if cue_text.trim() == "[inaudible]" {
                TranscriptUnitKind::Inaudible
            } else {
                TranscriptUnitKind::Speech
            };
            turns.push(TranscriptUnit {
                id,
                start_ms: cue.start_ms,
                end_ms: cue.end_ms,
                kind,
                text: cue_text,
                speaker: cue.speaker.clone(),
                has_overlap,
                confidence: 1.0,
                words: vec![],
                alternatives: Vec::new(),
            });
        }
    }

    turns
}

fn join_cue_lines(lines: &[String]) -> String {
    let mut out = String::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        append_segment_text(&mut out, trimmed);
    }
    out
}

fn append_segment_text(dst: &mut String, part: &str) {
    if dst.is_empty() {
        dst.push_str(part);
        return;
    }
    let last_cjk = dst.chars().last().is_some_and(is_cjk_char);
    let next_cjk = part.chars().next().is_some_and(is_cjk_char);
    if !(last_cjk && next_cjk) {
        dst.push(' ');
    }
    dst.push_str(part);
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF
    )
}

fn ends_with_sentence_terminal(text: &str) -> bool {
    let trimmed = text.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '”' | '’' | ')' | ']' | '」' | '』' | '）')
    });
    trimmed
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…'))
}

/// Re-segment translated utterances into target-language cues honoring max lines, CPL, CPS, and utterance time envelopes.
pub fn resegment_utterances_to_cues(
    units: &[TranscriptUnit],
    translated_texts: &[String],
    target_locale: &str,
) -> (Vec<SubtitleCue>, Vec<Warning>) {
    let profile = SubtitleProfile::for_locale(target_locale);
    let mut cues = Vec::new();

    for (unit, tgt_text) in units.iter().zip(translated_texts.iter()) {
        if unit.kind == TranscriptUnitKind::Silence || tgt_text.trim().is_empty() {
            continue;
        }
        let max_cue_chars = profile.max_cpl * profile.max_lines as f64;
        let effective_text = if unit.has_overlap && !tgt_text.contains("[overlap]") {
            format!("[overlap] {}", tgt_text.trim())
        } else {
            tgt_text.trim().to_string()
        };
        // No readability heuristic may extend a turn into the next speaker.
        // If there is no room for multiple cues, preserve the entire short turn.
        let raw_span = unit.end_ms.saturating_sub(unit.start_ms);
        if raw_span == 0 {
            continue;
        }
        let mut chunks = split_text_to_cue_chunks(&effective_text, &profile, max_cue_chars);
        if raw_span < chunks.len() as u64 * 100 {
            chunks = vec![effective_text];
        }
        let weights: Vec<f64> = chunks
            .iter()
            .map(|c| subtitle_char_units(c, &profile).max(1.0))
            .collect();
        let total_w = weights.iter().sum::<f64>().max(1.0);
        let n_chunks = chunks.len();
        let total_gaps = profile.min_gap_ms * n_chunks.saturating_sub(1) as u64;
        let eff_gap = if total_gaps + n_chunks as u64 * 100 <= raw_span {
            profile.min_gap_ms
        } else {
            0
        };
        let usable_ms = raw_span - eff_gap * n_chunks.saturating_sub(1) as u64;
        let mut cursor_ms = unit.start_ms;
        for (i, chunk) in chunks.into_iter().enumerate() {
            let share = ((usable_ms as f64) * (weights[i] / total_w))
                .round()
                .max(100.0) as u64;
            let remaining_min = (n_chunks - 1 - i) as u64 * (100 + eff_gap);
            let end_ms = if i + 1 == n_chunks {
                unit.end_ms
            } else {
                cursor_ms
                    .saturating_add(share)
                    .min(unit.end_ms - remaining_min)
            };
            let mut lines = wrap_balanced_two_lines(&chunk, &profile);
            if profile.is_rtl {
                lines = lines
                    .into_iter()
                    .map(|l| apply_rtl_bidi_isolates(&l))
                    .collect();
            }
            cues.push(SubtitleCue {
                index: cues.len() + 1,
                start_ms: cursor_ms,
                end_ms,
                speaker: unit.speaker.clone(),
                lines,
            });
            cursor_ms = end_ms.saturating_add(eff_gap);
        }
    }

    let warnings = validate_subtitle_cues(&cues, target_locale);
    (cues, warnings)
}

/// Split CJK text into atomic breakable units: individual graphemes for CJK/punctuation,
/// while keeping contiguous ASCII alphanumeric/symbol words (brand names, numbers) intact.
fn cjk_breakable_units(text: &str) -> Vec<&str> {
    let mut units = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while let Some(ch) = text[i..].chars().next() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '[' | '$' | '€' | '£') {
            let start = i;
            while let Some(c) = text[i..].chars().next() {
                if c.is_ascii_alphanumeric()
                    || matches!(c, '-' | '_' | '.' | ',' | ':' | '[' | ']' | '$' | '€' | '£')
                {
                    i += c.len_utf8();
                } else {
                    break;
                }
            }
            units.push(&text[start..i]);
        } else if ch.is_ascii_whitespace() {
            let start = i;
            while i < text.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            units.push(&text[start..i]);
        } else if let Some(g) = text[i..].graphemes(true).next() {
            units.push(g);
            i += g.len();
        } else {
            break;
        }
    }
    units
}

fn split_text_to_cue_chunks(
    text: &str,
    profile: &SubtitleProfile,
    max_cue_chars: f64,
) -> Vec<String> {
    if subtitle_char_units(text, profile) <= max_cue_chars {
        return vec![text.to_string()];
    }
    let mut chunks = Vec::new();
    let mut cur = String::new();
    if profile.is_cjk {
        for unit in cjk_breakable_units(text) {
            let mut cand = cur.clone();
            cand.push_str(unit);
            if !cur.is_empty() && subtitle_char_units(&cand, profile) > max_cue_chars {
                let flushed = std::mem::take(&mut cur);
                let trimmed = flushed.trim();
                if !trimmed.is_empty() {
                    chunks.push(trimmed.to_string());
                }
                if !unit.trim().is_empty() {
                    cur.push_str(unit);
                }
            } else {
                cur.push_str(unit);
            }
        }
    } else {
        for word in text.split_whitespace() {
            let cand = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if !cur.is_empty() && subtitle_char_units(&cand, profile) > max_cue_chars {
                chunks.push(std::mem::take(&mut cur));
                cur.push_str(word);
            } else {
                cur = cand;
            }
        }
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        chunks.push(trimmed.to_string());
    }
    chunks
}

/// Bottom-heavy balanced 2-line wrap (BBC/Netflix style).
fn wrap_balanced_two_lines(text: &str, profile: &SubtitleProfile) -> Vec<String> {
    if subtitle_char_units(text, profile) <= profile.max_cpl {
        return vec![text.to_string()];
    }
    if profile.is_cjk {
        let units = cjk_breakable_units(text);
        if units.len() < 2 {
            return vec![text.to_string()];
        }
        let mut best_idx = units.len() / 2;
        let mut best_score = f64::INFINITY;
        for i in 1..units.len() {
            let l1 = units[..i].concat();
            let l2 = units[i..].concat();
            let l1_t = l1.trim();
            let l2_t = l2.trim();
            if l1_t.is_empty() || l2_t.is_empty() {
                continue;
            }
            let w1 = subtitle_char_units(l1_t, profile);
            let w2 = subtitle_char_units(l2_t, profile);
            let overflow_pen =
                (w1 - profile.max_cpl).max(0.0) * 10.0 + (w2 - profile.max_cpl).max(0.0) * 10.0;
            let shape_pen = if w1 > w2 {
                (w1 - w2) * 1.3
            } else {
                (w2 - w1) * 0.7
            };
            let score = overflow_pen + shape_pen;
            if score < best_score {
                best_score = score;
                best_idx = i;
            }
        }
        return vec![
            units[..best_idx].concat().trim().to_string(),
            units[best_idx..].concat().trim().to_string(),
        ];
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 2 {
        return vec![text.to_string()];
    }
    let mut best_idx = 1usize;
    let mut best_score = f64::INFINITY;
    for i in 1..words.len() {
        let l1 = words[..i].join(" ");
        let l2 = words[i..].join(" ");
        let w1 = subtitle_char_units(&l1, profile);
        let w2 = subtitle_char_units(&l2, profile);
        let overflow_pen =
            (w1 - profile.max_cpl).max(0.0) * 10.0 + (w2 - profile.max_cpl).max(0.0) * 10.0;
        // Prefer slightly bottom-heavy (w2 >= w1)
        let shape_pen = if w1 > w2 {
            (w1 - w2) * 1.3
        } else {
            (w2 - w1) * 0.7
        };
        let score = overflow_pen + shape_pen;
        if score < best_score {
            best_score = score;
            best_idx = i;
        }
    }
    vec![words[..best_idx].join(" "), words[best_idx..].join(" ")]
}

/// Deterministic subtitle QA: flags reading speed (CPS) and line-length (CPL) violations instead of silently deleting meaning.
pub fn validate_subtitle_cues(cues: &[SubtitleCue], locale: &str) -> Vec<Warning> {
    let profile = SubtitleProfile::for_locale(locale);
    let mut warnings = Vec::new();
    for cue in cues {
        let dur_sec = (cue.end_ms.saturating_sub(cue.start_ms) as f64 / 1000.0).max(0.1);
        let total_chars: f64 = cue
            .lines
            .iter()
            .map(|l| subtitle_char_units(l, &profile))
            .sum();
        let cps = total_chars / dur_sec;
        let loc = Locator {
            part_path: "subtitles".into(),
            line_number: Some(cue.index as u32),
            timestamp_ms: Some((cue.start_ms, cue.end_ms)),
            display: format!("cue:{} ({}..{}ms)", cue.index, cue.start_ms, cue.end_ms),
            ..Default::default()
        };

        if cps > profile.max_cps {
            warnings.push(Warning {
                code: WarningCode::ReadingSpeedExceeded,
                severity: Severity::Warning,
                locator: Some(loc.clone()),
                message: format!(
                    "Cue {} reading speed {:.1} CPS exceeds {:.1} CPS limit for '{locale}'",
                    cue.index, cps, profile.max_cps
                ),
                detail: Some(cue.joined_text()),
            });
        }
        for line in &cue.lines {
            let cpl = subtitle_char_units(line, &profile);
            if cpl > profile.max_cpl {
                warnings.push(Warning {
                    code: WarningCode::LineLengthExceeded,
                    severity: Severity::Warning,
                    locator: Some(loc.clone()),
                    message: format!(
                        "Cue {} line width {:.1} exceeds {:.1} CPL limit for '{locale}'",
                        cue.index, cpl, profile.max_cpl
                    ),
                    detail: Some(line.clone()),
                });
            }
        }
    }
    warnings
}

// Treat model output and imported speaker names as plain text. A line break
// inside a field must never be able to close a cue or insert a timing block.
fn plain(text: &str) -> String {
    text.replace(['\r', '\n', '\0'], " ")
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn body(cue: &SubtitleCue) -> String {
    cue.lines
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| plain(s))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn emit_srt(cues: &[SubtitleCue], include_speaker_prefix: bool) -> String {
    let mut out = String::new();
    for (i, cue) in cues.iter().enumerate() {
        out.push_str(&format!("{}\n", i + 1));
        out.push_str(&format!(
            "{} --> {}\n",
            format_ts(cue.start_ms, ','),
            format_ts(cue.end_ms, ',')
        ));
        if include_speaker_prefix {
            if let Some(spk) = &cue.speaker {
                out.push_str(&format!("- [{}] ", plain(spk)));
            }
        }
        out.push_str(&body(cue));
        out.push_str("\n\n");
    }
    out
}

pub fn emit_webvtt(cues: &[SubtitleCue], include_voice_tags: bool) -> String {
    emit_webvtt_with_ids(cues, include_voice_tags, &[])
}

/// Source locators are optional and must not introduce WebVTT structure.
pub fn emit_webvtt_with_ids(
    cues: &[SubtitleCue],
    include_voice_tags: bool,
    ids: &[&str],
) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (i, cue) in cues.iter().enumerate() {
        if let Some(id) = ids.get(i).filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        }) {
            out.push_str(id);
            out.push('\n');
        } else {
            out.push_str(&format!("{}\n", i + 1));
        }
        out.push_str(&format!(
            "{} --> {}\n",
            format_ts(cue.start_ms, '.'),
            format_ts(cue.end_ms, '.')
        ));
        let body = body(cue);
        if include_voice_tags {
            if let Some(spk) = &cue.speaker {
                // Include plain `- ` prefix inside `<v>` so VLC/players that strip `<v>` still preserve speaker separation
                out.push_str(&format!("<v {}>- {body}</v>\n\n", plain(spk)));
                continue;
            }
        }
        out.push_str(&body);
        out.push_str("\n\n");
    }
    out
}

/// Explicit opt-in bilingual export combining source + target lines (separate files remain the default!).
pub fn emit_bilingual_subtitles(
    source_cues: &[SubtitleCue],
    target_cues: &[SubtitleCue],
    format: SubtitleFormat,
) -> (String, Vec<Warning>) {
    let mut merged = Vec::new();
    let mut warnings = Vec::new();
    for (i, tgt) in target_cues.iter().enumerate() {
        let mut lines = Vec::new();
        if let Some(src) = source_cues.get(i) {
            lines.push(src.lines.join(" "));
        }
        lines.push(tgt.lines.join(" "));
        if lines.len() > 2 {
            warnings.push(Warning {
                code: WarningCode::LineLengthExceeded,
                severity: Severity::Info,
                locator: None,
                message: format!("Bilingual cue {} exceeds 2 lines", i + 1),
                detail: None,
            });
        }
        merged.push(SubtitleCue {
            index: i + 1,
            start_ms: tgt.start_ms,
            end_ms: tgt.end_ms,
            speaker: tgt.speaker.clone(),
            lines,
        });
    }
    let text = match format {
        SubtitleFormat::Srt => emit_srt(&merged, false),
        SubtitleFormat::WebVtt => emit_webvtt(&merged, true),
    };
    (text, warnings)
}

pub fn parse_srt(input: &str) -> Vec<SubtitleCue> {
    parse_timed_blocks(input, false)
}

pub fn parse_webvtt(input: &str) -> Vec<SubtitleCue> {
    parse_timed_blocks(input, true)
}

fn parse_timed_blocks(input: &str, is_vtt: bool) -> Vec<SubtitleCue> {
    let norm = input.replace("\r\n", "\n");
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for line in norm.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(line.trim_end());
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }

    let mut cues = Vec::new();
    for lines in blocks {
        if lines.is_empty() {
            continue;
        }
        if is_vtt
            && (lines[0].starts_with("WEBVTT")
                || lines[0].starts_with("NOTE")
                || lines[0].starts_with("STYLE"))
        {
            continue;
        }
        let Some(ts_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let ts_line = lines[ts_idx];
        let Some((left, right)) = ts_line.split_once("-->") else {
            continue;
        };
        let right_ts = right.split_whitespace().next().unwrap_or("");
        let (Some(start_ms), Some(end_ms)) = (parse_ts(left.trim()), parse_ts(right_ts)) else {
            continue;
        };
        let mut text_lines: Vec<String> = lines[ts_idx + 1..]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if text_lines.is_empty() {
            continue;
        }
        let mut speaker = None;
        if is_vtt
            && let Some(first) = text_lines.first()
            && let Some(rest) = first.strip_prefix("<v ")
            && let Some(gt) = rest.find('>')
        {
            let spk = rest[..gt].trim();
            if !spk.is_empty() {
                speaker = Some(spk.to_string());
            }
            let after = rest[gt + 1..].trim_start_matches("- ");
            text_lines[0] = after.to_string();
            if let Some(last) = text_lines.last_mut()
                && let Some(stripped) = last.strip_suffix("</v>")
            {
                *last = stripped.to_string();
            }
        }
        for line in text_lines.iter_mut().chain(speaker.iter_mut()) {
            *line = line
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&");
        }
        cues.push(SubtitleCue {
            index: cues.len() + 1,
            start_ms,
            end_ms,
            speaker,
            lines: text_lines,
        });
    }
    cues
}

fn format_ts(ms: u64, sep: char) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1_000;
    let rem = ms % 1_000;
    format!("{h:02}:{m:02}:{s:02}{sep}{rem:03}")
}

fn parse_ts(s: &str) -> Option<u64> {
    let clean = s.replace(',', ".");
    let (hms, ms_str) = clean.split_once('.')?;
    let parts: Vec<&str> = hms.split(':').collect();
    let (h, m, sec) = match parts.len() {
        3 => (
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
            parts[2].parse::<u64>().ok()?,
        ),
        2 => (
            0,
            parts[0].parse::<u64>().ok()?,
            parts[1].parse::<u64>().ok()?,
        ),
        _ => return None,
    };
    // Right-pad fractional ms (e.g. ".5" -> "500", ".25" -> "250")!
    let frac: String = ms_str.chars().take(3).collect();
    if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let padded = match frac.len() {
        1 => format!("{frac}00"),
        2 => format!("{frac}0"),
        _ => frac,
    };
    let ms: u64 = padded.parse().ok()?;
    h.checked_mul(3_600_000)?
        .checked_add(m.checked_mul(60_000)?)?
        .checked_add(sec.checked_mul(1_000)?)?
        .checked_add(ms)
}

/// Subtitle Edit Rate (SubER-inspired joint text + break + timing error metric, 0.0 = exact match).
pub fn compute_suber(hyp: &[SubtitleCue], reference: &[SubtitleCue]) -> f64 {
    let hyp_tokens = flatten_subtitle_tokens(hyp);
    let ref_tokens = flatten_subtitle_tokens(reference);
    if ref_tokens.is_empty() {
        return if hyp_tokens.is_empty() { 0.0 } else { 1.0 };
    }
    let edits = token_levenshtein(&hyp_tokens, &ref_tokens) as f64;
    // Timing drift penalty across aligned cues
    let paired = hyp.len().min(reference.len());
    let mut timing_penalty = 0.0;
    for i in 0..paired {
        let start_diff = hyp[i].start_ms.abs_diff(reference[i].start_ms) as f64 / 1000.0;
        let end_diff = hyp[i].end_ms.abs_diff(reference[i].end_ms) as f64 / 1000.0;
        if start_diff > 0.25 {
            timing_penalty += 0.5;
        }
        if end_diff > 0.25 {
            timing_penalty += 0.5;
        }
    }
    (edits + timing_penalty) / ref_tokens.len() as f64
}

fn flatten_subtitle_tokens(cues: &[SubtitleCue]) -> Vec<String> {
    let mut out = Vec::new();
    for c in cues {
        for (li, line) in c.lines.iter().enumerate() {
            for w in line.split_whitespace() {
                out.push(w.to_string());
            }
            if li + 1 < c.lines.len() {
                out.push("<eol>".into());
            }
        }
        out.push("<eob>".into());
    }
    out
}

fn token_levenshtein(a: &[String], b: &[String]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, aw) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, bw) in b.iter().enumerate() {
            let cost = usize::from(aw != bw);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::{FakeAsrBackend, transcribe_pcm_with_guardrails};
    use crate::vad::EnergySpectralVad;

    #[test]
    fn silence_never_hallucinates_and_muffled_speech_marks_inaudible() {
        // 1s pure silence + 1s active speech-band 440Hz tone burst + 1s silence
        let mut pcm = vec![0.0f32; 16_000];
        for i in 0..16_000 {
            let t = i as f32 / 16_000.0;
            pcm.push(0.25 * (2.0 * std::f32::consts::PI * 440.0 * t).sin());
        }
        pcm.extend(vec![0.0f32; 16_000]);

        let vad = EnergySpectralVad::default();
        let mut hallucinating_asr = FakeAsrBackend::new(vec![]);
        hallucinating_asr.simulate_whisper_hallucination = true;

        let tr =
            transcribe_pcm_with_guardrails(&pcm, "en", &vad, &mut hallucinating_asr).expect("tr");
        assert!(
            tr.units
                .iter()
                .any(|u| u.kind == TranscriptUnitKind::Silence)
        );
        assert!(
            tr.units
                .iter()
                .any(|u| u.kind == TranscriptUnitKind::Inaudible && u.text == "[inaudible]")
        );
        assert!(
            !tr.units
                .iter()
                .any(|u| u.text.contains("Thank you for watching"))
        );
        assert!(
            tr.warnings
                .iter()
                .any(|w| w.code == WarningCode::InaudibleSpan)
        );
    }

    #[test]
    fn japanese_cps_profile_flags_reading_speed_and_arabic_adds_bidi_isolates() {
        let unit = TranscriptUnit {
            id: "u1".into(),
            start_ms: 0,
            end_ms: 2_000,
            kind: TranscriptUnitKind::Speech,
            text: "Hello".into(),
            speaker: Some("Speaker 1".into()),
            has_overlap: false,
            confidence: 0.95,
            words: vec![],
            alternatives: Vec::new(),
        };
        // 20 Japanese chars in 2s = 10 CPS > 4 CPS Japanese limit!
        let (ja_cues, ja_warns) = resegment_utterances_to_cues(
            std::slice::from_ref(&unit),
            &["これは非常に速すぎる日本語の字幕テストです".into()],
            "ja",
        );
        assert!(!ja_cues.is_empty());
        assert!(
            ja_warns
                .iter()
                .any(|w| w.code == WarningCode::ReadingSpeedExceeded)
        );

        let (ar_cues, _) = resegment_utterances_to_cues(&[unit], &["تقرير Q4 2026".into()], "ar");
        assert!(ar_cues[0].lines[0].contains('\u{2067}'));
        assert!(ar_cues[0].lines[0].contains('\u{2066}'));

        let vtt = emit_webvtt(&ar_cues, true);
        assert!(vtt.starts_with("WEBVTT"));
        let parsed = parse_webvtt(&vtt);
        assert_eq!(parsed.len(), 1);
        assert_eq!(compute_suber(&parsed, &parsed), 0.0);
    }

    #[test]
    fn diarization_overlap_marks_speakers_and_bilingual_vtt_preserves_voice_tags() {
        use crate::asr::{AsrWord, DiarizationSpan, Transcript, assign_speakers_by_word_overlap};

        let mut tr = Transcript {
            recording_sha256: None,
            demo: false,
            source_lang: "en".into(),
            duration_ms: 4_000,
            units: vec![
                TranscriptUnit {
                    id: "u1".into(),
                    start_ms: 0,
                    end_ms: 2_000,
                    kind: TranscriptUnitKind::Speech,
                    text: "Let us review the numbers.".into(),
                    speaker: None,
                    has_overlap: false,
                    confidence: 0.96,
                    words: vec![
                        AsrWord {
                            text: "Let".into(),
                            start_ms: 0,
                            end_ms: 400,
                            confidence: 0.96,
                            speaker: None,
                        },
                        AsrWord {
                            text: "us".into(),
                            start_ms: 400,
                            end_ms: 700,
                            confidence: 0.96,
                            speaker: None,
                        },
                        AsrWord {
                            text: "review".into(),
                            start_ms: 700,
                            end_ms: 1_200,
                            confidence: 0.96,
                            speaker: None,
                        },
                        AsrWord {
                            text: "numbers".into(),
                            start_ms: 1_200,
                            end_ms: 2_000,
                            confidence: 0.96,
                            speaker: None,
                        },
                    ],
                    alternatives: Vec::new(),
                },
                TranscriptUnit {
                    id: "u2".into(),
                    start_ms: 2_100,
                    end_ms: 3_500,
                    kind: TranscriptUnitKind::Inaudible,
                    text: "[inaudible]".into(),
                    speaker: None,
                    has_overlap: false,
                    confidence: 0.2,
                    words: vec![],
                    alternatives: Vec::new(),
                },
            ],
            warnings: vec![],
        };

        let spans = vec![
            DiarizationSpan {
                speaker: "Speaker A".into(),
                start_ms: 0,
                end_ms: 1_800,
            },
            DiarizationSpan {
                speaker: "Speaker B".into(),
                start_ms: 1_100,
                end_ms: 2_200,
            },
        ];
        assign_speakers_by_word_overlap(&mut tr, &spans);
        assert_eq!(tr.units[0].speaker.as_deref(), Some("Speaker A"));
        assert!(
            tr.units[0].has_overlap,
            "overlapping speaker span must be flagged"
        );
        assert!(
            tr.warnings
                .iter()
                .any(|w| w.code == WarningCode::SpeakerOverlap)
        );

        let (src_cues, _) = resegment_utterances_to_cues(
            &tr.units,
            &["Let us review the numbers.".into(), "[inaudible]".into()],
            "en",
        );
        let (tgt_cues, _) = resegment_utterances_to_cues(
            &tr.units,
            &[
                "Lassen Sie uns die Zahlen prüfen.".into(),
                "[inaudible]".into(),
            ],
            "de",
        );
        let (bilingual_vtt, _) =
            emit_bilingual_subtitles(&src_cues, &tgt_cues, SubtitleFormat::WebVtt);
        assert!(bilingual_vtt.contains("<v Speaker A>"));
        assert!(bilingual_vtt.contains("[overlap]"));
        assert!(bilingual_vtt.contains("[inaudible]"));
    }

    #[test]
    fn resegment_turns_merges_fragmented_cues_and_resegments_within_time_envelope() {
        let fragmented = vec![
            SubtitleCue {
                index: 1,
                start_ms: 0,
                end_ms: 1_800,
                speaker: Some("Speaker 1".into()),
                lines: vec!["When the quarterly budget".into()],
            },
            SubtitleCue {
                index: 2,
                start_ms: 1_950,
                end_ms: 3_600,
                speaker: Some("Speaker 1".into()),
                lines: vec!["was finally approved yesterday.".into()],
            },
            SubtitleCue {
                index: 3,
                start_ms: 3_800,
                end_ms: 5_200,
                speaker: Some("Speaker 1".into()),
                lines: vec!["Next slide please.".into()],
            },
        ];

        let turns = merge_cues_to_turns(&fragmented);
        assert_eq!(
            turns.len(),
            2,
            "first two incomplete cues should merge into 1 sentence turn"
        );
        assert_eq!(turns[0].start_ms, 0);
        assert_eq!(turns[0].end_ms, 3_600);
        assert_eq!(
            turns[0].text,
            "When the quarterly budget was finally approved yesterday."
        );
        assert_eq!(turns[1].start_ms, 3_800);
        assert_eq!(turns[1].end_ms, 5_200);

        let translated = vec![
            "昨日ついに四半期予算が承認されたとき。".to_string(),
            "次のスライドをお願いします。".to_string(),
        ];
        let (reseg_cues, _) = resegment_utterances_to_cues(&turns, &translated, "ja");
        assert!(reseg_cues.len() >= 2);
        assert_eq!(reseg_cues[0].start_ms, 0);
        assert_eq!(reseg_cues[0].speaker.as_deref(), Some("Speaker 1"));
        assert!(reseg_cues.last().expect("at least one cue").end_ms <= 5_200);
    }
}
