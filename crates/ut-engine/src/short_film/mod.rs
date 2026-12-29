//! Offline context-aware short-film localization validation, WebVTT caption checks,
//! and targeted single-beat repair continuity verification (`#48`).
//!
//! Reuses the existing `.utset` v1 JSON format via an optional `"storyboard"` section,
//! existing `comedy` script/brief guards, and `ut_audio::subtitles` Japanese profiles.

pub mod eval;

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ut_audio::subtitles::{SubtitleCue, SubtitleProfile, emit_webvtt, subtitle_char_units};
use ut_core::{QaConfig, SCHEMA_VERSION, SegmentIr, Severity, UtError, UtResult, sha256_str};

use crate::comedy::{
    ComedyBrief, ComedyCheckOptions, ComedyFormatKind, ComedyWarning, check_script, diff_scripts,
    guard_comedy_script, parse_script_beats,
};

const MAX_SHORT_FILM_BYTES: u64 = 512 * 1024;
const MAX_STORYBOARD_BEATS: usize = 64;
const NETFLIX_JA_CPS_REFERENCE: f64 = 4.0;
const PHONE_JA_MAX_CPS: f64 = 7.5;
const PHONE_JA_MAX_LINE_UNITS: f64 = 18.0;
const MIN_CAPTION_DURATION_MS: u64 = 600;
const LATE_SYNC_TOLERANCE_MS: u64 = 1_500;

/// Explicit localization mode distinguishing faithful translation from humor adaptation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalizationMode {
    #[default]
    AdaptHumor,
    TranslateFaithful,
}

/// Spoken delivery format checked separately in short-film localization trials.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryKind {
    #[default]
    Voiceover,
    Dialogue,
}

/// Visual framing paired with a narration or dialogue beat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualScale {
    #[default]
    Ordinary,
    AbsurdHyperbole,
    WarmClosing,
    TitleCard,
}

/// Intended narrator or speaker stance relative to the visual shot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NarratorStance {
    #[default]
    UnderstatedDeadpan,
    MatterOfFact,
    AffectionateWarm,
    Bragging,
    SeriousFactual,
}

/// Single timed beat linking source text, visual shot context, localized Japanese delivery,
/// offstage gloss, protected facts, and reveal window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoryboardBeat {
    pub beat_id: String,
    pub shot_id: String,
    pub shot_digest_sha256: String,
    pub visual_context: String,
    #[serde(default)]
    pub visual_scale: VisualScale,
    pub source_en: String,
    pub target_ja_line: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offstage_gloss: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    #[serde(default)]
    pub protected_facts: Vec<String>,
    #[serde(default)]
    pub optional_inventions: Vec<String>,
    #[serde(default)]
    pub allowed_english_terms: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reveal_window_ms: Option<[u64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue_window_ms: Option<[u64; 2]>,
    #[serde(default)]
    pub is_punchline_reveal: bool,
    #[serde(default)]
    pub punchline_tokens: Vec<String>,
    #[serde(default)]
    pub is_closing_greeting: bool,
    #[serde(default)]
    pub narrator_stance: NarratorStance,
    pub voice_persona: String,
    #[serde(default)]
    pub locked: bool,
}

/// Frozen short-film storyboard embedded inside a `.utset` v1 JSON project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortFilmStoryboard {
    pub schema_version: u32,
    pub title: String,
    #[serde(default)]
    pub mode: LocalizationMode,
    #[serde(default)]
    pub delivery_kind: DeliveryKind,
    pub source_lang: String,
    pub target_lang: String,
    #[serde(default = "default_duration_range_ms")]
    pub target_duration_range_ms: [u64; 2],
    pub fiction_boundary_note: String,
    pub voice_persona_default: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_callback_phrase: Option<String>,
    #[serde(default)]
    pub pun_sources: Vec<String>,
    pub beats: Vec<StoryboardBeat>,
}

fn default_duration_range_ms() -> [u64; 2] {
    [45_000, 75_000]
}

/// Explicit scientific and human-review boundary record attached to every offline report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualificationBoundaries {
    pub automated_offline_checks_only: bool,
    pub native_japanese_reviewer_verified: bool,
    pub live_audio_voice_rendered: bool,
    pub blinded_viewing_study_collected: bool,
    pub synthetic_fictional_fixture_only: bool,
    pub outstanding_gates: Vec<String>,
}

impl Default for QualificationBoundaries {
    fn default() -> Self {
        Self {
            automated_offline_checks_only: true,
            native_japanese_reviewer_verified: false,
            live_audio_voice_rendered: false,
            blinded_viewing_study_collected: false,
            synthetic_fictional_fixture_only: true,
            outstanding_gates: vec![
                "Voluntary native Japanese listener/viewer review of naturalness, warmth, and comic landing".into(),
                "Live local Japanese voice rendering (pyopenjtalk-plus or installed local voice) and decoded-frame verification".into(),
                "Blinded viewing and listening study with counterbalanced playback order".into(),
            ],
        }
    }
}

/// Resolved per-beat caption, timing, and digest telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvaluatedBeat {
    pub beat_id: String,
    pub index: usize,
    pub shot_id: String,
    pub shot_digest_sha256: String,
    pub role: String,
    pub voice_persona: String,
    pub display: String,
    pub reading: String,
    pub pause_ms: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration_ms: u64,
    pub caption_lines: Vec<String>,
    pub caption_char_units: f64,
    pub caption_cps: f64,
    pub exceeds_netflix_ja_cps_ref: bool,
    pub beat_digest_sha256: String,
}

/// Offline validation report for a short-film storyboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortFilmReport {
    pub schema_version: u32,
    pub title: String,
    pub mode: LocalizationMode,
    pub delivery_kind: DeliveryKind,
    pub passed: bool,
    pub beats_count: usize,
    pub total_duration_ms: u64,
    pub total_seconds: f64,
    pub within_duration_range: bool,
    pub target_duration_range_ms: [u64; 2],
    pub max_caption_cps: f64,
    pub netflix_ja_cps_ref_exceeded_count: usize,
    pub warnings: Vec<ComedyWarning>,
    pub beats: Vec<EvaluatedBeat>,
    pub webvtt: String,
    pub qualification_boundaries: QualificationBoundaries,
}

/// Continuity and targeted-repair verification report across two storyboard revisions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortFilmRepairReport {
    pub schema_version: u32,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_beat_id: Option<String>,
    pub before_beats: usize,
    pub after_beats: usize,
    pub untouched_beats_preserved: usize,
    pub mutated_untouched_beat_ids: Vec<String>,
    pub untouched_digests_identical: bool,
    pub earlier_vtt_cues_byte_identical: bool,
    pub voice_continuity_preserved: bool,
    pub stale_captions_remaining: bool,
    pub reusable_audio_beats: usize,
    pub rerender_audio_beats: usize,
    pub before_duration_ms: u64,
    pub after_duration_ms: u64,
    pub delta_ms: i64,
    pub warnings: Vec<ComedyWarning>,
    pub after_report: ShortFilmReport,
    pub qualification_boundaries: QualificationBoundaries,
}

const BOASTFUL_JA_MARKERS: [&str; 12] = [
    "自慢",
    "天才",
    "世界一",
    "すごいでしょ",
    "最強",
    "一番すごい",
    "圧倒的",
    "誇らしい",
    "完璧だ",
    "どうだすごい",
    "俺の勝ち",
    "勝った",
];

const UNINTENDED_EFFORT_MARKERS: [&str; 9] = [
    "もっと頑張りました",
    "今年は頑張った",
    "去年より努力",
    "努力が足りなかった",
    "前はサボって",
    "前は全然だめ",
    "やっと本気を出し",
    "今度こそ頑張",
    "前より一生懸命",
];

const LITERAL_SLOGAN_MARKERS: [&str; 12] = [
    "no pain no gain",
    "beast mode",
    "grindset",
    "crushed it",
    "level up",
    "go hard",
    "hustle",
    "smash your goals",
    "痛みなくして得るものなし",
    "ビーストモード",
    "限界を超えろ",
    "己に勝て",
];

const HYPERBOLE_INVENTION_MARKERS: [&str; 8] = [
    "トロフィーサイズ",
    "二階建て",
    "世界記録",
    "伝説の",
    "ギネス",
    "宇宙一",
    "奇跡の",
    "山盛り",
];

const BLUNT_CLOSING_MARKERS: [&str; 8] = [
    "買えよ",
    "しろよ",
    "やめろ",
    "お前",
    "てめえ",
    "だぜ",
    "だろ",
    "うるせえ",
];

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_valid_sha256_hex(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_japanese_char(ch: char) -> bool {
    ('\u{3040}'..='\u{30FF}').contains(&ch)
        || ('\u{4E00}'..='\u{9FFF}').contains(&ch)
        || ('\u{3400}'..='\u{4DBF}').contains(&ch)
}

fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

fn wrap_caption_lines_ja(display: &str, profile: &SubtitleProfile) -> Vec<String> {
    let trimmed = display.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if subtitle_char_units(trimmed, profile) <= profile.max_cpl {
        return vec![trimmed.to_string()];
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() < 4 {
        return vec![trimmed.to_string()];
    }
    let mut best_split = chars.len() / 2;
    let mut best_score = f64::INFINITY;
    for idx in 2..chars.len().saturating_sub(1) {
        let prev = chars[idx - 1];
        let next = chars[idx];
        // Avoid starting line 2 with closing punctuation or small kana.
        if matches!(
            next,
            '。' | '、'
                | '！'
                | '？'
                | '」'
                | '』'
                | '）'
                | 'ぁ'
                | 'ぃ'
                | 'ぅ'
                | 'ぇ'
                | 'ぉ'
                | 'ゃ'
                | 'ゅ'
                | 'ょ'
                | 'っ'
                | 'ァ'
                | 'ィ'
                | 'ゥ'
                | 'ェ'
                | 'ォ'
                | 'ャ'
                | 'ュ'
                | 'ョ'
                | 'ッ'
        ) {
            continue;
        }
        let l1: String = chars[..idx].iter().collect();
        let l2: String = chars[idx..].iter().collect();
        let w1 = subtitle_char_units(&l1, profile);
        let w2 = subtitle_char_units(&l2, profile);
        let overflow = (w1 - PHONE_JA_MAX_LINE_UNITS).max(0.0) * 12.0
            + (w2 - PHONE_JA_MAX_LINE_UNITS).max(0.0) * 12.0;
        let balance = (w1 - w2).abs();
        let punct_bonus = if matches!(prev, '、' | '。' | '！' | '？' | '」') {
            -3.0
        } else {
            0.0
        };
        let score = overflow + balance + punct_bonus;
        if score < best_score {
            best_score = score;
            best_split = idx;
        }
    }
    vec![
        chars[..best_split]
            .iter()
            .collect::<String>()
            .trim()
            .to_string(),
        chars[best_split..]
            .iter()
            .collect::<String>()
            .trim()
            .to_string(),
    ]
}

fn has_ja_ascii_punctuation_mix(display: &str, allowed_english: &[String]) -> bool {
    if !display.chars().any(is_japanese_char) {
        return false;
    }
    let mut scrubbed = display.to_string();
    for term in allowed_english {
        let t = term.trim();
        if !t.is_empty() {
            scrubbed = scrubbed.replace(t, "");
        }
    }
    let chars: Vec<char> = scrubbed.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if matches!(ch, '!' | '?' | ',') {
            return true;
        }
        if ch == '.' {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            let next_digit = i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
            if !(prev_digit && next_digit) {
                return true;
            }
        }
    }
    let open_kagi = display.matches('「').count();
    let close_kagi = display.matches('」').count();
    open_kagi != close_kagi
}

fn find_unapproved_english_words(
    display: &str,
    allowed_english: &[String],
    protected_facts: &[String],
) -> Vec<String> {
    if !display.chars().any(is_japanese_char) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for tok in display.split(|c: char| !c.is_ascii_alphabetic()) {
        if tok.len() < 4 {
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        let allowed = allowed_english
            .iter()
            .any(|term| contains_case_insensitive(term, &lower))
            || protected_facts
                .iter()
                .any(|fact| contains_case_insensitive(fact, &lower));
        if !allowed && !out.iter().any(|existing: &String| existing == &lower) {
            out.push(lower);
        }
    }
    out
}

fn beat_content_digest(
    beat: &StoryboardBeat,
    role: &str,
    display: &str,
    reading: &str,
    pause_ms: u32,
    start_ms: u64,
    end_ms: u64,
) -> String {
    let payload = format!(
        "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        beat.beat_id,
        role,
        display,
        reading,
        pause_ms,
        beat.voice_persona,
        beat.shot_id,
        beat.shot_digest_sha256,
        start_ms,
        end_ms
    );
    sha256_str(&payload).0
}

/// Assemble the `.utset`-compatible script text directly from storyboard beats.
pub fn storyboard_to_script(storyboard: &ShortFilmStoryboard) -> String {
    storyboard
        .beats
        .iter()
        .map(|b| b.target_ja_line.trim())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parse an optional `"storyboard"` block embedded inside a `.utset` v1 JSON object.
pub fn parse_utset_storyboard(
    utset_obj: &serde_json::Value,
) -> UtResult<Option<ShortFilmStoryboard>> {
    let Some(raw_sb) = utset_obj.get("storyboard") else {
        return Ok(None);
    };
    if raw_sb.is_null() {
        return Ok(None);
    }
    let sb: ShortFilmStoryboard = serde_json::from_value(raw_sb.clone())
        .map_err(|e| UtError::Usage(format!("Invalid .utset storyboard JSON: {e}")))?;
    Ok(Some(sb))
}

fn read_bounded_utset_json(path: &Path) -> UtResult<(String, serde_json::Value)> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(UtError::Usage("Choose a regular .utset file.".into()));
    }
    let mut raw = Vec::new();
    file.take(MAX_SHORT_FILM_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_SHORT_FILM_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "SHORT_FILM_FILE_TOO_LARGE".into(),
            message: "Short-film .utset file exceeds 512 KiB safety cap.".into(),
        });
    }
    let text = String::from_utf8(raw)
        .map_err(|_| UtError::Usage("Short-film .utset file must be valid UTF-8.".into()))?;
    let clean = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
    let val: serde_json::Value = serde_json::from_str(&clean)
        .map_err(|e| UtError::Usage(format!("Invalid .utset JSON: {e}")))?;
    Ok((clean, val))
}

/// Validate a frozen short-film storyboard offline against comedy guards, visual context,
/// deadpan contrast rules, reveal timing, Japanese caption readability, and voice continuity.
pub fn validate_storyboard(
    storyboard: &ShortFilmStoryboard,
    brief: Option<&ComedyBrief>,
    opts: &ComedyCheckOptions,
) -> UtResult<ShortFilmReport> {
    if storyboard.schema_version != SCHEMA_VERSION {
        return Err(UtError::Usage(format!(
            "Unsupported storyboard schema_version {} (expected {SCHEMA_VERSION}).",
            storyboard.schema_version
        )));
    }
    if storyboard.beats.is_empty() || storyboard.beats.len() > MAX_STORYBOARD_BEATS {
        return Err(UtError::Usage(format!(
            "Storyboard must contain 1..={MAX_STORYBOARD_BEATS} beats."
        )));
    }
    if storyboard.target_duration_range_ms[0] > storyboard.target_duration_range_ms[1] {
        return Err(UtError::Usage(
            "Storyboard target_duration_range_ms must have min <= max.".into(),
        ));
    }
    ut_core::validate_lang_code(&storyboard.source_lang, false)?;
    ut_core::validate_lang_code(&storyboard.target_lang, false)?;

    let mut seen_ids = HashSet::new();
    for beat in &storyboard.beats {
        if !is_valid_id(&beat.beat_id) || !seen_ids.insert(beat.beat_id.as_str()) {
            return Err(UtError::Usage(format!(
                "Storyboard beat_id '{}' must be unique plain ASCII (1..=64 chars).",
                beat.beat_id
            )));
        }
    }

    let script = storyboard_to_script(storyboard);
    let mut effective_opts = opts.clone();
    if storyboard.delivery_kind == DeliveryKind::Dialogue {
        effective_opts.expect_dialogue = true;
    }
    if effective_opts.setup.is_none() {
        effective_opts.setup = storyboard.setup_callback_phrase.clone();
    }

    let pun_refs: Vec<&str> = storyboard.pun_sources.iter().map(String::as_str).collect();
    let (script_report, mut warnings) = if let Some(b) = brief {
        let mut adjusted_brief = b.clone();
        if storyboard.delivery_kind == DeliveryKind::Dialogue {
            adjusted_brief.format = ComedyFormatKind::TwoPersonExchange;
        }
        let br = guard_comedy_script(&script, &adjusted_brief, &pun_refs, &effective_opts)?;
        (br.script_report, br.warnings)
    } else {
        let sr = check_script(&script, &effective_opts)?;
        let w = sr.warnings.clone();
        (sr, w)
    };
    // Pure Japanese title cards commonly use nominal phrasing without desu/masu endings.
    if storyboard
        .beats
        .iter()
        .all(|b| b.visual_scale == VisualScale::TitleCard)
    {
        warnings.retain(|w| {
            !(w.code == "COMEDY_AUDIENCE_REGISTER_MISMATCH"
                && w.beat_index.is_none()
                && w.message.contains("no polite endings"))
        });
    }

    if script_report.beats.len() != storyboard.beats.len() {
        return Err(UtError::Usage(
            "Each storyboard beat target_ja_line must parse to exactly one spoken beat.".into(),
        ));
    }

    let profile = SubtitleProfile::for_locale(&storyboard.target_lang);
    let mut evaluated_beats = Vec::with_capacity(storyboard.beats.len());
    let mut vtt_cues = Vec::with_capacity(storyboard.beats.len());
    let mut cursor_ms = 0u64;
    let mut max_caption_cps = 0.0f64;
    let mut netflix_ref_exceeded = 0usize;

    let brief_wants_deadpan = brief.is_some_and(|b| {
        contains_case_insensitive(&b.comic_target, "contrast")
            || contains_case_insensitive(&b.comic_target, "deadpan")
            || contains_case_insensitive(&b.comic_target, "understated")
            || contains_case_insensitive(&b.persona, "modest")
            || contains_case_insensitive(&b.persona, "understated")
    });

    for (idx, (sb_beat, parsed)) in storyboard
        .beats
        .iter()
        .zip(script_report.beats.iter())
        .enumerate()
    {
        let beat_num = idx + 1;
        let (start_ms, end_ms) = if let Some([s, e]) = sb_beat.cue_window_ms {
            if s >= e {
                return Err(UtError::Usage(format!(
                    "Beat '{}' cue_window_ms must have start < end.",
                    sb_beat.beat_id
                )));
            }
            if idx > 0 && s < cursor_ms {
                warnings.push(ComedyWarning {
                    code: "CUE_TIMING_OVERLAP".into(),
                    beat_index: Some(beat_num),
                    message: format!(
                        "Beat '{}' starts at {s} ms before prior cue ended at {cursor_ms} ms.",
                        sb_beat.beat_id
                    ),
                });
            }
            cursor_ms = e;
            (s, e)
        } else {
            let s = cursor_ms.saturating_add(u64::from(parsed.pause_ms));
            let e = s.saturating_add(parsed.estimated_speech_ms);
            cursor_ms = e;
            (s, e)
        };
        let duration_ms = end_ms.saturating_sub(start_ms);

        // 1. Visual context and shot digest integrity.
        if sb_beat.shot_id.trim().is_empty() || sb_beat.visual_context.trim().is_empty() {
            warnings.push(ComedyWarning {
                code: "VISUAL_CONTEXT_MISSING".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' is missing shot_id or visual_context; visual grounding cannot be verified.",
                    sb_beat.beat_id
                ),
            });
        }
        if !is_valid_sha256_hex(&sb_beat.shot_digest_sha256) {
            warnings.push(ComedyWarning {
                code: "SHOT_DIGEST_INVALID".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' has invalid shot_digest_sha256 (expected 64 lowercase hex chars).",
                    sb_beat.beat_id
                ),
            });
        }

        // 2. Voice persona continuity (for voiceover tracks).
        if storyboard.delivery_kind == DeliveryKind::Voiceover
            && sb_beat.voice_persona.trim() != storyboard.voice_persona_default.trim()
        {
            warnings.push(ComedyWarning {
                code: "VOICE_PERSONA_DRIFT".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' switches voice_persona '{}' away from default '{}'.",
                    sb_beat.beat_id, sb_beat.voice_persona, storyboard.voice_persona_default
                ),
            });
        }

        // 3. Offstage gloss separation.
        if let Some(gloss) = sb_beat.offstage_gloss.as_deref().map(str::trim)
            && gloss.len() >= 6
            && (contains_case_insensitive(&parsed.display, gloss)
                || contains_case_insensitive(&parsed.reading, gloss))
        {
            warnings.push(ComedyWarning {
                code: "OFFSTAGE_GLOSS_LEAK".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' leaks offstage_gloss into spoken/display text; keep glosses offstage.",
                    sb_beat.beat_id
                ),
            });
        }

        // 4. Unapproved English retention in Japanese beats.
        if storyboard.target_lang.eq_ignore_ascii_case("ja") {
            let unapproved = find_unapproved_english_words(
                &parsed.display,
                &sb_beat.allowed_english_terms,
                &sb_beat.protected_facts,
            );
            if !unapproved.is_empty() {
                warnings.push(ComedyWarning {
                    code: "UNAPPROVED_ENGLISH_RETAINED".into(),
                    beat_index: Some(beat_num),
                    message: format!(
                        "Beat '{}' retains unapproved English token(s) {:?}; localize to Japanese or explicitly list in allowed_english_terms.",
                        sb_beat.beat_id, unapproved
                    ),
                });
            }
        }

        // 5. Beat-level protected facts grounding.
        for fact in &sb_beat.protected_facts {
            let needle = fact.trim();
            if !needle.is_empty()
                && !parsed.display.contains(needle)
                && !parsed.reading.contains(needle)
            {
                warnings.push(ComedyWarning {
                    code: "BEAT_PROTECTED_FACT_MISSING".into(),
                    beat_index: Some(beat_num),
                    message: format!(
                        "Beat '{}' dropped protected fact '{}'.",
                        sb_beat.beat_id, needle
                    ),
                });
            }
        }

        // 6. Deadpan contrast, boast detection, unintended past-effort implication, and literal slogans.
        if let Some(hit) = UNINTENDED_EFFORT_MARKERS
            .iter()
            .find(|&&m| parsed.display.contains(m) || parsed.reading.contains(m))
        {
            warnings.push(ComedyWarning {
                code: "UNINTENDED_EFFORT_IMPLICATION".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' uses '{hit}', which can imply past effort was lacking; choose natural modest phrasing.",
                    sb_beat.beat_id
                ),
            });
        }

        if let Some(hit) = LITERAL_SLOGAN_MARKERS.iter().find(|&&m| {
            let allowed = sb_beat
                .allowed_english_terms
                .iter()
                .any(|t| contains_case_insensitive(t, m));
            !allowed
                && (contains_case_insensitive(&parsed.display, m)
                    || contains_case_insensitive(&parsed.reading, m))
        }) {
            warnings.push(ComedyWarning {
                code: "LITERAL_SLOGAN_MISMATCH".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' renders a literal gym/motivation slogan ('{hit}') instead of natural localized tone.",
                    sb_beat.beat_id
                ),
            });
        }

        if sb_beat.visual_scale == VisualScale::AbsurdHyperbole
            && sb_beat.narrator_stance == NarratorStance::UnderstatedDeadpan
            && storyboard.mode == LocalizationMode::AdaptHumor
            && let Some(hit) = BOASTFUL_JA_MARKERS
                .iter()
                .find(|&&m| parsed.display.contains(m) || parsed.reading.contains(m))
        {
            warnings.push(ComedyWarning {
                code: "DEADPAN_CONTRAST_BROKEN_BOAST".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' introduces bragging marker '{hit}' on an understated deadpan visual-hyperbole beat.",
                    sb_beat.beat_id
                ),
            });
        }

        if sb_beat.visual_scale == VisualScale::AbsurdHyperbole
            && sb_beat.narrator_stance == NarratorStance::Bragging
            && brief_wants_deadpan
        {
            warnings.push(ComedyWarning {
                code: "DEADPAN_NARRATOR_STANCE_MISMATCH".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' uses bragging narrator stance against a brief targeting understated deadpan contrast.",
                    sb_beat.beat_id
                ),
            });
        }

        if sb_beat.is_punchline_reveal
            && sb_beat.narrator_stance == NarratorStance::UnderstatedDeadpan
            && sb_beat.visual_scale == VisualScale::Ordinary
        {
            warnings.push(ComedyWarning {
                code: "VISUAL_CONTRAST_ABSENT".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Beat '{}' is marked as an understated visual punchline reveal, but paired visual_scale is ordinary (no absurd visual contrast).",
                    sb_beat.beat_id
                ),
            });
        }

        // 7. Faithful / serious factual mode must not invent hyperbolic achievements or drop slot bindings.
        if storyboard.mode == LocalizationMode::TranslateFaithful
            || sb_beat.narrator_stance == NarratorStance::SeriousFactual
        {
            for inv in &sb_beat.optional_inventions {
                let needle = inv.trim();
                if !needle.is_empty()
                    && (parsed.display.contains(needle) || parsed.reading.contains(needle))
                {
                    warnings.push(ComedyWarning {
                        code: "FACTUAL_MODE_INVENTION_LEAK".into(),
                        beat_index: Some(beat_num),
                        message: format!(
                            "Beat '{}' includes optional invention '{needle}' under faithful/serious factual mode.",
                            sb_beat.beat_id
                        ),
                    });
                }
            }
            for marker in HYPERBOLE_INVENTION_MARKERS {
                let in_protected = sb_beat.protected_facts.iter().any(|f| f.contains(marker));
                if !in_protected
                    && (parsed.display.contains(marker) || parsed.reading.contains(marker))
                {
                    warnings.push(ComedyWarning {
                        code: "FACTUAL_MODE_INVENTION_LEAK".into(),
                        beat_index: Some(beat_num),
                        message: format!(
                            "Beat '{}' introduces ungrounded hyperbole '{marker}' under faithful/serious factual mode.",
                            sb_beat.beat_id
                        ),
                    });
                }
            }
            let qa = ut_core::check_segment_qa(
                &SegmentIr::plain(&sb_beat.source_en),
                &SegmentIr::plain(&parsed.display),
                None,
                None,
                &QaConfig::new(&storyboard.source_lang, &storyboard.target_lang),
            );
            for w in qa
                .warnings
                .into_iter()
                .filter(|w| w.severity != Severity::Info)
            {
                warnings.push(ComedyWarning {
                    code: "FACTUAL_QA_MISMATCH".into(),
                    beat_index: Some(beat_num),
                    message: format!(
                        "Beat '{}' factual QA check flagged: {}",
                        sb_beat.beat_id, w.message
                    ),
                });
            }
        }

        // 8. Reveal window timing alignment (must not expose punchline before on-screen reveal).
        if let Some([r_start, r_end]) = sb_beat.reveal_window_ms {
            if r_start > r_end {
                return Err(UtError::Usage(format!(
                    "Beat '{}' reveal_window_ms must have start <= end.",
                    sb_beat.beat_id
                )));
            }
            if sb_beat.is_punchline_reveal || !sb_beat.punchline_tokens.is_empty() {
                if start_ms < r_start {
                    warnings.push(ComedyWarning {
                        code: "PREMATURE_PUNCHLINE_REVEAL".into(),
                        beat_index: Some(beat_num),
                        message: format!(
                            "Beat '{}' starts at {start_ms} ms before on-screen reveal window [{r_start}, {r_end}] ms.",
                            sb_beat.beat_id
                        ),
                    });
                } else if start_ms > r_end.saturating_add(LATE_SYNC_TOLERANCE_MS) {
                    warnings.push(ComedyWarning {
                        code: "LATE_PUNCHLINE_SYNC".into(),
                        beat_index: Some(beat_num),
                        message: format!(
                            "Beat '{}' starts at {start_ms} ms, more than {LATE_SYNC_TOLERANCE_MS} ms after reveal window end {r_end} ms.",
                            sb_beat.beat_id
                        ),
                    });
                }
            }
        }

        // 9. Closing greeting warmth & naturalness check.
        if sb_beat.is_closing_greeting
            && let Some(hit) = BLUNT_CLOSING_MARKERS
                .iter()
                .find(|&&m| parsed.display.contains(m) || parsed.reading.contains(m))
        {
            warnings.push(ComedyWarning {
                code: "CLOSING_WARMTH_MISMATCH".into(),
                beat_index: Some(beat_num),
                message: format!(
                    "Closing greeting beat '{}' uses blunt phrasing '{hit}' that clashes with a warm closing.",
                    sb_beat.beat_id
                ),
            });
        }

        // 10. Japanese caption reading load, line wrap, and typography checks.
        let caption_lines = wrap_caption_lines_ja(&parsed.display, &profile);
        let char_units: f64 = caption_lines
            .iter()
            .map(|l| subtitle_char_units(l, &profile))
            .sum();
        let dur_sec = (duration_ms as f64 / 1000.0).max(0.1);
        let cps = (char_units / dur_sec * 100.0).round() / 100.0;
        if cps > max_caption_cps {
            max_caption_cps = cps;
        }
        let exceeds_netflix =
            storyboard.target_lang.eq_ignore_ascii_case("ja") && cps > NETFLIX_JA_CPS_REFERENCE;
        if exceeds_netflix {
            netflix_ref_exceeded += 1;
        }
        let max_line_units = caption_lines
            .iter()
            .map(|l| subtitle_char_units(l, &profile))
            .fold(0.0f64, f64::max);
        if storyboard.target_lang.eq_ignore_ascii_case("ja") {
            if cps > PHONE_JA_MAX_CPS
                || caption_lines.len() > 2
                || max_line_units > PHONE_JA_MAX_LINE_UNITS
                || duration_ms < MIN_CAPTION_DURATION_MS
            {
                warnings.push(ComedyWarning {
                    code: "CAPTION_READING_SPEED_HIGH".into(),
                    beat_index: Some(beat_num),
                    message: format!(
                        "Beat '{}' Japanese caption load ({cps:.2} CPS, {max_line_units:.1} units/line, {} lines, {duration_ms} ms) exceeds phone-readable thresholds.",
                        sb_beat.beat_id,
                        caption_lines.len()
                    ),
                });
            }
            if has_ja_ascii_punctuation_mix(&parsed.display, &sb_beat.allowed_english_terms) {
                warnings.push(ComedyWarning {
                    code: "JA_CAPTION_TYPOGRAPHY".into(),
                    beat_index: Some(beat_num),
                    message: format!(
                        "Beat '{}' mixes ASCII punctuation or unmatched Japanese quotation brackets in caption text.",
                        sb_beat.beat_id
                    ),
                });
            }
        }

        let digest = beat_content_digest(
            sb_beat,
            &parsed.role,
            &parsed.display,
            &parsed.reading,
            parsed.pause_ms,
            start_ms,
            end_ms,
        );
        vtt_cues.push(SubtitleCue {
            index: beat_num,
            start_ms,
            end_ms,
            speaker: (!parsed.role.is_empty()).then(|| parsed.role.clone()),
            lines: caption_lines.clone(),
        });
        evaluated_beats.push(EvaluatedBeat {
            beat_id: sb_beat.beat_id.clone(),
            index: beat_num,
            shot_id: sb_beat.shot_id.clone(),
            shot_digest_sha256: sb_beat.shot_digest_sha256.clone(),
            role: parsed.role.clone(),
            voice_persona: sb_beat.voice_persona.clone(),
            display: parsed.display.clone(),
            reading: parsed.reading.clone(),
            pause_ms: parsed.pause_ms,
            start_ms,
            end_ms,
            duration_ms,
            caption_lines,
            caption_char_units: (char_units * 10.0).round() / 10.0,
            caption_cps: cps,
            exceeds_netflix_ja_cps_ref: exceeds_netflix,
            beat_digest_sha256: digest,
        });
    }

    // 11. Cross-beat premature punchline token leak check.
    for (idx, sb_beat) in storyboard.beats.iter().enumerate() {
        let Some([r_start, _]) = sb_beat.reveal_window_ms else {
            continue;
        };
        if sb_beat.punchline_tokens.is_empty() {
            continue;
        }
        for earlier in &evaluated_beats[..idx] {
            if earlier.start_ms >= r_start {
                continue;
            }
            for token in &sb_beat.punchline_tokens {
                let t = token.trim();
                if !t.is_empty() && (earlier.display.contains(t) || earlier.reading.contains(t)) {
                    warnings.push(ComedyWarning {
                        code: "PREMATURE_PUNCHLINE_LEAK".into(),
                        beat_index: Some(earlier.index),
                        message: format!(
                            "Beat '{}' mentions punchline token '{t}' at {} ms before beat '{}' reveal window ({r_start} ms).",
                            earlier.beat_id, earlier.start_ms, sb_beat.beat_id
                        ),
                    });
                }
            }
        }
    }

    let total_duration_ms = evaluated_beats.last().map_or(0, |b| b.end_ms);
    let total_seconds = (total_duration_ms as f64 / 1000.0 * 100.0).round() / 100.0;
    let within_duration_range = total_duration_ms >= storyboard.target_duration_range_ms[0]
        && total_duration_ms <= storyboard.target_duration_range_ms[1];
    if !within_duration_range {
        warnings.push(ComedyWarning {
            code: "SHORT_FILM_DURATION_OUT_OF_RANGE".into(),
            beat_index: None,
            message: format!(
                "Storyboard duration {total_duration_ms} ms ({total_seconds:.2} s) is outside target range [{}, {}] ms.",
                storyboard.target_duration_range_ms[0], storyboard.target_duration_range_ms[1]
            ),
        });
    }

    let webvtt = emit_webvtt(
        &vtt_cues,
        storyboard.delivery_kind == DeliveryKind::Dialogue,
    );
    let passed = warnings.is_empty();

    Ok(ShortFilmReport {
        schema_version: SCHEMA_VERSION,
        title: storyboard.title.clone(),
        mode: storyboard.mode,
        delivery_kind: storyboard.delivery_kind,
        passed,
        beats_count: evaluated_beats.len(),
        total_duration_ms,
        total_seconds,
        within_duration_range,
        target_duration_range_ms: storyboard.target_duration_range_ms,
        max_caption_cps,
        netflix_ja_cps_ref_exceeded_count: netflix_ref_exceeded,
        warnings,
        beats: evaluated_beats,
        webvtt,
        qualification_boundaries: QualificationBoundaries::default(),
    })
}

/// Validate a `.utset` JSON value's embedded storyboard (if present) and verify
/// that the top-level `.utset` `"script"` has not drifted from the storyboard beats.
pub fn validate_utset_storyboard(
    utset_obj: &serde_json::Value,
    utset_script: &str,
    brief: Option<&ComedyBrief>,
    opts: &ComedyCheckOptions,
) -> UtResult<Option<ShortFilmReport>> {
    let Some(sb) = parse_utset_storyboard(utset_obj)? else {
        return Ok(None);
    };
    let mut report = validate_storyboard(&sb, brief, opts)?;
    let expected_script = storyboard_to_script(&sb);
    let norm = |s: &str| {
        s.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    if norm(utset_script) != norm(&expected_script) {
        report.warnings.push(ComedyWarning {
            code: "STORYBOARD_SCRIPT_DRIFT".into(),
            beat_index: None,
            message: "Top-level .utset 'script' differs from embedded storyboard target_ja_line sequence.".into(),
        });
        report.passed = false;
    }
    Ok(Some(report))
}

fn prefix_vtt_blocks(vtt: &str, count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    let blocks: Vec<&str> = vtt.split("\n\n").collect();
    // Block 0 is "WEBVTT", followed by 1 block per cue.
    let take = (count + 1).min(blocks.len());
    blocks[..take].join("\n\n")
}

/// Verify targeted single-beat repair continuity between two storyboard revisions.
/// Catches untouched beat mutations, digest drift, earlier WebVTT cue changes,
/// voice persona drift, stale captions, and callback breakage.
pub fn verify_storyboard_repair(
    before: &ShortFilmStoryboard,
    after: &ShortFilmStoryboard,
    brief: Option<&ComedyBrief>,
    opts: &ComedyCheckOptions,
    target_beat_id: Option<&str>,
) -> UtResult<ShortFilmRepairReport> {
    let before_report = validate_storyboard(before, brief, opts)?;
    let after_report = validate_storyboard(after, brief, opts)?;

    let before_script = storyboard_to_script(before);
    let after_script = storyboard_to_script(after);
    let mut diff_opts = opts.clone();
    if diff_opts.setup.is_none() {
        diff_opts.setup = before
            .setup_callback_phrase
            .clone()
            .or_else(|| after.setup_callback_phrase.clone());
    }
    if after.delivery_kind == DeliveryKind::Dialogue {
        diff_opts.expect_dialogue = true;
    }
    let script_diff = diff_scripts(&before_script, &after_script, &diff_opts)?;

    let mut warnings = after_report.warnings.clone();
    if let Some(cb) = script_diff.callback_warning {
        warnings.push(cb);
    }

    let before_by_id: BTreeMap<&str, &EvaluatedBeat> = before_report
        .beats
        .iter()
        .map(|b| (b.beat_id.as_str(), b))
        .collect();
    let after_by_id: BTreeMap<&str, &EvaluatedBeat> = after_report
        .beats
        .iter()
        .map(|b| (b.beat_id.as_str(), b))
        .collect();

    if before_report.beats.len() != after_report.beats.len() {
        warnings.push(ComedyWarning {
            code: "REPAIR_BEAT_COUNT_CHANGED".into(),
            beat_index: None,
            message: format!(
                "Targeted repair changed beat count from {} to {}.",
                before_report.beats.len(),
                after_report.beats.len()
            ),
        });
    }

    let inferred_target: Option<String> = target_beat_id.map(ToString::to_string).or_else(|| {
        let changed: Vec<String> = before_report
            .beats
            .iter()
            .filter_map(|b| {
                let a = after_by_id.get(b.beat_id.as_str())?;
                (a.beat_digest_sha256 != b.beat_digest_sha256).then(|| b.beat_id.clone())
            })
            .collect();
        (changed.len() == 1).then(|| changed[0].clone())
    });

    let mut untouched_beats_preserved = 0usize;
    let mut mutated_untouched_beat_ids = Vec::new();
    let mut voice_continuity_preserved = true;

    for b in &before_report.beats {
        if inferred_target.as_deref() == Some(b.beat_id.as_str()) {
            if let Some(a) = after_by_id.get(b.beat_id.as_str())
                && a.voice_persona != b.voice_persona
            {
                voice_continuity_preserved = false;
                warnings.push(ComedyWarning {
                    code: "REPAIR_VOICE_CONTINUITY_BROKEN".into(),
                    beat_index: Some(a.index),
                    message: format!(
                        "Repaired beat '{}' changed voice_persona from '{}' to '{}'.",
                        b.beat_id, b.voice_persona, a.voice_persona
                    ),
                });
            }
            continue;
        }
        match after_by_id.get(b.beat_id.as_str()) {
            Some(a) if a.beat_digest_sha256 == b.beat_digest_sha256 && a.index == b.index => {
                untouched_beats_preserved += 1;
            }
            Some(a) => {
                mutated_untouched_beat_ids.push(b.beat_id.clone());
                if a.voice_persona != b.voice_persona {
                    voice_continuity_preserved = false;
                }
                warnings.push(ComedyWarning {
                    code: "REPAIR_UNTOUCHED_BEAT_MUTATED".into(),
                    beat_index: Some(a.index),
                    message: format!(
                        "Untouched beat '{}' changed digest or index during repair.",
                        b.beat_id
                    ),
                });
            }
            None => {
                mutated_untouched_beat_ids.push(b.beat_id.clone());
                warnings.push(ComedyWarning {
                    code: "REPAIR_UNTOUCHED_BEAT_MUTATED".into(),
                    beat_index: Some(b.index),
                    message: format!("Untouched beat '{}' was removed during repair.", b.beat_id),
                });
            }
        }
    }

    for a in &after_report.beats {
        if !before_by_id.contains_key(a.beat_id.as_str()) {
            mutated_untouched_beat_ids.push(a.beat_id.clone());
            warnings.push(ComedyWarning {
                code: "REPAIR_UNTOUCHED_BEAT_MUTATED".into(),
                beat_index: Some(a.index),
                message: format!(
                    "Unexpected new beat '{}' inserted during repair.",
                    a.beat_id
                ),
            });
        }
    }

    let earlier_count = inferred_target
        .as_deref()
        .and_then(|tid| before_report.beats.iter().position(|b| b.beat_id == tid))
        .unwrap_or(before_report.beats.len());
    let earlier_vtt_cues_byte_identical = prefix_vtt_blocks(&before_report.webvtt, earlier_count)
        == prefix_vtt_blocks(&after_report.webvtt, earlier_count);
    if !earlier_vtt_cues_byte_identical {
        warnings.push(ComedyWarning {
            code: "REPAIR_EARLIER_CUE_DRIFT".into(),
            beat_index: None,
            message: "WebVTT cues preceding the repaired beat changed bytes or timings.".into(),
        });
    }

    let stale_captions_remaining = if let Some(tid) = inferred_target.as_deref()
        && let (Some(b), Some(a)) = (before_by_id.get(tid), after_by_id.get(tid))
        && b.display != a.display
    {
        let target_vtt_block = after_report.webvtt.split("\n\n").nth(a.index).unwrap_or("");
        target_vtt_block.contains(&b.display) && !a.display.contains(&b.display)
    } else {
        false
    };
    if stale_captions_remaining {
        warnings.push(ComedyWarning {
            code: "REPAIR_STALE_CAPTION".into(),
            beat_index: None,
            message: "Repaired beat caption still contains stale text from the prior revision."
                .into(),
        });
    }

    let untouched_digests_identical = mutated_untouched_beat_ids.is_empty()
        && before_report.beats.len() == after_report.beats.len();
    let delta_ms = i64::try_from(after_report.total_duration_ms)
        .unwrap_or(i64::MAX)
        .saturating_sub(i64::try_from(before_report.total_duration_ms).unwrap_or(i64::MAX));
    let passed = warnings.is_empty()
        && untouched_digests_identical
        && earlier_vtt_cues_byte_identical
        && voice_continuity_preserved
        && !stale_captions_remaining;

    Ok(ShortFilmRepairReport {
        schema_version: SCHEMA_VERSION,
        passed,
        target_beat_id: inferred_target,
        before_beats: before_report.beats.len(),
        after_beats: after_report.beats.len(),
        untouched_beats_preserved,
        mutated_untouched_beat_ids,
        untouched_digests_identical,
        earlier_vtt_cues_byte_identical,
        voice_continuity_preserved,
        stale_captions_remaining,
        reusable_audio_beats: script_diff.reusable_audio_beats,
        rerender_audio_beats: script_diff.rerender_audio_beats,
        before_duration_ms: before_report.total_duration_ms,
        after_duration_ms: after_report.total_duration_ms,
        delta_ms,
        warnings,
        after_report,
        qualification_boundaries: QualificationBoundaries::default(),
    })
}

/// Non-destructively repair a single beat in a `.utset` storyboard file and verify continuity.
pub fn repair_single_beat_in_utset_file(
    utset_path: &Path,
    beat_id: &str,
    new_target_ja_line: &str,
    opts: &ComedyCheckOptions,
) -> UtResult<(serde_json::Value, ShortFilmRepairReport)> {
    let (_, mut utset_val) = read_bounded_utset_json(utset_path)?;
    let before_sb = parse_utset_storyboard(&utset_val)?.ok_or_else(|| {
        UtError::Usage(
            "Input .utset file does not contain an embedded 'storyboard' section.".into(),
        )
    })?;

    // Validate the replacement line as a single valid beat before mutating anything.
    let parsed_new = parse_script_beats(new_target_ja_line.trim(), opts.gap_ms)?;
    if parsed_new.len() != 1 {
        return Err(UtError::Usage(
            "Single-beat repair requires exactly one non-empty spoken line.".into(),
        ));
    }

    let mut after_sb = before_sb.clone();
    let target_beat = after_sb
        .beats
        .iter_mut()
        .find(|b| b.beat_id == beat_id)
        .ok_or_else(|| UtError::Usage(format!("Beat '{beat_id}' not found in storyboard.")))?;
    if target_beat.locked {
        return Err(UtError::Usage(format!(
            "Beat '{beat_id}' is locked and cannot be silently overwritten."
        )));
    }
    target_beat.target_ja_line = new_target_ja_line.trim().to_string();

    let embedded_brief = extract_brief_from_utset(&utset_val);
    let report = verify_storyboard_repair(
        &before_sb,
        &after_sb,
        embedded_brief.as_ref(),
        opts,
        Some(beat_id),
    )?;

    if let Some(obj) = utset_val.as_object_mut() {
        obj.insert(
            "script".into(),
            serde_json::Value::String(storyboard_to_script(&after_sb)),
        );
        obj.insert("storyboard".into(), serde_json::to_value(&after_sb)?);
    }

    Ok((utset_val, report))
}

/// Compare two `.utset` files when both embed `"storyboard"` sections.
pub fn diff_utset_storyboards(
    before_path: &Path,
    after_path: &Path,
    opts: &ComedyCheckOptions,
) -> UtResult<Option<ShortFilmRepairReport>> {
    if !before_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("utset"))
        || !after_path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("utset"))
    {
        return Ok(None);
    }
    let (_, before_val) = read_bounded_utset_json(before_path)?;
    let (_, after_val) = read_bounded_utset_json(after_path)?;
    let (Some(before_sb), Some(after_sb)) = (
        parse_utset_storyboard(&before_val)?,
        parse_utset_storyboard(&after_val)?,
    ) else {
        return Ok(None);
    };
    let embedded_brief =
        extract_brief_from_utset(&after_val).or_else(|| extract_brief_from_utset(&before_val));
    let report =
        verify_storyboard_repair(&before_sb, &after_sb, embedded_brief.as_ref(), opts, None)?;
    Ok(Some(report))
}

fn extract_brief_from_utset(utset_val: &serde_json::Value) -> Option<ComedyBrief> {
    for key in ["comedy_brief", "brief"] {
        if let Some(obj) = utset_val.get(key)
            && obj.is_object()
            && let Ok(brief) = serde_json::from_value::<ComedyBrief>(obj.clone())
        {
            return Some(brief);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_digest(tag: &str) -> String {
        sha256_str(tag).0
    }

    fn sample_brief() -> ComedyBrief {
        ComedyBrief {
            format: ComedyFormatKind::SoloBit,
            venue: "Year-end family gathering video".into(),
            relationship: "warm family and close friends".into(),
            persona: "modest older craftsman narrator".into(),
            language_level: "polite natural Japanese".into(),
            protected_facts: vec!["パン".into(), "今年".into()],
            comic_target:
                "understated deadpan contrast between modest narration and absurd visual scale"
                    .into(),
            boundaries: vec!["no Kansai stereotype".into(), "forbid:自慢".into()],
            invention_tag: "fictional_craftsman_bakery".into(),
        }
    }

    fn sample_storyboard() -> ShortFilmStoryboard {
        ShortFilmStoryboard {
            schema_version: 1,
            title: "Ordinary Year at the Hearth".into(),
            mode: LocalizationMode::AdaptHumor,
            delivery_kind: DeliveryKind::Voiceover,
            source_lang: "en".into(),
            target_lang: "ja".into(),
            target_duration_range_ms: [10_000, 30_000],
            fiction_boundary_note: "Entirely fictional adult craftsman; neutral synthetic placeholder shots.".into(),
            voice_persona_default: "narrator_calm_ja".into(),
            setup_callback_phrase: Some("普通".into()),
            pun_sources: Vec::new(),
            beats: vec![
                StoryboardBeat {
                    beat_id: "beat-01".into(),
                    shot_id: "shot-01".into(),
                    shot_digest_sha256: sample_digest("shot-01-ordinary-kitchen"),
                    visual_context: "Fictional older baker wiping flour from an ordinary wooden table.".into(),
                    visual_scale: VisualScale::Ordinary,
                    source_en: "It was a pretty ordinary year at home.".into(),
                    target_ja_line: "今年は本当に普通の一年でした。".into(),
                    offstage_gloss: Some("This year was truly an ordinary year.".into()),
                    rationale: Some("Modest deadpan setup.".into()),
                    protected_facts: vec!["今年".into()],
                    optional_inventions: Vec::new(),
                    allowed_english_terms: Vec::new(),
                    reveal_window_ms: None,
                    cue_window_ms: Some([0, 4_500]),
                    is_punchline_reveal: false,
                    punchline_tokens: Vec::new(),
                    is_closing_greeting: false,
                    narrator_stance: NarratorStance::UnderstatedDeadpan,
                    voice_persona: "narrator_calm_ja".into(),
                    locked: false,
                },
                StoryboardBeat {
                    beat_id: "beat-02".into(),
                    shot_id: "shot-02".into(),
                    shot_digest_sha256: sample_digest("shot-02-trophy-loaf"),
                    visual_context: "Two helpers carry a trophy-sized loaf of sourdough bread across the yard.".into(),
                    visual_scale: VisualScale::AbsurdHyperbole,
                    source_en: "I just baked a little bread on weekends.".into(),
                    target_ja_line: "[600] 週末に少しパンを焼いたくらいです。".into(),
                    offstage_gloss: Some("I just baked a little bread on weekends.".into()),
                    rationale: Some("Understated delivery lands after the giant loaf enters frame.".into()),
                    protected_facts: vec!["パン".into()],
                    optional_inventions: vec!["トロフィーサイズのパン".into()],
                    allowed_english_terms: Vec::new(),
                    reveal_window_ms: Some([5_000, 9_500]),
                    cue_window_ms: Some([5_200, 9_800]),
                    is_punchline_reveal: true,
                    punchline_tokens: vec!["パン".into()],
                    is_closing_greeting: false,
                    narrator_stance: NarratorStance::UnderstatedDeadpan,
                    voice_persona: "narrator_calm_ja".into(),
                    locked: false,
                },
                StoryboardBeat {
                    beat_id: "beat-03".into(),
                    shot_id: "shot-03".into(),
                    shot_digest_sha256: sample_digest("shot-03-warm-greeting"),
                    visual_context: "Fictional baker and partner smiling beside a warm lantern, bowing gently.".into(),
                    visual_scale: VisualScale::WarmClosing,
                    source_en: "Thanks to everyone, it was a healthy ordinary year. Wishing you a wonderful new year.".into(),
                    target_ja_line: "[500] おかげさまで普通の元気な一年でした。どうぞよいお年を。".into(),
                    offstage_gloss: Some("Thanks to all of you, it was an ordinary healthy year. Happy New Year.".into()),
                    rationale: Some("Warm sincere closing candidate with setup callback.".into()),
                    protected_facts: vec!["おかげさまで".into()],
                    optional_inventions: Vec::new(),
                    allowed_english_terms: Vec::new(),
                    reveal_window_ms: None,
                    cue_window_ms: Some([10_300, 17_000]),
                    is_punchline_reveal: false,
                    punchline_tokens: Vec::new(),
                    is_closing_greeting: true,
                    narrator_stance: NarratorStance::AffectionateWarm,
                    voice_persona: "narrator_calm_ja".into(),
                    locked: false,
                },
            ],
        }
    }

    #[test]
    fn valid_deadpan_storyboard_passes_and_emits_honest_boundaries() {
        let sb = sample_storyboard();
        let brief = sample_brief();
        let report = validate_storyboard(&sb, Some(&brief), &ComedyCheckOptions::default())
            .expect("valid storyboard");
        assert!(report.passed, "{:?}", report.warnings);
        assert!(report.within_duration_range);
        assert!(report.webvtt.starts_with("WEBVTT"));
        assert!(
            report
                .qualification_boundaries
                .automated_offline_checks_only
        );
        assert!(
            !report
                .qualification_boundaries
                .native_japanese_reviewer_verified
        );
        assert!(!report.qualification_boundaries.live_audio_voice_rendered);
    }

    #[test]
    fn catches_premature_reveal_effort_implication_slogan_boast_and_factual_leak() {
        let brief = sample_brief();

        // 1. Premature punchline reveal before visual window.
        let mut premature = sample_storyboard();
        premature.beats[1].cue_window_ms = Some([4_600, 9_500]);
        let r1 = validate_storyboard(&premature, Some(&brief), &ComedyCheckOptions::default())
            .expect("premature");
        assert!(
            r1.warnings
                .iter()
                .any(|w| w.code == "PREMATURE_PUNCHLINE_REVEAL"),
            "{:?}",
            r1.warnings
        );

        // 2. Unintended past-effort implication ("tried harder this year").
        let mut effort = sample_storyboard();
        effort.beats[1].target_ja_line = "[600] 今年はパンをもっと頑張りました。".into();
        let r2 = validate_storyboard(&effort, Some(&brief), &ComedyCheckOptions::default())
            .expect("effort");
        assert!(
            r2.warnings
                .iter()
                .any(|w| w.code == "UNINTENDED_EFFORT_IMPLICATION"),
            "{:?}",
            r2.warnings
        );

        // 3. Literal gym slogan on closing beat.
        let mut slogan = sample_storyboard();
        slogan.beats[2].target_ja_line =
            "[500] おかげさまで普通の年でした。痛みなくして得るものなしです。".into();
        let r3 = validate_storyboard(&slogan, Some(&brief), &ComedyCheckOptions::default())
            .expect("slogan");
        assert!(
            r3.warnings
                .iter()
                .any(|w| w.code == "LITERAL_SLOGAN_MISMATCH"),
            "{:?}",
            r3.warnings
        );

        // 4. Boastful narrator breaks deadpan contrast.
        let mut boast = sample_storyboard();
        boast.beats[1].target_ja_line = "[600] 世界一のパンですごいでしょ。".into();
        let r4 = validate_storyboard(&boast, Some(&brief), &ComedyCheckOptions::default())
            .expect("boast");
        assert!(
            r4.warnings
                .iter()
                .any(|w| w.code == "DEADPAN_CONTRAST_BROKEN_BOAST"),
            "{:?}",
            r4.warnings
        );

        // 5. Serious factual mode prohibits invented hyperbole.
        let mut factual = sample_storyboard();
        factual.mode = LocalizationMode::TranslateFaithful;
        factual.beats[1].narrator_stance = NarratorStance::SeriousFactual;
        factual.beats[1].target_ja_line = "[600] 週末にトロフィーサイズのパンを焼きました。".into();
        let r5 = validate_storyboard(&factual, Some(&brief), &ComedyCheckOptions::default())
            .expect("factual");
        assert!(
            r5.warnings
                .iter()
                .any(|w| w.code == "FACTUAL_MODE_INVENTION_LEAK"),
            "{:?}",
            r5.warnings
        );

        // 6. Ordinary visual paired with understated deadpan reveal flags missing contrast.
        let mut ordinary = sample_storyboard();
        ordinary.beats[1].visual_scale = VisualScale::Ordinary;
        let r6 = validate_storyboard(&ordinary, Some(&brief), &ComedyCheckOptions::default())
            .expect("ordinary");
        assert!(
            r6.warnings
                .iter()
                .any(|w| w.code == "VISUAL_CONTRAST_ABSENT"),
            "{:?}",
            r6.warnings
        );
    }

    #[test]
    fn targeted_single_beat_repair_preserves_untouched_beats_and_catches_wholesale_rewrite() {
        let brief = sample_brief();
        let before = sample_storyboard();
        let mut good_after = before.clone();
        good_after.beats[2].target_ja_line =
            "[500] おかげさまで普通の穏やかな一年でした。皆さん、どうぞよいお年を。".into();
        let ok = verify_storyboard_repair(
            &before,
            &good_after,
            Some(&brief),
            &ComedyCheckOptions::default(),
            Some("beat-03"),
        )
        .expect("good repair");
        assert!(ok.passed, "{:?}", ok.warnings);
        assert_eq!(ok.untouched_beats_preserved, 2);
        assert!(ok.untouched_digests_identical);
        assert!(ok.earlier_vtt_cues_byte_identical);
        assert_eq!(ok.reusable_audio_beats, 2);
        assert_eq!(ok.rerender_audio_beats, 1);

        // Unguarded wholesale rewrite mutates untouched beat-01 as well.
        let mut wholesale = good_after.clone();
        wholesale.beats[0].target_ja_line = "今年もまあ普通の年でした。".into();
        let bad = verify_storyboard_repair(
            &before,
            &wholesale,
            Some(&brief),
            &ComedyCheckOptions::default(),
            Some("beat-03"),
        )
        .expect("wholesale");
        assert!(!bad.passed);
        assert!(!bad.untouched_digests_identical);
        assert!(!bad.earlier_vtt_cues_byte_identical);
        assert!(
            bad.warnings
                .iter()
                .any(|w| w.code == "REPAIR_UNTOUCHED_BEAT_MUTATED"),
            "{:?}",
            bad.warnings
        );
    }
}
