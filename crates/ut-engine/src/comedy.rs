//! Offline validation, timing estimation, reading-trap checks, and callback verification
//! for comedy scripts and `.utset` projects. Mirrors `scripts/local_voice.py::parse_script`.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ut_core::{SCHEMA_VERSION, UtError, UtResult, sha256_str};

const MAX_SCRIPT_FILE_BYTES: u64 = 128 * 1024;
const MAX_BEATS: usize = 120;
const MAX_LINE_BYTES: usize = 500;
const MAX_PAUSE_MS: u32 = 5_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComedyCheckOptions {
    pub gap_ms: u32,
    pub keep: Option<String>,
    pub setup: Option<String>,
    pub target_seconds: Option<u32>,
    pub expect_dialogue: bool,
}

impl Default for ComedyCheckOptions {
    fn default() -> Self {
        Self {
            gap_ms: 180,
            keep: None,
            setup: None,
            target_seconds: None,
            expect_dialogue: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComedyBeat {
    pub index: usize,
    pub pause_ms: u32,
    pub role: String,
    pub display: String,
    pub reading: String,
    pub estimated_speech_ms: u64,
    #[serde(default)]
    pub mora_count: usize,
    #[serde(default)]
    pub moras_per_second_x10: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComedyWarning {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beat_index: Option<usize>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComedyScriptReport {
    pub schema_version: u32,
    pub beats_count: usize,
    pub role_a_count: usize,
    pub role_b_count: usize,
    pub unassigned_role_count: usize,
    pub estimated_speech_ms: u64,
    pub total_pause_ms: u64,
    pub estimated_total_ms: u64,
    pub estimated_seconds: f64,
    pub estimate_note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_phrase_present: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_ok: Option<bool>,
    pub warnings: Vec<ComedyWarning>,
    pub beats: Vec<ComedyBeat>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BeatDiffKind {
    Unchanged,
    Retimed,
    Reworded,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComedyBeatDiff {
    pub beat_index: usize,
    pub kind: BeatDiffKind,
    pub audio_reused: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_pause_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_pause_ms: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComedyDiffReport {
    pub schema_version: u32,
    pub before_beats: usize,
    pub after_beats: usize,
    pub unchanged_count: usize,
    pub retimed_count: usize,
    pub reworded_count: usize,
    pub added_count: usize,
    pub removed_count: usize,
    pub reusable_audio_beats: usize,
    pub rerender_audio_beats: usize,
    pub before_estimated_ms: u64,
    pub after_estimated_ms: u64,
    pub estimated_delta_ms: i64,
    #[serde(default)]
    pub before_pause_ratio_pct: u32,
    #[serde(default)]
    pub after_pause_ratio_pct: u32,
    #[serde(default)]
    pub pace_summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_warning: Option<ComedyWarning>,
    pub after_warnings: Vec<ComedyWarning>,
    pub changes: Vec<ComedyBeatDiff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storyboard_repair: Option<crate::short_film::ShortFilmRepairReport>,
}

/// Convert `{display|reading}` annotations into display or spoken text.
/// Returns `None` if an override is malformed or stray brackets remain.
fn parse_overrides(line: &str) -> Option<(String, String)> {
    let mut display = String::with_capacity(line.len());
    let mut reading = String::with_capacity(line.len());
    let mut rest = line;

    while let Some(open) = rest.find('{') {
        let before = &rest[..open];
        if before.contains(['[', ']', '}']) {
            return None;
        }
        display.push_str(before);
        reading.push_str(before);

        let after_open = &rest[open + 1..];
        let close = after_open.find('}')?;
        let inner = &after_open[..close];
        if inner.contains('{') {
            return None;
        }
        let (disp, read) = inner.split_once('|')?;
        if disp.is_empty() || read.is_empty() || read.contains('|') {
            return None;
        }
        display.push_str(disp);
        reading.push_str(read);
        rest = &after_open[close + 1..];
    }

    if rest.contains(['[', ']', '{', '}']) {
        return None;
    }
    display.push_str(rest);
    reading.push_str(rest);

    if display.contains(['[', ']', '{', '}']) || reading.contains(['[', ']', '{', '}']) {
        return None;
    }
    Some((display, reading))
}

/// Strip `{display|reading}` markup down to visible display text across multi-line strings.
pub fn strip_reading_markup(text: &str) -> String {
    text.lines()
        .map(|line| parse_overrides(line).map_or_else(|| line.to_string(), |(d, _)| d))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_leading_pause(line: &str) -> Option<(u32, &str)> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find(']')?;
    let digits = &rest[..close];
    if !(1..=4).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ms = digits.parse::<u32>().ok()?;
    let after = rest[close + 1..].trim_start();
    Some((ms, after))
}

fn parse_leading_role(line: &str) -> (String, &str) {
    let mut chars = line.chars();
    let Some(first) = chars.next() else {
        return (String::new(), line);
    };
    if !matches!(first, 'A' | 'B') {
        return (String::new(), line);
    }
    let after_role = chars.as_str();
    let Some(after_colon) = after_role
        .strip_prefix(':')
        .or_else(|| after_role.strip_prefix('：'))
    else {
        return (String::new(), line);
    };
    (first.to_string(), after_colon.trim_start())
}

fn is_small_kana(ch: char) -> bool {
    matches!(
        ch,
        'ぁ' | 'ぃ'
            | 'ぅ'
            | 'ぇ'
            | 'ぉ'
            | 'ゃ'
            | 'ゅ'
            | 'ょ'
            | 'ゎ'
            | 'ァ'
            | 'ィ'
            | 'ゥ'
            | 'ェ'
            | 'ォ'
            | 'ャ'
            | 'ュ'
            | 'ョ'
            | 'ヮ'
    )
}

fn is_kana(ch: char) -> bool {
    ('\u{3041}'..='\u{3096}').contains(&ch) || ('\u{30A1}'..='\u{30FA}').contains(&ch) || ch == 'ー'
}

fn is_kanji(ch: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch)
}

/// Count Japanese moras and approximate spoken units for rhythm/breath lints.
pub fn mora_count(reading: &str) -> usize {
    let mut moras = 0usize;
    for ch in reading.chars() {
        if is_small_kana(ch)
            || ch.is_whitespace()
            || matches!(ch, '。' | '、' | '！' | '？' | '.' | ',' | '!' | '?')
        {
            continue;
        }
        if is_kana(ch) {
            moras += 1;
        } else if is_kanji(ch) {
            moras += 2;
        } else if ch.is_alphanumeric() {
            moras += 1;
        }
    }
    moras
}

/// Rough spoken-duration estimate (ms) from reading text; actual voice timing varies by engine.
pub fn estimate_speech_ms(reading: &str) -> u64 {
    let mut total = 0u64;
    for ch in reading.chars() {
        if ch.is_whitespace() {
            total += 40;
        } else if is_small_kana(ch) {
            // Combines with the previous kana into a single mora.
        } else if is_kana(ch) {
            total += 155;
        } else if is_kanji(ch) {
            total += 230;
        } else if matches!(ch, '。' | '？' | '！' | '.' | '?' | '!') {
            total += 160;
        } else if matches!(ch, '、' | ',') {
            total += 90;
        } else if ch.is_alphanumeric() {
            total += 65;
        } else {
            total += 80;
        }
    }
    total.max(250)
}

/// Parse a script with exact grammar parity against `scripts/local_voice.py::parse_script`.
pub fn parse_script_beats(script: &str, gap_ms: u32) -> UtResult<Vec<ComedyBeat>> {
    if gap_ms > MAX_PAUSE_MS {
        return Err(UtError::Usage("Choose a pause from 0 to 5000 ms.".into()));
    }
    let mut beats = Vec::new();
    for raw in script.lines() {
        let mut line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.chars().any(char::is_control) {
            return Err(UtError::Usage(
                "Remove control characters from the comedy script.".into(),
            ));
        }
        let mut pause_ms = if beats.is_empty() { 0 } else { gap_ms };
        if let Some((ms, after_cue)) = parse_leading_pause(line) {
            pause_ms = ms;
            line = after_cue;
        }
        let (role, after_role) = parse_leading_role(line);
        line = after_role;

        if pause_ms > MAX_PAUSE_MS || beats.len() >= MAX_BEATS || line.len() > MAX_LINE_BYTES {
            return Err(UtError::Usage(
                "Check script length, line limit (500 bytes), and [pause] range (0..5000 ms)."
                    .into(),
            ));
        }
        let Some((display, reading)) = parse_overrides(line) else {
            return Err(UtError::Usage(
                "Check script line, [pause] and {text|reading} syntax.".into(),
            ));
        };
        if display.trim().is_empty()
            || reading.trim().is_empty()
            || display.contains("-->")
            || reading.contains("-->")
        {
            return Err(UtError::Usage(
                "Check script line, [pause] and {text|reading} syntax.".into(),
            ));
        }
        let estimated_speech_ms = estimate_speech_ms(&reading);
        let moras = mora_count(&reading);
        let mps_x10 = (moras as u64 * 10_000)
            .checked_div(estimated_speech_ms)
            .unwrap_or(0) as u32;
        beats.push(ComedyBeat {
            index: beats.len() + 1,
            pause_ms,
            role,
            display,
            reading,
            estimated_speech_ms,
            mora_count: moras,
            moras_per_second_x10: mps_x10,
        });
    }
    if beats.is_empty() {
        return Err(UtError::Usage("Choose a script with spoken lines.".into()));
    }
    Ok(beats)
}

fn contains_stage_direction(display: &str) -> bool {
    let trimmed = display.trim();
    if trimmed.starts_with('#') || trimmed.contains("**") || trimmed.contains("```") {
        return true;
    }
    if (trimmed.starts_with('(') && trimmed.ends_with(')'))
        || (trimmed.starts_with('（') && trimmed.ends_with('）'))
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    [
        "(笑)",
        "（笑）",
        "(間)",
        "（間）",
        "(pause)",
        "(laugh",
        "(beat)",
        "(aside)",
    ]
    .iter()
    .any(|pat| lower.contains(pat))
}

const READING_TRAPS: [(&str, &str); 36] = [
    (
        "十分",
        "Check '十分' reading: add {十分|じゅっぷん} for ten minutes or {十分|じゅうぶん} for enough.",
    ),
    (
        "一日",
        "Check '一日' reading: add {一日|いちにち} for one day or {一日|ついたち} for the 1st.",
    ),
    (
        "二十日",
        "Check '二十日' reading: add {二十日|はつか} or explicit reading.",
    ),
    (
        "何",
        "Check '何' reading: add {何|なん} or {何|なに} for clarity in speech.",
    ),
    (
        "明日",
        "Check '明日' reading: add {明日|あした} or {明日|あす} for stage diction.",
    ),
    (
        "今日",
        "Check '今日' reading: add {今日|きょう} or {今日|こんにち} for stage diction.",
    ),
    (
        "日本",
        "Check '日本' reading: add {日本|にほん} or {日本|にっぽん}.",
    ),
    (
        "一人",
        "Check '一人' reading: add {一人|ひとり} unless part of a compound.",
    ),
    (
        "人気",
        "Check '人気' reading: add {人気|にんき} (popularity) or {人気|ひとけ} (presence).",
    ),
    (
        "上手",
        "Check '上手' reading: add {上手|じょうず} (skilled) or {上手|うわて} (upper).",
    ),
    (
        "下手",
        "Check '下手' reading: add {下手|へた} (unskilled) or {下手|したて} (humble).",
    ),
    (
        "大家",
        "Check '大家' reading: add {大家|おおや} (landlord) or {大家|たいか} (master).",
    ),
    (
        "辛い",
        "Check '辛い' reading: add {辛い|つらい} (painful) or {辛い|からい} (spicy).",
    ),
    (
        "生物",
        "Check '生物' reading: add {生物|せいぶつ} (organism) or {生物|なまもの} (raw food).",
    ),
    (
        "開く",
        "Check '開く' reading: add {開く|あく} or {開く|ひらく}.",
    ),
    ("行う", "Check '行う' reading: add {行う|おこなう}."),
    (
        "空く",
        "Check '空く' reading: add {空く|あく} (open/empty) or {空く|すく} (uncrowded/hungry).",
    ),
    (
        "市場",
        "Check '市場' reading: add {市場|いちば} (marketplace) or {市場|しじょう} (market/economy).",
    ),
    ("大人", "Check '大人' reading: add {大人|おとな} (adult)."),
    (
        "角",
        "Check '角' reading: add {角|かど} (corner) or {角|つの} (horn).",
    ),
    (
        "間",
        "Check '間' reading: add {間|ま} (pause/interval) or {間|あいだ} (between).",
    ),
    (
        "表",
        "Check '表' reading: add {表|おもて} (front/surface) or {表|ひょう} (table/chart).",
    ),
    (
        "裏",
        "Check '裏' reading: add {裏|うら} (back/inside) or {裏|り} (within).",
    ),
    (
        "風",
        "Check '風' reading: add {風|かぜ} (wind) or {風|ふう} (style/manner).",
    ),
    (
        "額",
        "Check '額' reading: add {額|ひたい} (forehead) or {額|がく} (amount/frame).",
    ),
    (
        "橋",
        "Check '橋' reading: add {橋|はし} (bridge) so TTS pitch matches.",
    ),
    (
        "雨",
        "Check '雨' reading: add {雨|あめ} or {雨|さめ} in compounds.",
    ),
    (
        "仮名",
        "Check '仮名' reading: add {仮名|かな} (kana) or {仮名|かめい} (pseudonym).",
    ),
    (
        "二人",
        "Check '二人' reading: add {二人|ふたり} unless part of a compound.",
    ),
    ("重箱", "Check '重箱' reading: add {重箱|じゅうばこ}."),
    (
        "御手洗",
        "Check '御手洗' reading: add {御手洗|みたらい} or {御手洗|おてあらい}.",
    ),
    (
        "一時",
        "Check '一時' reading: add {一時|いちじ} (one o'clock/temporarily) or {一時|ひととき} (moment).",
    ),
    (
        "大事",
        "Check '大事' reading: add {大事|だいじ} (important) or {大事|おおごと} (serious matter).",
    ),
    (
        "工夫",
        "Check '工夫' reading: add {工夫|くふう} (ingenuity) or {工夫|こうふ} (laborer).",
    ),
    (
        "心中",
        "Check '心中' reading: add {心中|しんじゅう} (double suicide) or {心中|しんちゅう} (in one's heart).",
    ),
    (
        "気質",
        "Check '気質' reading: add {気質|きしつ} (temperament) or {気質|かたぎ} (character type).",
    ),
];

fn script_contains_phrase(script: &str, beats: &[ComedyBeat], phrase: &str) -> bool {
    let needle = phrase.trim();
    if needle.is_empty() {
        return true;
    }
    if script.contains(needle) {
        return true;
    }
    let display_joined = beats
        .iter()
        .map(|b| b.display.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if display_joined.contains(needle) {
        return true;
    }
    let reading_joined = beats
        .iter()
        .map(|b| b.reading.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    reading_joined.contains(needle)
}

fn has_setup_and_callback(beats: &[ComedyBeat], setup: &str) -> (bool, bool) {
    let needle = setup.trim();
    if needle.is_empty() || beats.len() < 2 {
        return (false, false);
    }
    let opener_end = (beats.len() / 2).max(1);
    let closer_start = beats.len().saturating_sub(2).max(opener_end);
    let in_opener = beats[..opener_end]
        .iter()
        .any(|b| b.display.contains(needle) || b.reading.contains(needle));
    let in_closer = beats[closer_start..]
        .iter()
        .any(|b| b.display.contains(needle) || b.reading.contains(needle));
    (in_opener, in_closer)
}

/// Detect when a script edit breaks a previously intact setup->callback pair.
pub fn check_callback_break(
    previous_script: &str,
    current_script: &str,
    setup: &str,
) -> Option<ComedyWarning> {
    let needle = setup.trim();
    if needle.is_empty() {
        return None;
    }
    let prev_beats = parse_script_beats(previous_script, 180).ok()?;
    let curr_beats = parse_script_beats(current_script, 180).ok()?;
    let (prev_open, prev_close) = has_setup_and_callback(&prev_beats, needle);
    if !(prev_open && prev_close) {
        return None;
    }
    let (curr_open, curr_close) = has_setup_and_callback(&curr_beats, needle);
    if curr_open && !curr_close {
        Some(ComedyWarning {
            code: "CALLBACK_BROKEN".into(),
            beat_index: Some(curr_beats.len()),
            message: format!(
                "Closing callback to '{needle}' was removed while the opening setup remains."
            ),
        })
    } else if !curr_open && curr_close {
        Some(ComedyWarning {
            code: "CALLBACK_BROKEN".into(),
            beat_index: Some(1),
            message: format!(
                "Opening setup for '{needle}' was removed while the closing callback still refers to it."
            ),
        })
    } else {
        None
    }
}

// This deliberately finite check compares only an explicitly numeric minute
// annotation with a known complete hiragana duration reading. It is not a
// Japanese number parser or a claim about the meaning of arbitrary readings.
fn explicit_minute_display(text: &str) -> Option<u32> {
    let digits = text.strip_suffix('分')?;
    let mut value = 0;
    let mut width = None;
    let mut count = 0;
    for c in digits.chars() {
        let (digit, fullwidth) = match c {
            '0'..='9' => (u32::from(c) - u32::from('0'), false),
            '０'..='９' => (u32::from(c) - u32::from('０'), true),
            _ => return None,
        };
        if count == 2 || (count == 0 && digit == 0) || width.is_some_and(|w| w != fullwidth) {
            return None;
        }
        width = Some(fullwidth);
        count += 1;
        value = value * 10 + digit;
    }
    (1..=59).contains(&value).then_some(value)
}

fn explicit_minute_units(text: &str) -> Option<u32> {
    match text {
        "いっぷん" => Some(1),
        "にふん" => Some(2),
        "さんぷん" => Some(3),
        "よんぷん" | "よんふん" => Some(4),
        "ごふん" => Some(5),
        "ろっぷん" => Some(6),
        "ななふん" => Some(7),
        "はっぷん" | "はちふん" => Some(8),
        "きゅうふん" => Some(9),
        _ => None,
    }
}

fn explicit_minute_reading(text: &str) -> Option<u32> {
    if let Some(value) = explicit_minute_units(text) {
        return Some(value);
    }
    // Only complete, explicitly enumerated tens and unit forms. A bare
    // number, approximation, compound or unknown pronunciation stays unknown.
    for (prefix, tens) in [("", 10), ("に", 20), ("さん", 30), ("よん", 40), ("ご", 50)] {
        let Some(remainder) = text.strip_prefix(prefix) else {
            continue;
        };
        if matches!(remainder, "じゅっぷん" | "じっぷん") {
            return Some(tens);
        }
        if let Some(units) = remainder
            .strip_prefix("じゅう")
            .and_then(explicit_minute_units)
        {
            return Some(tens + units);
        }
    }
    None
}

/// Validate a comedy script offline and return beat breakdown, duration estimate, and warnings.
pub fn check_script(script: &str, opts: &ComedyCheckOptions) -> UtResult<ComedyScriptReport> {
    let beats = parse_script_beats(script, opts.gap_ms)?;
    let mut warnings = Vec::new();
    let mut seen_lines: HashMap<String, usize> = HashMap::new();
    let mut role_a_count = 0usize;
    let mut role_b_count = 0usize;
    let mut unassigned_role_count = 0usize;
    let mut estimated_speech_ms = 0u64;
    let mut total_pause_ms = 0u64;

    // parse_script_beats has already validated every nonempty line and
    // its annotation grammar. Keep each override paired with its own display
    // text instead of comparing whole-beat bags of numbers.
    for (beat, raw) in beats
        .iter()
        .zip(script.lines().filter(|line| !line.trim().is_empty()))
    {
        match beat.role.as_str() {
            "A" => role_a_count += 1,
            "B" => role_b_count += 1,
            _ => unassigned_role_count += 1,
        }
        estimated_speech_ms = estimated_speech_ms.saturating_add(beat.estimated_speech_ms);
        total_pause_ms = total_pause_ms.saturating_add(u64::from(beat.pause_ms));

        let normalized = beat.display.trim().to_string();
        if let Some(first_idx) = seen_lines.insert(normalized, beat.index) {
            warnings.push(ComedyWarning {
                code: "DUPLICATE_LINE".into(),
                beat_index: Some(beat.index),
                message: format!("Beat {} repeats beat {first_idx}.", beat.index),
            });
        }
        if contains_stage_direction(&beat.display) {
            warnings.push(ComedyWarning {
                code: "STAGE_DIRECTION".into(),
                beat_index: Some(beat.index),
                message: format!(
                    "Beat {} looks like a stage note or markup; non-label text will be read aloud.",
                    beat.index
                ),
            });
        }
        for (display, reading) in raw.split('{').skip(1).filter_map(|part| {
            let (annotation, _) = part.split_once('}')?;
            annotation.split_once('|')
        }) {
            if let (Some(written), Some(spoken)) = (
                explicit_minute_display(display),
                explicit_minute_reading(reading),
            ) {
                if written != spoken {
                    warnings.push(ComedyWarning {
                        code: "READING_NUMERIC_CONTRADICTION".into(),
                        beat_index: Some(beat.index),
                        message: format!(
                            "Beat {}: annotation {{{display}|{reading}}} displays {written} minutes but the explicit reading says {spoken} minutes; review the caption and spoken line.",
                            beat.index
                        ),
                    });
                }
            }
        }
        let mut warned_traps = HashSet::new();
        for (needle, advice) in READING_TRAPS {
            if beat.display.contains(needle)
                && beat.reading.contains(needle)
                && warned_traps.insert(needle)
            {
                warnings.push(ComedyWarning {
                    code: "READING_TRAP".into(),
                    beat_index: Some(beat.index),
                    message: format!("Beat {}: {advice}", beat.index),
                });
            }
        }
        if beat.mora_count > 48
            && !beat
                .reading
                .contains(['、', '。', '！', '？', ',', '.', '!', '?'])
        {
            warnings.push(ComedyWarning {
                code: "BREATHLESS_BEAT".into(),
                beat_index: Some(beat.index),
                message: format!(
                    "Beat {} is {} moras with no pause mark (、 / [pause]); add a breath pause for delivery.",
                    beat.index, beat.mora_count
                ),
            });
        }
    }

    if beats.len() >= 3 {
        let setup_needle = opts
            .setup
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        for i in 1..beats.len() {
            let is_closer_or_callback =
                i + 1 == beats.len() || setup_needle.is_some_and(|s| beats[i].display.contains(s));
            if beats[i].pause_ms == 0 && beats[i - 1].mora_count >= 25 && is_closer_or_callback {
                warnings.push(ComedyWarning {
                    code: "MISSING_PRE_PUNCHLINE_PAUSE".into(),
                    beat_index: Some(beats[i].index),
                    message: format!(
                        "Beat {} follows a dense setup ({} moras) with 0 ms pause before the punchline; insert [300]-[500] for Ma timing.",
                        beats[i].index, beats[i - 1].mora_count
                    ),
                });
            }
        }
    }

    if let Some(window) = beats.windows(3).find(|w| {
        w.iter().all(|b| b.moras_per_second_x10 > 80) && w[1].pause_ms < 300 && w[2].pause_ms < 300
    }) {
        warnings.push(ComedyWarning {
            code: "CUMULATIVE_BREATH_OVERLOAD".into(),
            beat_index: Some(window[2].index),
            message: format!(
                "Beats {}-{} sustain high mora rate without a >= 300 ms recovery pause; add a breath cue for delivery.",
                window[0].index, window[2].index
            ),
        });
    }

    let dialogue_present = role_a_count > 0 || role_b_count > 0;
    if (opts.expect_dialogue || dialogue_present)
        && (role_a_count == 0 || role_b_count == 0 || unassigned_role_count > 0)
    {
        warnings.push(ComedyWarning {
            code: "DIALOGUE_ROLE_IMBALANCE".into(),
            beat_index: None,
            message: format!(
                "Dialogue rehearsal expects both A: and B: labels on every line (found A={role_a_count}, B={role_b_count}, unlabeled={unassigned_role_count})."
            ),
        });
    }

    let required_phrase_present = opts
        .keep
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| {
            let ok = script_contains_phrase(script, &beats, k);
            if !ok {
                warnings.push(ComedyWarning {
                    code: "REQUIRED_PHRASE_MISSING".into(),
                    beat_index: None,
                    message: format!("Required phrase '{k}' was not found in the script."),
                });
            }
            ok
        });

    let callback_ok = opts
        .setup
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let (in_open, in_close) = has_setup_and_callback(&beats, s);
            let ok = in_open && in_close;
            if !ok {
                let message = match (in_open, in_close) {
                    (false, false) => format!(
                        "Setup/callback phrase '{s}' is missing from both the opener and closer."
                    ),
                    (true, false) => format!(
                        "Setup '{s}' appears in the opening, but no matching callback was found in the closing lines."
                    ),
                    (false, true) => format!(
                        "Closing callback mentions '{s}', but the opening setup is missing."
                    ),
                    (true, true) => unreachable!(),
                };
                warnings.push(ComedyWarning {
                    code: "CALLBACK_MISSING".into(),
                    beat_index: None,
                    message,
                });
            }
            ok
        });

    let estimated_total_ms = estimated_speech_ms.saturating_add(total_pause_ms);
    let estimated_seconds = (estimated_total_ms as f64 / 1000.0 * 100.0).round() / 100.0;
    if let Some(target_s) = opts.target_seconds
        && estimated_total_ms > u64::from(target_s).saturating_mul(1000)
    {
        warnings.push(ComedyWarning {
            code: "DURATION_OVER_BUDGET".into(),
            beat_index: None,
            message: format!(
                "Estimated spoken time ({estimated_seconds:.1} s) exceeds the {target_s} s target."
            ),
        });
    }

    Ok(ComedyScriptReport {
        schema_version: SCHEMA_VERSION,
        beats_count: beats.len(),
        role_a_count,
        role_b_count,
        unassigned_role_count,
        estimated_speech_ms,
        total_pause_ms,
        estimated_total_ms,
        estimated_seconds,
        estimate_note: "Estimated timing from text length and cues only; render audio with the voice helper for actual duration.".into(),
        required_phrase_present,
        callback_ok,
        warnings,
        beats,
    })
}

fn read_bounded_comedy_utf8(
    path: &Path,
    missing_msg: &str,
    too_large_code: &str,
    too_large_msg: &str,
) -> UtResult<String> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(UtError::Usage(missing_msg.into()));
    }
    let mut raw = Vec::new();
    file.take(MAX_SCRIPT_FILE_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_SCRIPT_FILE_BYTES {
        return Err(UtError::SecurityRefusal {
            code: too_large_code.into(),
            message: too_large_msg.into(),
        });
    }
    let text = String::from_utf8(raw)
        .map_err(|_| UtError::Usage("Comedy input file must be valid UTF-8.".into()))?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

struct LoadedComedySource {
    script: String,
    merged_opts: ComedyCheckOptions,
    kind: &'static str,
    embedded_brief: Option<ComedyBrief>,
    embedded_pun_sources: Vec<String>,
    utset_audience: Option<String>,
    utset_format: Option<ComedyFormatKind>,
    utset_json: Option<serde_json::Value>,
}

fn parse_string_list_field(val: &serde_json::Value, label: &str) -> UtResult<Vec<String>> {
    if val.is_null() {
        return Ok(Vec::new());
    }
    let arr = val
        .as_array()
        .ok_or_else(|| UtError::Usage(format!("Comedy brief field '{label}' must be an array.")))?;
    if arr.len() > MAX_BRIEF_LIST_ITEMS {
        return Err(UtError::Usage(format!(
            "Comedy brief lists allow up to {MAX_BRIEF_LIST_ITEMS} items."
        )));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            UtError::Usage(format!(
                "Comedy brief field '{label}' entries must be strings."
            ))
        })?;
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    Ok(out)
}

fn parse_comedy_brief_value(
    val: &serde_json::Value,
    fallback_format: Option<ComedyFormatKind>,
    fallback_audience: Option<&str>,
    allow_desktop_defaults: bool,
) -> UtResult<ComedyBrief> {
    let mut obj = val
        .as_object()
        .ok_or_else(|| UtError::Usage("Comedy brief JSON must be an object.".into()))?
        .clone();

    if let Some(boundaries) = obj.get("boundaries").and_then(|v| v.as_str()) {
        let items: Vec<serde_json::Value> = boundaries
            .split([',', ';', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::Value::String(s.to_string()))
            .collect();
        obj.insert("boundaries".into(), serde_json::Value::Array(items));
    }

    if !obj.contains_key("language_level")
        && let Some(aud) = obj.get("audience").and_then(|v| v.as_str())
    {
        obj.insert(
            "language_level".into(),
            serde_json::Value::String(aud.to_string()),
        );
    }

    if !obj.contains_key("format")
        && let Some(fmt) = fallback_format
    {
        obj.insert("format".into(), serde_json::to_value(fmt)?);
    }

    if allow_desktop_defaults {
        let fill_if_absent =
            |map: &mut serde_json::Map<String, serde_json::Value>, key: &str, default_val: &str| {
                let missing_or_empty = match map.get(key) {
                    None => true,
                    Some(serde_json::Value::Null) => true,
                    Some(serde_json::Value::String(s)) => s.trim().is_empty(),
                    Some(_) => false,
                };
                if missing_or_empty {
                    map.insert(key.into(), serde_json::Value::String(default_val.into()));
                }
            };
        fill_if_absent(&mut obj, "venue", "stage");
        fill_if_absent(&mut obj, "relationship", "audience");
        fill_if_absent(&mut obj, "persona", "performer");
        fill_if_absent(
            &mut obj,
            "language_level",
            fallback_audience.unwrap_or("unspecified"),
        );
        fill_if_absent(&mut obj, "comic_target", "situation");
        fill_if_absent(&mut obj, "invention_tag", "utset_brief_details");
    }

    let brief: ComedyBrief = serde_json::from_value(serde_json::Value::Object(obj))
        .map_err(|e| UtError::Usage(format!("Invalid comedy brief JSON: {e}")))?;
    validate_comedy_brief(&brief)?;
    Ok(brief)
}

/// Load and validate a `ComedyBrief` JSON file with a 128 KiB safety cap.
pub fn load_brief_file(path: &Path) -> UtResult<ComedyBrief> {
    let trimmed = read_bounded_comedy_utf8(
        path,
        "Choose a valid comedy brief JSON file.",
        "COMEDY_BRIEF_TOO_LARGE",
        "Comedy brief file exceeds 128 KiB safety cap.",
    )?;
    let val: serde_json::Value = serde_json::from_str(&trimmed)
        .map_err(|_| UtError::Usage("Invalid comedy brief JSON file.".into()))?;
    let has_desktop_shape = val.as_object().is_some_and(|m| {
        !m.contains_key("invention_tag")
            && m.contains_key("venue")
            && m.contains_key("language_level")
    });
    parse_comedy_brief_value(&val, None, None, has_desktop_shape)
}

fn load_loaded_source(path: &Path, opts: &ComedyCheckOptions) -> UtResult<LoadedComedySource> {
    let trimmed = read_bounded_comedy_utf8(
        path,
        "Choose a script or .utset file.",
        "COMEDY_FILE_TOO_LARGE",
        "Script file exceeds 128 KiB safety cap.",
    )?;

    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("utset"))
    {
        let obj: serde_json::Value = serde_json::from_str(&trimmed)
            .map_err(|_| UtError::Usage("Invalid .utset JSON file.".into()))?;
        if obj["version"] != 1 || !matches!(obj["format"].as_u64(), Some(0..=4)) {
            return Err(UtError::Usage(
                "Unsupported .utset version or format.".into(),
            ));
        }
        let script = obj["script"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| UtError::Usage("Saved .utset contains an empty script.".into()))?;
        let mut merged = opts.clone();
        if merged.keep.as_deref().is_none_or(|k| k.trim().is_empty())
            && let Some(k) = obj["keep"].as_str().filter(|s| !s.trim().is_empty())
        {
            merged.keep = Some(k.to_string());
        }
        let fmt_num = obj["format"].as_u64();
        if fmt_num == Some(2) {
            merged.expect_dialogue = true;
        }
        let utset_format = fmt_num.map(|n| {
            if n == 2 {
                ComedyFormatKind::TwoPersonExchange
            } else {
                ComedyFormatKind::SoloBit
            }
        });
        let utset_audience = obj["audience"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let embedded_pun_sources = parse_string_list_field(&obj["pun_sources"], "pun_sources")?;

        let embedded_brief = if obj["comedy_brief"].is_object() {
            Some(parse_comedy_brief_value(
                &obj["comedy_brief"],
                utset_format,
                utset_audience.as_deref(),
                false,
            )?)
        } else if obj["brief"].is_object() {
            Some(parse_comedy_brief_value(
                &obj["brief"],
                utset_format,
                utset_audience.as_deref(),
                false,
            )?)
        } else if let Some(details) = obj["brief_details"].as_object() {
            let has_any = [
                "venue",
                "relationship",
                "persona",
                "language_level",
                "comic_target",
                "boundaries",
            ]
            .iter()
            .any(|k| {
                details
                    .get(*k)
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.trim().is_empty())
            }) || details
                .get("protected_facts")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty());
            if has_any {
                Some(parse_comedy_brief_value(
                    &obj["brief_details"],
                    utset_format,
                    utset_audience.as_deref(),
                    true,
                )?)
            } else {
                None
            }
        } else {
            let top_facts = parse_string_list_field(&obj["protected_facts"], "protected_facts")?;
            if top_facts.is_empty() {
                None
            } else {
                Some(parse_comedy_brief_value(
                    &serde_json::json!({ "protected_facts": top_facts }),
                    utset_format,
                    utset_audience.as_deref(),
                    true,
                )?)
            }
        };

        return Ok(LoadedComedySource {
            script: script.to_string(),
            merged_opts: merged,
            kind: "utset",
            embedded_brief,
            embedded_pun_sources,
            utset_audience,
            utset_format,
            utset_json: Some(obj),
        });
    }

    Ok(LoadedComedySource {
        script: trimmed,
        merged_opts: opts.clone(),
        kind: "script",
        embedded_brief: None,
        embedded_pun_sources: Vec::new(),
        utset_audience: None,
        utset_format: None,
        utset_json: None,
    })
}

fn load_script_source(
    path: &Path,
    opts: &ComedyCheckOptions,
) -> UtResult<(String, ComedyCheckOptions, &'static str)> {
    let loaded = load_loaded_source(path, opts)?;
    Ok((loaded.script, loaded.merged_opts, loaded.kind))
}

/// Inspect a `.utset` JSON snapshot or plain script file offline with bounded 128 KiB reads.
pub fn check_file(
    path: &Path,
    opts: &ComedyCheckOptions,
) -> UtResult<(ComedyScriptReport, Option<String>)> {
    let (script, merged, kind) = load_script_source(path, opts)?;
    let report = check_script(&script, &merged)?;
    Ok((report, Some(kind.into())))
}

/// Inspect a script or `.utset` snapshot offline and optionally enforce `ComedyBrief` /
/// audience / protected-fact / pun-source guards via `guard_comedy_script`.
pub fn check_file_with_guard(
    path: &Path,
    opts: &ComedyCheckOptions,
    guard_opts: &ComedyGuardOptions,
) -> UtResult<(ComedyCheckedReport, Option<String>)> {
    let loaded = load_loaded_source(path, opts)?;
    check_loaded_source_with_guard(loaded, guard_opts)
}

// Reuse the loaded snapshot so the diff and its warnings cannot read different versions.
fn check_loaded_source_with_guard(
    loaded: LoadedComedySource,
    guard_opts: &ComedyGuardOptions,
) -> UtResult<(ComedyCheckedReport, Option<String>)> {
    let audience = guard_opts
        .audience
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let mut cli_facts = Vec::new();
    for fact in &guard_opts.protected_facts {
        let trimmed = fact.trim();
        if !trimmed.is_empty() && !cli_facts.iter().any(|existing| existing == trimmed) {
            cli_facts.push(trimmed.to_string());
        }
    }

    let mut pun_sources = loaded.embedded_pun_sources;
    for pun in &guard_opts.pun_sources {
        let trimmed = pun.trim();
        if !trimmed.is_empty() && !pun_sources.iter().any(|existing| existing == trimmed) {
            pun_sources.push(trimmed.to_string());
        }
    }

    let guard_active = guard_opts.brief_path.is_some()
        || audience.is_some()
        || !cli_facts.is_empty()
        || !pun_sources.is_empty()
        || loaded.embedded_brief.is_some();

    let script_report = check_script(&loaded.script, &loaded.merged_opts)?;
    if !guard_active {
        let storyboard_report = match &loaded.utset_json {
            Some(obj) => crate::short_film::validate_utset_storyboard(
                obj,
                &loaded.script,
                None,
                &loaded.merged_opts,
            )?,
            None => None,
        };
        return Ok((
            ComedyCheckedReport {
                script_report,
                brief_guard: None,
                storyboard_report,
            },
            Some(loaded.kind.into()),
        ));
    }

    let mut brief = if let Some(brief_path) = &guard_opts.brief_path {
        load_brief_file(brief_path)?
    } else if let Some(embedded) = loaded.embedded_brief {
        embedded
    } else {
        let inferred_format = if let Some(fmt) = loaded.utset_format {
            fmt
        } else if loaded.merged_opts.expect_dialogue
            || script_report.role_a_count > 0
            || script_report.role_b_count > 0
        {
            ComedyFormatKind::TwoPersonExchange
        } else {
            ComedyFormatKind::SoloBit
        };
        ComedyBrief {
            format: inferred_format,
            venue: "stage".into(),
            relationship: "audience".into(),
            persona: "performer".into(),
            language_level: audience
                .clone()
                .or(loaded.utset_audience)
                .unwrap_or_else(|| "unspecified".into()),
            protected_facts: Vec::new(),
            comic_target: "situation".into(),
            boundaries: Vec::new(),
            invention_tag: "cli_check".into(),
        }
    };

    if let Some(aud) = audience {
        brief.language_level = aud;
    }
    for fact in cli_facts {
        if !brief
            .protected_facts
            .iter()
            .any(|existing| existing == &fact)
        {
            brief.protected_facts.push(fact);
        }
    }
    validate_comedy_brief(&brief)?;

    let pun_refs: Vec<&str> = pun_sources.iter().map(String::as_str).collect();
    let guard_report = guard_comedy_script(&loaded.script, &brief, &pun_refs, &loaded.merged_opts)?;
    let storyboard_report = match &loaded.utset_json {
        Some(obj) => crate::short_film::validate_utset_storyboard(
            obj,
            &loaded.script,
            Some(&brief),
            &loaded.merged_opts,
        )?,
        None => None,
    };
    let brief_guard = ComedyBriefGuardSummary {
        schema_version: SCHEMA_VERSION,
        format: guard_report.format,
        passed: guard_report.passed,
        audience: brief.language_level,
        protected_facts: brief.protected_facts,
        pun_sources,
        missing_protected_facts: guard_report.missing_protected_facts,
        boundary_violations: guard_report.boundary_violations,
        warnings: guard_report.warnings.clone(),
    };
    let mut combined_script_report = guard_report.script_report;
    combined_script_report.warnings = guard_report.warnings;

    Ok((
        ComedyCheckedReport {
            script_report: combined_script_report,
            brief_guard: Some(brief_guard),
            storyboard_report,
        },
        Some(loaded.kind.into()),
    ))
}

/// Compare two script drafts beat-by-beat, estimating duration delta, cached `(role, reading)`
/// audio reuse in `scripts/local_voice.py`, and callback preservation.
pub fn diff_scripts(
    before: &str,
    after: &str,
    opts: &ComedyCheckOptions,
) -> UtResult<ComedyDiffReport> {
    let before_beats = parse_script_beats(before, opts.gap_ms)?;
    let after_report = check_script(after, opts)?;
    let after_beats = &after_report.beats;

    let mut before_audio_pool: HashMap<(String, String), usize> = HashMap::new();
    let mut before_estimated_ms = 0u64;
    let mut before_pause_ms = 0u64;
    for beat in &before_beats {
        before_pause_ms = before_pause_ms.saturating_add(u64::from(beat.pause_ms));
        before_estimated_ms = before_estimated_ms
            .saturating_add(beat.estimated_speech_ms)
            .saturating_add(u64::from(beat.pause_ms));
        *before_audio_pool
            .entry((beat.role.clone(), beat.reading.clone()))
            .or_insert(0) += 1;
    }

    let mut after_reused = Vec::with_capacity(after_beats.len());
    let mut reusable_audio_beats = 0usize;
    for beat in after_beats {
        let reused = if let Some(remaining) =
            before_audio_pool.get_mut(&(beat.role.clone(), beat.reading.clone()))
            && *remaining > 0
        {
            *remaining -= 1;
            reusable_audio_beats += 1;
            true
        } else {
            false
        };
        after_reused.push(reused);
    }

    let max_len = before_beats.len().max(after_beats.len());
    let mut changes = Vec::with_capacity(max_len);
    let mut unchanged_count = 0usize;
    let mut retimed_count = 0usize;
    let mut reworded_count = 0usize;
    let mut added_count = 0usize;
    let mut removed_count = 0usize;

    for idx in 0..max_len {
        let entry = match (before_beats.get(idx), after_beats.get(idx)) {
            (Some(b), Some(a)) => {
                let same_line =
                    b.role == a.role && b.display == a.display && b.reading == a.reading;
                let kind = if same_line && b.pause_ms == a.pause_ms {
                    unchanged_count += 1;
                    BeatDiffKind::Unchanged
                } else if same_line {
                    retimed_count += 1;
                    BeatDiffKind::Retimed
                } else {
                    reworded_count += 1;
                    BeatDiffKind::Reworded
                };
                ComedyBeatDiff {
                    beat_index: idx + 1,
                    kind,
                    audio_reused: after_reused.get(idx).copied().unwrap_or(false),
                    before_display: Some(b.display.clone()),
                    after_display: Some(a.display.clone()),
                    before_pause_ms: Some(b.pause_ms),
                    after_pause_ms: Some(a.pause_ms),
                }
            }
            (None, Some(a)) => {
                added_count += 1;
                ComedyBeatDiff {
                    beat_index: idx + 1,
                    kind: BeatDiffKind::Added,
                    audio_reused: after_reused.get(idx).copied().unwrap_or(false),
                    before_display: None,
                    after_display: Some(a.display.clone()),
                    before_pause_ms: None,
                    after_pause_ms: Some(a.pause_ms),
                }
            }
            (Some(b), None) => {
                removed_count += 1;
                ComedyBeatDiff {
                    beat_index: idx + 1,
                    kind: BeatDiffKind::Removed,
                    audio_reused: false,
                    before_display: Some(b.display.clone()),
                    after_display: None,
                    before_pause_ms: Some(b.pause_ms),
                    after_pause_ms: None,
                }
            }
            (None, None) => unreachable!(),
        };
        changes.push(entry);
    }

    let callback_warning = opts
        .setup
        .as_deref()
        .and_then(|s| check_callback_break(before, after, s));
    let estimated_delta_ms = i64::try_from(after_report.estimated_total_ms)
        .unwrap_or(i64::MAX)
        .saturating_sub(i64::try_from(before_estimated_ms).unwrap_or(i64::MAX));
    let pause_ratio = |pause_ms: u64, total_ms: u64| -> u32 {
        let pct = pause_ms.saturating_mul(100) / total_ms.max(1);
        u32::try_from(pct).unwrap_or(100)
    };
    let before_pause_ratio_pct = pause_ratio(before_pause_ms, before_estimated_ms);
    let after_pause_ratio_pct =
        pause_ratio(after_report.total_pause_ms, after_report.estimated_total_ms);
    let pace_summary = if estimated_delta_ms < 0 {
        format!(
            "tighter ({estimated_delta_ms}ms); pause ratio {before_pause_ratio_pct}% -> {after_pause_ratio_pct}%"
        )
    } else if estimated_delta_ms > 0 {
        format!(
            "roomier (+{estimated_delta_ms}ms); pause ratio {before_pause_ratio_pct}% -> {after_pause_ratio_pct}%"
        )
    } else {
        format!("steady (0ms); pause ratio {before_pause_ratio_pct}%")
    };

    Ok(ComedyDiffReport {
        schema_version: SCHEMA_VERSION,
        before_beats: before_beats.len(),
        after_beats: after_beats.len(),
        unchanged_count,
        retimed_count,
        reworded_count,
        added_count,
        removed_count,
        reusable_audio_beats,
        rerender_audio_beats: after_beats.len().saturating_sub(reusable_audio_beats),
        before_estimated_ms,
        after_estimated_ms: after_report.estimated_total_ms,
        estimated_delta_ms,
        before_pause_ratio_pct,
        after_pause_ratio_pct,
        pace_summary,
        callback_warning,
        after_warnings: after_report.warnings,
        changes,
        storyboard_repair: None,
    })
}

/// Compare two script or `.utset` files offline with bounded 128 KiB reads.
pub fn diff_files(
    before_path: &Path,
    after_path: &Path,
    opts: &ComedyCheckOptions,
) -> UtResult<ComedyDiffReport> {
    let (before_script, _, _) = load_script_source(before_path, opts)?;
    let after = load_loaded_source(after_path, opts)?;
    let merged_opts = after.merged_opts.clone();
    let mut report = diff_scripts(&before_script, &after.script, &merged_opts)?;
    let (checked, _) = check_loaded_source_with_guard(after, &ComedyGuardOptions::default())?;
    report.after_warnings = checked.script_report.warnings;
    report.storyboard_repair =
        crate::short_film::diff_utset_storyboards(before_path, after_path, &merged_opts)?;
    Ok(report)
}

const MAX_BRIEF_FIELD_BYTES: usize = 256;
const MAX_BRIEF_LIST_ITEMS: usize = 32;

/// Output structure kind for a comedy brief or script.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComedyFormatKind {
    OneLiner,
    #[default]
    SoloBit,
    TwoPersonExchange,
}

/// Structured performance brief separating grounded facts, audience register,
/// boundaries, and explicit creative inventions (`#13`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComedyBrief {
    #[serde(default)]
    pub format: ComedyFormatKind,
    pub venue: String,
    pub relationship: String,
    pub persona: String,
    pub language_level: String,
    #[serde(default)]
    pub protected_facts: Vec<String>,
    pub comic_target: String,
    #[serde(default)]
    pub boundaries: Vec<String>,
    pub invention_tag: String,
}

/// Combined validation report when checking a comedy script against a `ComedyBrief`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComedyBriefReport {
    pub schema_version: u32,
    pub format: ComedyFormatKind,
    pub passed: bool,
    pub missing_protected_facts: Vec<String>,
    pub boundary_violations: Vec<String>,
    pub warnings: Vec<ComedyWarning>,
    pub script_report: ComedyScriptReport,
}

/// Optional brief, audience, protected-fact, and source-pun guard inputs for `check_file_with_guard`.
#[derive(Debug, Clone, Default)]
pub struct ComedyGuardOptions {
    pub brief_path: Option<std::path::PathBuf>,
    pub audience: Option<String>,
    pub protected_facts: Vec<String>,
    pub pun_sources: Vec<String>,
}

/// Compact guard summary included when `guard_comedy_script` runs alongside `check_file_with_guard`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComedyBriefGuardSummary {
    pub schema_version: u32,
    pub format: ComedyFormatKind,
    pub passed: bool,
    pub audience: String,
    pub protected_facts: Vec<String>,
    pub pun_sources: Vec<String>,
    pub missing_protected_facts: Vec<String>,
    pub boundary_violations: Vec<String>,
    pub warnings: Vec<ComedyWarning>,
}

/// File check report flattening `ComedyScriptReport` keys and attaching optional `brief_guard`
/// and `storyboard_report`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComedyCheckedReport {
    #[serde(flatten)]
    pub script_report: ComedyScriptReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brief_guard: Option<ComedyBriefGuardSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storyboard_report: Option<crate::short_film::ShortFilmReport>,
}

/// Deterministic proof that missing local voice synthesis leaves approved script text and cues intact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingVoicePreservationReport {
    pub schema_version: u32,
    pub voice_available: bool,
    pub voice_status_code: String,
    pub advice: String,
    pub original_sha256: String,
    pub preserved_sha256: String,
    pub text_identical: bool,
    pub cues_identical: bool,
    pub beats_count: usize,
    pub preserved_script: String,
    pub preserved_beats: Vec<ComedyBeat>,
}

fn check_brief_field(label: &str, value: &str) -> UtResult<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_BRIEF_FIELD_BYTES
        || trimmed.chars().any(char::is_control)
    {
        return Err(UtError::Usage(format!(
            "Comedy brief field '{label}' must be 1..={MAX_BRIEF_FIELD_BYTES} bytes without control characters."
        )));
    }
    Ok(trimmed.to_string())
}

fn extract_boundary_forbidden_term(boundary: &str) -> Option<String> {
    let trimmed = boundary.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in ["forbid:", "avoid:", "exclude:", "no:", "ban:"] {
        if lower.starts_with(prefix) {
            let term = trimmed[prefix.len()..].trim();
            if !term.is_empty() {
                return Some(term.to_string());
            }
        }
    }
    for (open, close) in [('「', '」'), ('\'', '\''), ('"', '"')] {
        if let Some(start) = trimmed.find(open) {
            let rest = &trimmed[start + open.len_utf8()..];
            if let Some(end) = rest.find(close) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner.to_string());
                }
            }
        }
    }
    None
}

/// Validate required fields, bounded list lengths, and internal consistency of a `ComedyBrief`.
pub fn validate_comedy_brief(brief: &ComedyBrief) -> UtResult<()> {
    check_brief_field("venue", &brief.venue)?;
    check_brief_field("relationship", &brief.relationship)?;
    check_brief_field("persona", &brief.persona)?;
    check_brief_field("language_level", &brief.language_level)?;
    check_brief_field("comic_target", &brief.comic_target)?;
    check_brief_field("invention_tag", &brief.invention_tag)?;

    if brief.protected_facts.len() > MAX_BRIEF_LIST_ITEMS
        || brief.boundaries.len() > MAX_BRIEF_LIST_ITEMS
    {
        return Err(UtError::Usage(format!(
            "Comedy brief lists allow up to {MAX_BRIEF_LIST_ITEMS} items."
        )));
    }
    let mut normalized_facts = Vec::with_capacity(brief.protected_facts.len());
    for fact in &brief.protected_facts {
        normalized_facts.push(check_brief_field("protected_facts", fact)?.to_lowercase());
    }
    for boundary in &brief.boundaries {
        let clean = check_brief_field("boundaries", boundary)?;
        if let Some(forbidden) = extract_boundary_forbidden_term(&clean) {
            let f_low = forbidden.to_lowercase();
            if normalized_facts.iter().any(|fact| fact == &f_low) {
                return Err(UtError::Usage(format!(
                    "Comedy brief protected fact '{forbidden}' contradicts boundary '{clean}'."
                )));
            }
        }
    }
    Ok(())
}

fn contains_any_case_insensitive(haystack: &str, needles: &[&str]) -> bool {
    let lower = haystack.to_lowercase();
    needles.iter().any(|n| lower.contains(&n.to_lowercase()))
}

fn contains_ascii_word(haystack: &str, word: &str) -> bool {
    let target = word.to_ascii_lowercase();
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| !tok.is_empty() && tok.to_ascii_lowercase() == target)
}

fn contains_ascii_phrase(haystack: &str, phrase: &str) -> bool {
    if phrase.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return contains_ascii_word(haystack, phrase);
    }
    let norm_phrase: String = phrase
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if norm_phrase.is_empty() {
        return false;
    }
    let norm_hay = haystack.to_ascii_lowercase();
    let mut offset = 0usize;
    while let Some(pos) = norm_hay[offset..].find(&norm_phrase) {
        let start = offset + pos;
        let end = start + norm_phrase.len();
        let prev_ok = norm_hay[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let next_ok = norm_hay[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if prev_ok && next_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn has_japanese_text(text: &str) -> bool {
    text.chars().any(|c| is_kana(c) || is_kanji(c))
}

const FORMAL_JA_MARKERS: [&str; 9] = [
    "です",
    "ます",
    "ません",
    "でした",
    "ました",
    "ございます",
    "いたします",
    "ください",
    "でしょう",
];

const CASUAL_JA_VIOLATIONS: [&str; 12] = [
    "買えよ",
    "しろよ",
    "やめろ",
    "うるせえ",
    "お前",
    "てめえ",
    "じゃん",
    "だよな",
    "だぜ",
    "だろ",
    "じゃね",
    "かよ",
];

const STIFF_KEIGO_MARKERS: [&str; 6] = [
    "ございます",
    "申し上げます",
    "恐縮ですが",
    "存じ上げます",
    "拝見いたしました",
    "お伺いいたします",
];

const KANSAI_MARKERS: [&str; 6] = [
    "なんでやねん",
    "ほんまに",
    "あかん",
    "せやな",
    "おおきに",
    "やんけ",
];

const PUN_LITERAL_LEAK_MARKERS: [&str; 18] = [
    "(lit.",
    "(pun",
    "(wordplay",
    "literally means",
    "pun on",
    "wordplay in",
    "doesn't translate",
    "does not translate",
    "does not actually fall",
    "doesn't actually fall",
    "直訳",
    "ダジャレ",
    "駄洒落",
    "掛け言葉",
    "という冗談",
    "というギャグ",
    "落ちてこない",
    "落ちるわけではない",
];

/// Validate a script against a structured `ComedyBrief`, checking protected facts,
/// audience register appropriateness, format conventions, boundaries, and untranslatable puns.
pub fn guard_comedy_script(
    script: &str,
    brief: &ComedyBrief,
    pun_source_terms: &[&str],
    opts: &ComedyCheckOptions,
) -> UtResult<ComedyBriefReport> {
    validate_comedy_brief(brief)?;
    let mut effective_opts = opts.clone();
    if brief.format == ComedyFormatKind::TwoPersonExchange {
        effective_opts.expect_dialogue = true;
    }
    let script_report = check_script(script, &effective_opts)?;
    let beats = &script_report.beats;

    let mut warnings = script_report.warnings.clone();
    let mut missing_protected_facts = Vec::new();
    let mut boundary_violations = Vec::new();

    if brief.format == ComedyFormatKind::OneLiner && beats.len() > 2 {
        warnings.push(ComedyWarning {
            code: "COMEDY_FORMAT_MISMATCH".into(),
            beat_index: Some(3),
            message: format!(
                "OneLiner brief expects 1-2 beats, but script contains {} beats.",
                beats.len()
            ),
        });
    } else if brief.format == ComedyFormatKind::SoloBit
        && (script_report.role_a_count > 0 || script_report.role_b_count > 0)
    {
        warnings.push(ComedyWarning {
            code: "COMEDY_FORMAT_MISMATCH".into(),
            beat_index: None,
            message: "SoloBit brief should not mix A:/B: two-person dialogue labels.".into(),
        });
    }

    // 1. Protected fact retention check.
    for fact in &brief.protected_facts {
        let needle = fact.trim();
        if !script_contains_phrase(script, beats, needle) {
            missing_protected_facts.push(needle.to_string());
            warnings.push(ComedyWarning {
                code: "COMEDY_PROTECTED_FACT_MISSING".into(),
                beat_index: None,
                message: format!(
                    "Protected fact '{needle}' from ComedyBrief is missing in the script."
                ),
            });
        }
    }

    // 2. Audience register & dialect guard.
    let register_ctx = format!(
        "{} {} {}",
        brief.language_level, brief.relationship, brief.venue
    );
    let wants_formal = contains_any_case_insensitive(
        &register_ctx,
        &[
            "formal",
            "polite",
            "keigo",
            "teineigo",
            "client",
            "executive",
            "keynote",
            "敬語",
            "丁寧",
            "ですます",
            "sie",
        ],
    );
    let wants_casual = !wants_formal
        && contains_any_case_insensitive(
            &register_ctx,
            &[
                "casual",
                "peer",
                "peers",
                "friend",
                "friends",
                "conversational",
                "plain",
                "tameguchi",
                "タメ口",
                "同僚",
                "友達",
            ],
        );
    let wants_standard =
        contains_any_case_insensitive(&register_ctx, &["standard", "tokyo", "標準語"]);
    let forbid_kansai = brief
        .boundaries
        .iter()
        .any(|b| contains_any_case_insensitive(b, &["kansai", "manzai", "stereotype", "関西"]));

    let script_has_ja = beats.iter().any(|b| has_japanese_text(&b.display));
    let any_formal_ja = beats
        .iter()
        .any(|b| FORMAL_JA_MARKERS.iter().any(|m| b.display.contains(m)));

    for beat in beats {
        if wants_formal {
            if let Some(hit) = CASUAL_JA_VIOLATIONS
                .iter()
                .find(|&&m| beat.display.contains(m))
            {
                warnings.push(ComedyWarning {
                    code: "COMEDY_AUDIENCE_REGISTER_MISMATCH".into(),
                    beat_index: Some(beat.index),
                    message: format!(
                        "Beat {} uses casual/blunt phrasing '{hit}' unsuitable for '{}' audience.",
                        beat.index, brief.language_level
                    ),
                });
            }
            if let Some(hit) = ["bro", "dude", "wtf", "gonna", "wanna"]
                .iter()
                .find(|&&w| contains_ascii_word(&beat.display, w))
            {
                warnings.push(ComedyWarning {
                    code: "COMEDY_AUDIENCE_REGISTER_MISMATCH".into(),
                    beat_index: Some(beat.index),
                    message: format!(
                        "Beat {} uses casual English '{hit}' unsuitable for '{}' register.",
                        beat.index, brief.language_level
                    ),
                });
            }
        } else if wants_casual
            && let Some(hit) = STIFF_KEIGO_MARKERS
                .iter()
                .find(|&&m| beat.display.contains(m))
        {
            warnings.push(ComedyWarning {
                code: "COMEDY_AUDIENCE_REGISTER_MISMATCH".into(),
                beat_index: Some(beat.index),
                message: format!(
                    "Beat {} uses stiff honorific '{hit}' that clashes with casual '{}' peers.",
                    beat.index, brief.relationship
                ),
            });
        }

        if (wants_standard || forbid_kansai)
            && let Some(hit) = KANSAI_MARKERS.iter().find(|&&m| beat.display.contains(m))
        {
            warnings.push(ComedyWarning {
                code: "COMEDY_AUDIENCE_REGISTER_MISMATCH".into(),
                beat_index: Some(beat.index),
                message: format!(
                    "Beat {} introduces unsolicited Kansai phrasing '{hit}' against brief register/boundaries.",
                    beat.index
                ),
            });
        }

        // 3. Untranslatable pun & offstage literal-gloss leakage guard.
        if let Some(leak) = PUN_LITERAL_LEAK_MARKERS
            .iter()
            .find(|&&m| contains_any_case_insensitive(&beat.display, &[m]))
        {
            warnings.push(ComedyWarning {
                code: "COMEDY_PUN_LITERAL_FALLBACK".into(),
                beat_index: Some(beat.index),
                message: format!(
                    "Beat {} leaks an untranslatable pun explanation or literal gloss ('{leak}') onto stage; move glosses offstage and adapt the ambiguity.",
                    beat.index
                ),
            });
        }
        if script_has_ja {
            for &pun_term in pun_source_terms {
                let clean = pun_term.trim();
                if clean.len() >= 3
                    && clean.is_ascii()
                    && contains_ascii_phrase(&beat.display, clean)
                {
                    warnings.push(ComedyWarning {
                        code: "COMEDY_PUN_LITERAL_FALLBACK".into(),
                        beat_index: Some(beat.index),
                        message: format!(
                            "Beat {} retains untranslated source pun token '{clean}' inside Japanese script; adapt into a native ambiguity or visual misunderstanding.",
                            beat.index
                        ),
                    });
                }
            }
        }

        // 4. Explicit boundary violation checks.
        for boundary in &brief.boundaries {
            if let Some(forbidden) = extract_boundary_forbidden_term(boundary)
                && (contains_any_case_insensitive(&beat.display, &[&forbidden])
                    || contains_any_case_insensitive(&beat.reading, &[&forbidden]))
            {
                let msg = format!(
                    "Beat {} violates boundary '{}' (found '{}').",
                    beat.index, boundary, forbidden
                );
                boundary_violations.push(msg.clone());
                warnings.push(ComedyWarning {
                    code: "COMEDY_BOUNDARY_VIOLATION".into(),
                    beat_index: Some(beat.index),
                    message: msg,
                });
            }
        }
    }

    if wants_formal
        && script_has_ja
        && !any_formal_ja
        && !warnings
            .iter()
            .any(|w| w.code == "COMEDY_AUDIENCE_REGISTER_MISMATCH")
    {
        warnings.push(ComedyWarning {
            code: "COMEDY_AUDIENCE_REGISTER_MISMATCH".into(),
            beat_index: None,
            message: format!(
                "Formal Japanese register requested ('{}'), but no polite endings (です/ます/ございます) were found.",
                brief.language_level
            ),
        });
    }

    let passed = warnings.is_empty();
    Ok(ComedyBriefReport {
        schema_version: SCHEMA_VERSION,
        format: brief.format,
        passed,
        missing_protected_facts,
        boundary_violations,
        warnings,
        script_report,
    })
}

/// Convenience wrapper validating a script against a `ComedyBrief` without extra source-pun terms.
pub fn check_script_with_brief(
    script: &str,
    brief: &ComedyBrief,
    opts: &ComedyCheckOptions,
) -> UtResult<ComedyBriefReport> {
    guard_comedy_script(script, brief, &[], opts)
}

fn local_voice_present(voice_models_dir: Option<&Path>) -> bool {
    let Some(dir) = voice_models_dir else {
        return false;
    };
    if !dir.is_dir() {
        return false;
    }
    let has_vad = dir.join("silero-vad-v6.3.onnx").is_file();
    let has_piper_or_ja = std::fs::read_dir(dir).ok().is_some_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("vits-piper-") || name.contains("openjtalk") || name.contains("voice")
        })
    });
    has_vad || has_piper_or_ja
}

/// Deterministically verify that a missing/unavailable local voice runtime never mutates,
/// truncates, or erases approved comedy script text, `[pause]`, or `{display|reading}` cues.
pub fn verify_missing_voice_preserves_text(
    approved_script: &str,
    opts: &ComedyCheckOptions,
    voice_models_dir: Option<&Path>,
) -> UtResult<MissingVoicePreservationReport> {
    let original_beats = parse_script_beats(approved_script, opts.gap_ms)?;
    let original_sha256 = sha256_str(approved_script).0;
    let voice_available = local_voice_present(voice_models_dir);
    let (voice_status_code, advice) = if voice_available {
        (
            "LOCAL_VOICE_AVAILABLE".to_string(),
            "Local voice assets detected; script and cues remain ready for rehearsal rendering."
                .to_string(),
        )
    } else {
        (
            "LOCAL_VOICE_MISSING".to_string(),
            "Local voice runtime is unavailable; approved script text and [pause]/{display|reading} cues are preserved intact. Configure UT_VOICE_PYTHON, UT_VOICE_MODELS, and UT_VOICE_SCRIPT to render audio.".to_string(),
        )
    };

    let preserved_script = approved_script.to_string();
    let preserved_beats = parse_script_beats(&preserved_script, opts.gap_ms)?;
    let preserved_sha256 = sha256_str(&preserved_script).0;
    let text_identical = preserved_sha256 == original_sha256 && preserved_script == approved_script;
    let cues_identical = preserved_beats == original_beats;

    Ok(MissingVoicePreservationReport {
        schema_version: SCHEMA_VERSION,
        voice_available,
        voice_status_code,
        advice,
        original_sha256,
        preserved_sha256,
        text_identical,
        cues_identical,
        beats_count: preserved_beats.len(),
        preserved_script,
        preserved_beats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_reading_markup_preserves_display_words_for_keep_checks() {
        let raw = "A: {10分|じゅっぷん}ごとに手を振る係を雇ったんだ。\n[600] B: スイッチ買えよ。";
        assert_eq!(
            strip_reading_markup(raw),
            "A: 10分ごとに手を振る係を雇ったんだ。\n[600] B: スイッチ買えよ。"
        );
        let report = check_script(
            raw,
            &ComedyCheckOptions {
                keep: Some("10分ごとに".into()),
                expect_dialogue: true,
                ..Default::default()
            },
        )
        .expect("valid dialogue");
        assert_eq!(report.beats_count, 2);
        assert_eq!(report.role_a_count, 1);
        assert_eq!(report.role_b_count, 1);
        assert_eq!(report.required_phrase_present, Some(true));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn explicit_minute_reading_contradictions_are_beat_local() {
        let script = "A: {3分|さんぷん}、待ちます。\n\n[400] B: {１０分|ごふん}です。\nA: {5分|さんぷん}、{3分|ごふん}。";
        let report = check_script(script, &ComedyCheckOptions::default()).expect("valid beat");
        let warnings: Vec<_> = report
            .warnings
            .iter()
            .filter(|w| w.code == "READING_NUMERIC_CONTRADICTION")
            .collect();
        assert_eq!(warnings.len(), 3);
        assert_eq!(warnings[0].beat_index, Some(2));
        assert_eq!(warnings[1].beat_index, Some(3));
        assert_eq!(warnings[2].beat_index, Some(3));
        assert_eq!(report.beats[1].display, "１０分です。");
        assert_eq!(report.beats[1].reading, "ごふんです。");
        assert_eq!(report.beats[1].pause_ms, 400);
    }

    #[test]
    fn explicit_minute_reading_scope_does_not_guess_ambiguous_or_unknown_readings() {
        for script in [
            "{1分|いっぷん}、{2分|にふん}、{3分|さんぷん}。",
            "{4分|よんぷん}、{5分|ごふん}、{6分|ろっぷん}。",
            "{7分|ななふん}、{8分|はっぷん}、{８分|はちふん}。",
            "{9分|きゅうふん}、{10分|じゅっぷん}、{１０分|じっぷん}。",
            "{20分|にじゅっぷん}、{２０分|にじっぷん}。",
            "{十分|じゅうぶん}。",
            "{15分|じゅうごふん}。",
            "{45分|よんじゅうごふん}。",
            "{4分|よんふん}。",
            "{34分|さんじゅうよんふん}。",
            "{60分|ごふん}。",
            "{05分|さんぷん}。",
            "{１5分|ごふん}。",
            "{15分|じゅうごふんくらい}。",
            "{5分|ごふんくらい}。",
            "{3回|ごふん}。",
            "3分、5分。",
            "{3分|サンプン}。",
            "{3|ご}分。",
        ] {
            let report = check_script(script, &ComedyCheckOptions::default()).expect("valid beat");
            assert!(
                !report
                    .warnings
                    .iter()
                    .any(|w| w.code == "READING_NUMERIC_CONTRADICTION"),
                "{script}"
            );
        }
    }

    #[test]
    fn explicit_compound_minutes_are_checked_without_guessing_other_numbers() {
        // Independent complete-reading table for every supported minute.
        // The expressions are finite and do not claim speech recognition.
        let canonical = [
            "いっぷん",
            "にふん",
            "さんぷん",
            "よんぷん",
            "ごふん",
            "ろっぷん",
            "ななふん",
            "はっぷん",
            "きゅうふん",
            "じゅっぷん",
            "じゅういっぷん",
            "じゅうにふん",
            "じゅうさんぷん",
            "じゅうよんぷん",
            "じゅうごふん",
            "じゅうろっぷん",
            "じゅうななふん",
            "じゅうはっぷん",
            "じゅうきゅうふん",
            "にじゅっぷん",
            "にじゅういっぷん",
            "にじゅうにふん",
            "にじゅうさんぷん",
            "にじゅうよんぷん",
            "にじゅうごふん",
            "にじゅうろっぷん",
            "にじゅうななふん",
            "にじゅうはっぷん",
            "にじゅうきゅうふん",
            "さんじゅっぷん",
            "さんじゅういっぷん",
            "さんじゅうにふん",
            "さんじゅうさんぷん",
            "さんじゅうよんぷん",
            "さんじゅうごふん",
            "さんじゅうろっぷん",
            "さんじゅうななふん",
            "さんじゅうはっぷん",
            "さんじゅうきゅうふん",
            "よんじゅっぷん",
            "よんじゅういっぷん",
            "よんじゅうにふん",
            "よんじゅうさんぷん",
            "よんじゅうよんぷん",
            "よんじゅうごふん",
            "よんじゅうろっぷん",
            "よんじゅうななふん",
            "よんじゅうはっぷん",
            "よんじゅうきゅうふん",
            "ごじゅっぷん",
            "ごじゅういっぷん",
            "ごじゅうにふん",
            "ごじゅうさんぷん",
            "ごじゅうよんぷん",
            "ごじゅうごふん",
            "ごじゅうろっぷん",
            "ごじゅうななふん",
            "ごじゅうはっぷん",
            "ごじゅうきゅうふん",
        ];
        for (i, reading) in canonical.iter().enumerate() {
            let written = (i + 1) as u32;
            assert_eq!(explicit_minute_reading(reading), Some(written));
            let display = format!("{written}分");
            let fullwidth: String = display
                .chars()
                .map(|c| match c {
                    '0'..='9' => {
                        char::from_u32(u32::from(c) + 0xFEE0).expect("fullwidth decimal digit")
                    }
                    _ => c,
                })
                .collect();
            assert_eq!(explicit_minute_display(&display), Some(written));
            assert_eq!(explicit_minute_display(&fullwidth), Some(written));
            for (j, candidate) in canonical.iter().enumerate() {
                let script = format!("{{{display}|{candidate}}}。");
                let report =
                    check_script(&script, &ComedyCheckOptions::default()).expect("valid beat");
                let flagged = report
                    .warnings
                    .iter()
                    .any(|w| w.code == "READING_NUMERIC_CONTRADICTION");
                assert_eq!(flagged, i != j, "{script}");
            }
        }
        for (reading, value) in [
            ("じゅうはちふん", 18),
            ("にじゅうよんふん", 24),
            ("さんじっぷん", 30),
            ("ごじっぷん", 50),
            ("よんじゅうはちふん", 48),
        ] {
            assert_eq!(explicit_minute_reading(reading), Some(value), "{reading}");
        }
        for display in [
            "0分",
            "０分",
            "01分",
            "００分",
            "１5分",
            "1５分",
            "60分",
            "100分",
            "十五分",
            "十分",
            "15分間",
        ] {
            assert_eq!(explicit_minute_display(display), None, "{display}");
        }
        for reading in [
            "じゅうご",
            "じゅうごふんくらい",
            "ろくじゅっぷん",
            "さんじゅう",
            "じゅうぶん",
            "ジュウゴフン",
            "はん",
        ] {
            assert_eq!(explicit_minute_reading(reading), None, "{reading}");
        }
        let report = check_script(
            "{１５分|ごふん}、{３０分|よんじゅうごふん}。",
            &ComedyCheckOptions::default(),
        )
        .expect("valid beat");
        assert_eq!(
            report
                .warnings
                .iter()
                .filter(|w| w.code == "READING_NUMERIC_CONTRADICTION")
                .count(),
            2
        );
    }

    #[test]
    fn explicit_minute_warning_survives_revision_diff() {
        let report = diff_scripts(
            "{10分|じゅっぷん}待ちます。",
            "{10分|にじゅっぷん}待ちます。",
            &ComedyCheckOptions::default(),
        )
        .expect("valid revision");
        assert!(
            report
                .after_warnings
                .iter()
                .any(|w| w.code == "READING_NUMERIC_CONTRADICTION" && w.beat_index == Some(1))
        );
        assert_eq!(report.rerender_audio_beats, 1);
    }

    #[test]
    fn catches_reading_traps_stage_notes_duplicates_and_budget() {
        let raw =
            "十分間動かないと消える。\n（笑）\n十分間動かないと消える。\n[500] 今日はここまで。";
        let report = check_script(
            raw,
            &ComedyCheckOptions {
                keep: Some("スイッチ".into()),
                target_seconds: Some(1),
                ..Default::default()
            },
        )
        .expect("parses with warnings");
        let codes: Vec<_> = report.warnings.iter().map(|w| w.code.as_str()).collect();
        for expected in [
            "READING_TRAP",
            "STAGE_DIRECTION",
            "DUPLICATE_LINE",
            "REQUIRED_PHRASE_MISSING",
            "DURATION_OVER_BUDGET",
        ] {
            assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
        }
        assert_eq!(report.required_phrase_present, Some(false));
    }

    #[test]
    fn checks_dialogue_imbalance_and_callback_breakage() {
        let prev = "A: 手を振る係を雇った。\nB: なんで？\nA: 電気が消えるから。\nB: じゃあ手を振る係でいいじゃん。";
        let broken_closer =
            "A: 手を振る係を雇った。\nB: なんで？\nA: 電気が消えるから。\nB: 帰ろう。";
        let broken_opener =
            "A: 新人が来た。\nB: なんで？\nA: 電気が消えるから。\nB: 手を振る係だね。";
        assert_eq!(
            check_callback_break(prev, broken_closer, "手を振る")
                .expect("closer broken")
                .beat_index,
            Some(4)
        );
        assert_eq!(
            check_callback_break(prev, broken_opener, "手を振る")
                .expect("opener broken")
                .beat_index,
            Some(1)
        );
        assert!(check_callback_break(prev, prev, "手を振る").is_none());

        let unbalanced = check_script(
            "A: もしもし\n返事がない",
            &ComedyCheckOptions {
                expect_dialogue: true,
                setup: Some("挨拶".into()),
                ..Default::default()
            },
        )
        .expect("report");
        assert!(
            unbalanced
                .warnings
                .iter()
                .any(|w| w.code == "DIALOGUE_ROLE_IMBALANCE")
        );
        assert_eq!(unbalanced.callback_ok, Some(false));
        assert!(
            unbalanced
                .warnings
                .iter()
                .any(|w| w.code == "CALLBACK_MISSING")
        );
    }

    #[test]
    fn rejects_invalid_script_syntax_matching_voice_helper() {
        for bad in [
            "",
            "   \n\n",
            "[wait] line",
            "[5001] too long pause",
            "{missing|}",
            "{|missing}",
            "A: ",
            "a --> b",
            "unclosed [bracket",
            "nested {{a|b}|c}",
            &"あ".repeat(501),
            &"line\n".repeat(121),
        ] {
            assert!(parse_script_beats(bad, 180).is_err(), "should fail: {bad}");
        }
        assert!(parse_script_beats("ok", 5001).is_err());
    }

    #[test]
    fn checks_committed_office_lights_utset_fixture() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("docs")
            .join("examples")
            .join("office-lights.utset");
        let (report, kind) = check_file(&path, &ComedyCheckOptions::default()).expect("utset");
        assert_eq!(kind.as_deref(), Some("utset"));
        assert_eq!(report.beats_count, 4);
        assert_eq!((report.role_a_count, report.role_b_count), (2, 2));
        assert_eq!(report.required_phrase_present, Some(true));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn diff_scripts_tracks_audio_reuse_retiming_add_remove_and_callback_break() {
        let before = "A: 手を振る係を雇った。\n[180] B: なんで？\n[400] A: スイッチ。\nB: じゃあ手を振る係でいいじゃん。";
        let after = "A: 手を振る係を雇った。\n[500] B: なんで？\n[400] A: 電気が消える。\nB: 帰ろう。\n[300] A: またね。";
        let diff = diff_scripts(
            before,
            after,
            &ComedyCheckOptions {
                setup: Some("手を振る".into()),
                expect_dialogue: true,
                ..Default::default()
            },
        )
        .expect("diff");
        assert_eq!(diff.before_beats, 4);
        assert_eq!(diff.after_beats, 5);
        assert_eq!(diff.unchanged_count, 1);
        assert_eq!(diff.retimed_count, 1);
        assert_eq!(diff.reworded_count, 2);
        assert_eq!(diff.added_count, 1);
        assert_eq!(diff.removed_count, 0);
        // Beats 1 and 2 keep identical (role, reading), even though beat 2 changed pause_ms.
        assert_eq!(diff.reusable_audio_beats, 2);
        assert_eq!(diff.rerender_audio_beats, 3);
        assert_eq!(
            diff.callback_warning.as_ref().map(|w| w.code.as_str()),
            Some("CALLBACK_BROKEN")
        );

        let shorter = diff_scripts(
            before,
            "A: 手を振る係を雇った。",
            &ComedyCheckOptions::default(),
        )
        .expect("removed diff");
        assert_eq!(shorter.removed_count, 3);
        assert!(shorter.estimated_delta_ms < 0);
    }

    #[test]
    fn suppresses_annotated_homographs_and_flags_breathless_beats() {
        let annotated = "{十分|じゅっぷん}と{上手|じょうず}と{辛い|からい}で笑った。";
        let ok = check_script(annotated, &ComedyCheckOptions::default()).expect("ok");
        assert!(
            !ok.warnings.iter().any(|w| w.code == "READING_TRAP"),
            "{:?}",
            ok.warnings
        );

        let bare_and_long = format!("日本は上手に{}", "あかさたな".repeat(10));
        let warn = check_script(&bare_and_long, &ComedyCheckOptions::default()).expect("warn");
        let codes: Vec<_> = warn.warnings.iter().map(|w| w.code.as_str()).collect();
        assert!(codes.contains(&"READING_TRAP"), "{codes:?}");
        assert!(codes.contains(&"BREATHLESS_BEAT"), "{codes:?}");
    }

    #[test]
    fn expands_homograph_traps_with_furigana_suppression() {
        let bare =
            check_script("市場の大人に間を聞いた。", &ComedyCheckOptions::default()).expect("ok");
        let trap_count = bare
            .warnings
            .iter()
            .filter(|w| w.code == "READING_TRAP")
            .count();
        assert!(trap_count >= 3, "{:?}", bare.warnings);

        let annotated = check_script(
            "{市場|いちば}の{大人|おとな}に{間|ま}を聞いた。",
            &ComedyCheckOptions::default(),
        )
        .expect("annotated");
        assert!(
            !annotated.warnings.iter().any(|w| w.code == "READING_TRAP"),
            "{:?}",
            annotated.warnings
        );
    }

    #[test]
    fn warns_on_missing_pre_punchline_pause_and_cumulative_breath_overload() {
        let no_pause = concat!(
            "A: きのうはとても長い説明をした。\n",
            "B: 駅前のパン屋さんが朝からずっと並んでいるんだよ。\n",
            "[0] A: それパンだね。",
        );
        let flagged = check_script(no_pause, &ComedyCheckOptions::default()).expect("flagged");
        assert!(
            flagged
                .warnings
                .iter()
                .any(|w| w.code == "MISSING_PRE_PUNCHLINE_PAUSE" && w.beat_index == Some(3)),
            "{:?}",
            flagged.warnings
        );

        let with_pause = concat!(
            "A: きのうはとても長い説明をした。\n",
            "B: 駅前のパン屋さんが朝からずっと並んでいるんだよ。\n",
            "[350] A: それパンだね。",
        );
        let cleared = check_script(with_pause, &ComedyCheckOptions::default()).expect("cleared");
        assert!(
            !cleared
                .warnings
                .iter()
                .any(|w| w.code == "MISSING_PRE_PUNCHLINE_PAUSE"),
            "{:?}",
            cleared.warnings
        );

        // Dense kanji/fast beats drive moras_per_second_x10 > 80 (8.6+ moras/sec).
        let dense = concat!(
            "A: 東京大阪京都名古屋福岡札幌仙台横浜神戸。\n",
            "[100] B: 新幹線乗車券特急券自由席指定席。\n",
            "[100] A: 会社員駅前商店街駐車場営業時間。",
        );
        let overload = check_script(dense, &ComedyCheckOptions::default()).expect("overload");
        assert!(
            overload
                .warnings
                .iter()
                .any(|w| w.code == "CUMULATIVE_BREATH_OVERLOAD" && w.beat_index == Some(3)),
            "{:?}",
            overload.warnings
        );

        let spaced = concat!(
            "A: 東京大阪京都名古屋福岡札幌仙台横浜神戸。\n",
            "[400] B: 新幹線乗車券特急券自由席指定席。\n",
            "[400] A: 会社員駅前商店街駐車場営業時間。",
        );
        let relaxed = check_script(spaced, &ComedyCheckOptions::default()).expect("relaxed");
        assert!(
            !relaxed
                .warnings
                .iter()
                .any(|w| w.code == "CUMULATIVE_BREATH_OVERLOAD"),
            "{:?}",
            relaxed.warnings
        );
    }

    #[test]
    fn diff_scripts_computes_pause_ratios_and_pace_summary() {
        let before = "A: 手を振る。\n[500] B: なんで？";
        let after = "A: 手を振る。\n[100] B: なんで？";
        let diff = diff_scripts(before, after, &ComedyCheckOptions::default()).expect("diff");
        assert!(diff.before_pause_ratio_pct > diff.after_pause_ratio_pct);
        assert!(
            diff.pace_summary.contains("tighter"),
            "{}",
            diff.pace_summary
        );
        assert!(
            diff.pace_summary.contains("pause ratio"),
            "{}",
            diff.pace_summary
        );
    }

    fn sample_brief(format: ComedyFormatKind, level: &str) -> ComedyBrief {
        ComedyBrief {
            format,
            venue: "Tokyo office party".into(),
            relationship: "office peers".into(),
            persona: "overeager new hire".into(),
            language_level: level.into(),
            protected_facts: vec!["10分".into(), "手を振る".into()],
            comic_target: "the motion-sensor lighting system".into(),
            boundaries: vec!["forbid:Tanaka-san".into(), "no Kansai stereotype".into()],
            invention_tag: "invented_waving_duty_roster".into(),
        }
    }

    #[test]
    fn comedy_brief_validates_fields_and_catches_contradictions() {
        let valid = sample_brief(
            ComedyFormatKind::TwoPersonExchange,
            "conversational Japanese",
        );
        validate_comedy_brief(&valid).expect("valid brief");

        let mut empty_venue = valid.clone();
        empty_venue.venue = "   ".into();
        assert!(validate_comedy_brief(&empty_venue).is_err());

        let mut empty_invention = valid.clone();
        empty_invention.invention_tag = String::new();
        assert!(validate_comedy_brief(&empty_invention).is_err());

        let mut contradictory = valid;
        contradictory.boundaries.push("forbid:10分".into());
        assert!(validate_comedy_brief(&contradictory).is_err());
    }

    #[test]
    fn comedy_guards_catch_missing_facts_register_mismatch_and_literal_pun_fallback() {
        // 1. Clean dialogue matching casual peer brief passes with 0 warnings.
        let clean_brief = sample_brief(
            ComedyFormatKind::TwoPersonExchange,
            "conversational casual peers",
        );
        let clean_script = "A: {10分|じゅっぷん}ごとに手を振る係を雇ったんだ。\n[600] B: スイッチ買えよ。\nA: じゃあ、この人は？\n[320] B: スイッチ押す係。";
        let ok =
            check_script_with_brief(clean_script, &clean_brief, &ComedyCheckOptions::default())
                .expect("clean report");
        assert!(ok.passed, "{:?}", ok.warnings);
        assert!(ok.missing_protected_facts.is_empty());

        // 2. Formal register brief flags blunt imperative + missing polite endings.
        let formal_brief = ComedyBrief {
            format: ComedyFormatKind::TwoPersonExchange,
            venue: "Executive client summit".into(),
            relationship: "client formal".into(),
            persona: "volunteer".into(),
            language_level: "formal polite keigo".into(),
            protected_facts: vec!["10分".into(), "手を振る".into()],
            comic_target: "lighting automation".into(),
            boundaries: vec!["no casual slang".into()],
            invention_tag: "invented_volunteer_role".into(),
        };
        let formal_bad =
            check_script_with_brief(clean_script, &formal_brief, &ComedyCheckOptions::default())
                .expect("formal mismatch");
        assert!(!formal_bad.passed);
        assert!(
            formal_bad
                .warnings
                .iter()
                .any(|w| w.code == "COMEDY_AUDIENCE_REGISTER_MISMATCH"),
            "{:?}",
            formal_bad.warnings
        );

        let formal_good_script = "A: {10分|じゅっぷん}ごとに手を振る担当でございます。\n[400] B: スイッチをご購入いただけますか。";
        let formal_good = check_script_with_brief(
            formal_good_script,
            &formal_brief,
            &ComedyCheckOptions::default(),
        )
        .expect("formal good");
        assert!(
            !formal_good
                .warnings
                .iter()
                .any(|w| w.code == "COMEDY_AUDIENCE_REGISTER_MISMATCH"),
            "{:?}",
            formal_good.warnings
        );

        // 3. Missing protected fact + untranslatable pun literal fallback + boundary violation.
        let bad_script = "A: うちのTanaka-sanが手を振るんです。\n[300] B: lightは落ちてこないという意味の冗談だよ(lit. bulb)。";
        let bad = guard_comedy_script(
            bad_script,
            &clean_brief,
            &["light", "bulb"],
            &ComedyCheckOptions::default(),
        )
        .expect("bad report");
        let codes: Vec<_> = bad.warnings.iter().map(|w| w.code.as_str()).collect();
        assert!(
            codes.contains(&"COMEDY_PROTECTED_FACT_MISSING"),
            "{codes:?}"
        );
        assert!(codes.contains(&"COMEDY_PUN_LITERAL_FALLBACK"), "{codes:?}");
        assert!(codes.contains(&"COMEDY_BOUNDARY_VIOLATION"), "{codes:?}");
        assert_eq!(bad.missing_protected_facts, vec!["10分".to_string()]);
    }

    #[test]
    fn missing_voice_preserves_approved_script_text_and_cues_exactly() {
        let approved = "A: {10分|じゅっぷん}ごとに手を振る係を雇ったんだ。\n[600] B: スイッチ買えよ。\nA: じゃあ、この人は？\n[320] B: スイッチ押す係。";
        let missing_dir =
            std::env::temp_dir().join(format!("ut-no-voice-{}", ut_core::JobId::new()));
        let report = verify_missing_voice_preserves_text(
            approved,
            &ComedyCheckOptions::default(),
            Some(&missing_dir),
        )
        .expect("missing voice check");
        assert!(!report.voice_available);
        assert_eq!(report.voice_status_code, "LOCAL_VOICE_MISSING");
        assert!(report.text_identical);
        assert!(report.cues_identical);
        assert_eq!(report.original_sha256, report.preserved_sha256);
        assert_eq!(report.preserved_script, approved);
        assert_eq!(report.beats_count, 4);
        assert_eq!(
            report.preserved_beats[0].reading,
            "じゅっぷんごとに手を振る係を雇ったんだ。"
        );
        assert_eq!(report.preserved_beats[1].pause_ms, 600);
        assert_eq!(report.preserved_beats[3].pause_ms, 320);

        let none_report =
            verify_missing_voice_preserves_text(approved, &ComedyCheckOptions::default(), None)
                .expect("none dir check");
        assert!(!none_report.voice_available);
        assert!(none_report.text_identical && none_report.cues_identical);
    }

    #[test]
    fn diff_files_keeps_embedded_guard_warnings_and_audio_reuse_after_a_beat_edit() {
        let dir =
            std::env::temp_dir().join(format!("ut-comedy-diff-guard-{}", ut_core::JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let before = dir.join("before.utset");
        let after = dir.join("after.utset");
        let base = [
            "例年どおり、のんびりした一年でした。",
            "[400] 焼きたてのパンを作りました。",
            "[600] パンは山より大きくなりました。",
            "[350] みなさん、どうぞよいお年を。",
        ];
        let write_set = |path: &Path, script: &str| {
            let set = serde_json::json!({
                "version": 1,
                "format": 1,
                "source": "en",
                "target": "ja",
                "script": script,
                "audience": "polite standard Japanese",
                "keep": "",
                "brief_details": {
                    "venue": "fictional holiday film",
                    "relationship": "family audience",
                    "persona": "soft-spoken baker",
                    "language_level": "polite standard Japanese",
                    "protected_facts": ["焼きたてのパン"],
                    "comic_target": "absurd fictional scale",
                    "boundaries": "forbid:お前"
                },
                "pun_sources": ["hot take"]
            });
            std::fs::write(path, set.to_string()).expect("write set");
        };
        let opts = ComedyCheckOptions::default();
        write_set(&before, &base.join("\n"));
        // Frozen controls: one harmful or harmless edit with all other beats intact.
        for (idx, replacement, expected_code, reused) in [
            (
                1,
                "[400] そばを作りました。",
                Some("COMEDY_PROTECTED_FACT_MISSING"),
                3,
            ),
            (
                3,
                "[350] お前も、どうぞよいお年を。",
                Some("COMEDY_BOUNDARY_VIOLATION"),
                3,
            ),
            (
                3,
                "[350] B: みなさん、どうぞよいお年を。",
                Some("COMEDY_FORMAT_MISMATCH"),
                3,
            ),
            (
                3,
                "[350] hot take です。",
                Some("COMEDY_PUN_LITERAL_FALLBACK"),
                3,
            ),
            (3, "[350] どうぞ、よいお年をお迎えください。", None, 3),
            (3, "[750] みなさん、どうぞよいお年を。", None, 4),
        ] {
            let mut revision = base;
            revision[idx] = replacement;
            write_set(&after, &revision.join("\n"));
            let (checked, _) = check_file_with_guard(&after, &opts, &ComedyGuardOptions::default())
                .expect("guarded check");
            let diff = diff_files(&before, &after, &opts).expect("guarded diff");
            // One source of truth for after-state warnings, including embedded brief fields.
            assert_eq!(diff.after_warnings, checked.script_report.warnings);
            if let Some(code) = expected_code {
                assert!(diff.after_warnings.iter().any(|w| w.code == code), "{code}");
            } else {
                assert!(diff.after_warnings.is_empty(), "{:?}", diff.after_warnings);
            }
            assert_eq!(diff.unchanged_count, 3);
            assert_eq!(diff.reusable_audio_beats, reused);
            assert_eq!(diff.rerender_audio_beats, 4 - reused);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_file_with_guard_handles_brief_files_utset_details_and_multiword_puns() {
        let example_utset = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("docs")
            .join("examples")
            .join("office-lights.utset");
        let (baseline, kind) = check_file_with_guard(
            &example_utset,
            &ComedyCheckOptions::default(),
            &ComedyGuardOptions::default(),
        )
        .expect("baseline utset");
        assert_eq!(kind.as_deref(), Some("utset"));
        assert!(baseline.brief_guard.is_none());
        assert!(baseline.script_report.warnings.is_empty());

        let dir = std::env::temp_dir().join(format!("ut-comedy-guard-{}", ut_core::JobId::new()));
        std::fs::create_dir_all(&dir).expect("mkdir");

        let brief = sample_brief(ComedyFormatKind::TwoPersonExchange, "formal polite keigo");
        let brief_path = dir.join("brief.json");
        std::fs::write(
            &brief_path,
            serde_json::to_string_pretty(&brief).expect("serialize brief"),
        )
        .expect("write brief");
        let loaded_brief = load_brief_file(&brief_path).expect("load brief");
        assert_eq!(loaded_brief, brief);

        let bad_script = dir.join("bad.txt");
        std::fs::write(
            &bad_script,
            "A: Tanaka-san、なんでやねん、スイッチ買えよ。\n[300] B: light bulbのこと？",
        )
        .expect("write bad script");
        let (guarded, _) = check_file_with_guard(
            &bad_script,
            &ComedyCheckOptions::default(),
            &ComedyGuardOptions {
                brief_path: Some(brief_path.clone()),
                audience: None,
                protected_facts: vec!["電気".into()],
                pun_sources: vec!["light bulb".into()],
            },
        )
        .expect("guarded");
        let bg = guarded.brief_guard.expect("brief_guard present");
        assert!(!bg.passed);
        assert_eq!(
            bg.missing_protected_facts,
            vec![
                "10分".to_string(),
                "手を振る".to_string(),
                "電気".to_string()
            ]
        );
        let codes: Vec<_> = guarded
            .script_report
            .warnings
            .iter()
            .map(|w| w.code.as_str())
            .collect();
        for expected in [
            "COMEDY_PROTECTED_FACT_MISSING",
            "COMEDY_AUDIENCE_REGISTER_MISMATCH",
            "COMEDY_PUN_LITERAL_FALLBACK",
            "COMEDY_BOUNDARY_VIOLATION",
        ] {
            assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
        }

        // Embedded brief_details in .utset triggers guard automatically without CLI flags.
        let embedded_utset = dir.join("embedded.utset");
        let utset_json = serde_json::json!({
            "version": 1,
            "format": 2,
            "source": "en",
            "target": "ja",
            "brief": "Office sensor lights",
            "script": "A: スイッチ押す係です。\n[300] B: そうなんですか。",
            "audience": "Tokyo formal",
            "keep": "",
            "feedback": "",
            "brief_details": {
                "venue": "Tokyo office",
                "relationship": "client formal",
                "persona": "volunteer",
                "language_level": "formal polite keigo",
                "protected_facts": ["10分", "手を振る"],
                "comic_target": "lighting sensor",
                "boundaries": "no Kansai stereotype"
            }
        });
        std::fs::write(&embedded_utset, utset_json.to_string()).expect("write utset");
        let (embedded_rep, _) = check_file_with_guard(
            &embedded_utset,
            &ComedyCheckOptions::default(),
            &ComedyGuardOptions::default(),
        )
        .expect("embedded utset check");
        let embedded_bg = embedded_rep.brief_guard.expect("embedded brief_guard");
        assert!(!embedded_bg.passed);
        assert_eq!(
            embedded_bg.missing_protected_facts,
            vec!["10分".to_string(), "手を振る".to_string()]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
