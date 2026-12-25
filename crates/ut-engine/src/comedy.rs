//! Offline validation, timing estimation, reading-trap checks, and callback verification
//! for comedy scripts and `.utset` projects. Mirrors `scripts/local_voice.py::parse_script`.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ut_core::{SCHEMA_VERSION, UtError, UtResult};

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

    for beat in &beats {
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

fn load_script_source(
    path: &Path,
    opts: &ComedyCheckOptions,
) -> UtResult<(String, ComedyCheckOptions, &'static str)> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(UtError::Usage("Choose a script or .utset file.".into()));
    }
    let mut raw = Vec::new();
    file.take(MAX_SCRIPT_FILE_BYTES + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_SCRIPT_FILE_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "COMEDY_FILE_TOO_LARGE".into(),
            message: "Script file exceeds 128 KiB safety cap.".into(),
        });
    }
    let text = String::from_utf8(raw)
        .map_err(|_| UtError::Usage("Script file must be valid UTF-8.".into()))?;
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(&text);

    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("utset"))
    {
        let obj: serde_json::Value = serde_json::from_str(trimmed)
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
        if obj["format"].as_u64() == Some(2) {
            merged.expect_dialogue = true;
        }
        return Ok((script.to_string(), merged, "utset"));
    }

    Ok((trimmed.to_string(), opts.clone(), "script"))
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
    })
}

/// Compare two script or `.utset` files offline with bounded 128 KiB reads.
pub fn diff_files(
    before_path: &Path,
    after_path: &Path,
    opts: &ComedyCheckOptions,
) -> UtResult<ComedyDiffReport> {
    let (before_script, _, _) = load_script_source(before_path, opts)?;
    let (after_script, merged_after, _) = load_script_source(after_path, opts)?;
    diff_scripts(&before_script, &after_script, &merged_after)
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
}
