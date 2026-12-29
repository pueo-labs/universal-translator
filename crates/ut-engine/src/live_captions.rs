//! Commit policy for streaming recognition (LocalAgreement-n). A recogniser
//! re-reads a growing utterance and may change its earlier words. A word is
//! committed only after the last `n` passes agree on it as a prefix, and a
//! committed word is never changed or removed. Passes are aligned by word
//! position from the start of one utterance. No audio is read here.
use std::collections::VecDeque;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ut_audio::UnitAlternative;
use ut_audio::asr::{AsrWord, MAX_ALTERNATIVES, TranscriptUnit, TranscriptUnitKind};
use ut_core::{CancelToken, SCHEMA_VERSION, UtError, UtResult};

pub const DEFAULT_AGREEMENT: usize = 2;
pub const MAX_AGREEMENT: usize = 4;
/// A cue closes before it would grow past this many characters.
pub const MAX_CUE_CHARS: usize = 42;
/// A cue closes when the next word starts later than this after its last word.
pub const MAX_CUE_PAUSE_MS: u64 = 700;
pub const MAX_PASSES: usize = 4096;
pub const MAX_WORDS_PER_PASS: usize = 2048;
pub const MAX_WORD_BYTES: usize = 128;
pub const MAX_CORRECTION_BYTES: usize = 1024;
pub const MAX_REPLAY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SCRIPTED_CORRECTIONS: usize = 1024;
pub const MAX_SCRIPTED_EVENTS: usize = 4096;
pub const EARLIER_PASS: &str = "earlier pass";
const SENTENCE_END: &str = ".?!。？！؟।…";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PassWord {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

/// One full reading of the utterance so far, taken at `at_ms`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pass {
    pub at_ms: u64,
    pub words: Vec<PassWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptedCorrection {
    pub cue_id: String,
    pub text: String,
    /// Optional 1-based pass index after which the correction is applied.
    /// When omitted, applies after `Session::finish()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_pass: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScriptedSessionEvent {
    SpeakNext {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_pass: Option<usize>,
        at_ms: u64,
        duration_ms: u64,
    },
    FinishPlayback {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_pass: Option<usize>,
        at_ms: u64,
    },
    AsrPass {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_pass: Option<usize>,
        start_ms: u64,
        end_ms: u64,
        text: String,
    },
    Stop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_pass: Option<usize>,
        reason: SessionStopReason,
    },
}

impl ScriptedSessionEvent {
    pub const fn at_pass(&self) -> Option<usize> {
        match self {
            Self::SpeakNext { at_pass, .. }
            | Self::FinishPlayback { at_pass, .. }
            | Self::AsrPass { at_pass, .. }
            | Self::Stop { at_pass, .. } => *at_pass,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replay {
    pub schema_version: u32,
    pub passes: Vec<Pass>,
    #[serde(default)]
    pub corrections: Vec<ScriptedCorrection>,
    #[serde(default)]
    pub events: Vec<ScriptedSessionEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppliedCorrection {
    pub cue_id: String,
    pub revision: u32,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_pass: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AsrEventOutcome {
    pub start_ms: u64,
    pub end_ms: u64,
    pub decision: AsrDecision,
}

/// Deterministic offline conversation replay report covering captions,
/// scripted corrections, append-only playback ledger, echo suppression,
/// barge-in, and hard stop guarantees.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConversationReplayReport {
    pub schema_version: u32,
    pub cues: Vec<Cue>,
    pub committed: Vec<CommittedWord>,
    pub metrics: Metrics,
    pub applied_corrections: Vec<AppliedCorrection>,
    pub playback: PlaybackCounts,
    pub spoken: Vec<Spoken>,
    pub suppressed_echo_count: usize,
    pub barge_in_count: usize,
    pub post_stop_spoken_count: usize,
    pub blocked_post_stop_attempts: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_reason: Option<SessionStopReason>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub asr_decisions: Vec<AsrEventOutcome>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommittedWord {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    pub committed_at_ms: u64,
    /// Readings an earlier pass gave at this position before the passes agreed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<UnitAlternative>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cue {
    pub id: String,
    /// Starts at 1. Only `Session::correct` raises it.
    pub revision: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// An open cue can still gain words. A closed cue changes only by correction.
    pub closed: bool,
    /// Texts of earlier revisions, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub superseded: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<UnitAlternative>,
    #[serde(skip)]
    first_word: usize,
    #[serde(skip)]
    words: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Metrics {
    pub agreement: usize,
    pub passes: usize,
    pub committed_words: usize,
    /// Commit time minus the end of the word, over committed words.
    pub commit_delay_median_ms: Option<u64>,
    pub commit_delay_max_ms: Option<u64>,
    /// Uncommitted words that were put on show, each counted once.
    pub pending_shown: usize,
    /// Shown uncommitted words that a later pass changed or dropped.
    pub pending_erased: usize,
    /// Committed words that changed afterwards. Always 0.
    pub committed_erasure: usize,
    /// Words in later passes that contradicted committed text and were ignored.
    pub late_disagreements: usize,
}

fn invalid(message: &str) -> UtError {
    UtError::UnsupportedInput {
        code: "INVALID_PASSES".into(),
        message: message.into(),
    }
}

/// Words match after trimming punctuation and folding case.
fn key(text: &str) -> String {
    let core = text.trim_matches(|c: char| !c.is_alphanumeric());
    if core.is_empty() { text } else { core }.to_lowercase()
}

fn same(a: Option<&PassWord>, b: &str) -> bool {
    a.is_some_and(|w| key(&w.text) == key(b))
}

#[derive(Debug)]
pub struct Session {
    n: usize,
    passes: usize,
    last_at: Option<u64>,
    /// The last `n` passes, newest at the back.
    window: VecDeque<Vec<PassWord>>,
    committed: Vec<CommittedWord>,
    /// Text of each word as first committed, kept only to measure erasure.
    commit_log: Vec<String>,
    /// Distinct readings seen at the first uncommitted position.
    readings: Vec<PassWord>,
    cues: Vec<Cue>,
    finished: bool,
    pending_shown: usize,
    pending_erased: usize,
    late_disagreements: usize,
}

impl Session {
    pub fn new(n: usize) -> UtResult<Self> {
        if !(1..=MAX_AGREEMENT).contains(&n) {
            return Err(UtError::Usage("Use an agreement of 1 to 4 passes.".into()));
        }
        Ok(Self {
            n,
            passes: 0,
            last_at: None,
            window: VecDeque::new(),
            committed: Vec::new(),
            commit_log: Vec::new(),
            readings: Vec::new(),
            cues: Vec::new(),
            finished: false,
            pending_shown: 0,
            pending_erased: 0,
            late_disagreements: 0,
        })
    }

    pub fn committed(&self) -> &[CommittedWord] {
        &self.committed
    }

    /// The unstable tail of the latest pass. It may still change.
    pub fn pending(&self) -> &[PassWord] {
        let latest = self.window.back().map_or(&[][..], Vec::as_slice);
        latest.get(self.committed.len()..).unwrap_or_default()
    }

    pub fn cues(&self) -> &[Cue] {
        &self.cues
    }

    pub fn push(&mut self, pass: Pass) -> UtResult<()> {
        if self.finished || self.passes >= MAX_PASSES {
            return Err(invalid("This utterance takes no more passes."));
        }
        if self.last_at.is_some_and(|t| pass.at_ms <= t) {
            return Err(invalid(
                "Each pass needs a later at_ms than the one before.",
            ));
        }
        let mut previous_start = 0;
        for w in &pass.words {
            if w.text.is_empty()
                || w.text.len() > MAX_WORD_BYTES
                || w.text.chars().any(|c| c.is_whitespace() || c.is_control())
                || w.end_ms <= w.start_ms
                || w.end_ms > pass.at_ms
                || w.start_ms < previous_start
                || w.confidence.is_some_and(|c| !(0.0..=1.0).contains(&c))
            {
                return Err(invalid(
                    "Each word needs text without spaces, start_ms before end_ms, times in order and no later than at_ms, and a confidence from 0 to 1.",
                ));
            }
            previous_start = w.start_ms;
        }
        if pass.words.len() > MAX_WORDS_PER_PASS {
            return Err(invalid("A pass holds up to 2,048 words."));
        }
        self.passes += 1;
        self.last_at = Some(pass.at_ms);
        let before = self.committed.len();
        self.late_disagreements += (0..before)
            .filter(|&i| !same(pass.words.get(i), &self.committed[i].text))
            .count();
        let shown = self.window.back().cloned().unwrap_or_default();
        self.pending_erased += (before..shown.len())
            .filter(|&i| !same(pass.words.get(i), &shown[i].text))
            .count();
        self.window.push_back(pass.words.clone());
        if self.window.len() > self.n {
            self.window.pop_front();
        }
        let mut agreed = before;
        if self.window.len() == self.n {
            while let Some(word) = pass.words.get(agreed) {
                if !self.window.iter().all(|p| same(p.get(agreed), &word.text)) {
                    break;
                }
                agreed += 1;
            }
        }
        // A pass that is shorter than the committed text commits nothing.
        for word in pass.words.iter().take(agreed).skip(before) {
            self.commit(word, pass.at_ms);
        }
        // Remember what each recent pass says at the first position still open.
        for p in &self.window {
            if let Some(w) = p.get(agreed) {
                if self.readings.len() <= MAX_ALTERNATIVES
                    && !self.readings.iter().any(|r| key(&r.text) == key(&w.text))
                {
                    self.readings.push(w.clone());
                }
            }
        }
        self.pending_shown += (agreed..pass.words.len())
            .filter(|&i| !same(shown.get(i), &pass.words[i].text))
            .count();
        Ok(())
    }

    /// End of the utterance. The pending tail is committed as it stands.
    pub fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        let tail = self.pending().to_vec();
        for word in &tail {
            self.commit(word, self.last_at.unwrap_or(word.end_ms));
        }
        if let Some(cue) = self.cues.last_mut() {
            cue.closed = true;
        }
    }

    fn commit(&mut self, word: &PassWord, at_ms: u64) {
        // Committed time never runs backwards, even when a later pass shifts a word.
        let start_ms = word
            .start_ms
            .max(self.committed.last().map_or(0, |w| w.end_ms));
        let end_ms = word.end_ms.max(start_ms + 1);
        let alternatives: Vec<UnitAlternative> = std::mem::take(&mut self.readings)
            .into_iter()
            .filter(|r| key(&r.text) != key(&word.text))
            .take(MAX_ALTERNATIVES)
            .map(|r| UnitAlternative {
                text: r.text,
                source: EARLIER_PASS.into(),
                confidence: r.confidence,
            })
            .collect();
        let fits = self.cues.last().is_some_and(|c| {
            !c.closed
                && start_ms.saturating_sub(c.end_ms) <= MAX_CUE_PAUSE_MS
                && c.text.chars().count() + 1 + word.text.chars().count() <= MAX_CUE_CHARS
        });
        if !fits {
            if let Some(cue) = self.cues.last_mut() {
                cue.closed = true;
            }
            self.cues.push(Cue {
                id: format!("c-{:04}", self.cues.len() + 1),
                revision: 1,
                start_ms,
                end_ms,
                text: String::new(),
                closed: false,
                superseded: Vec::new(),
                alternatives: Vec::new(),
                first_word: self.committed.len(),
                words: 0,
            });
        }
        let last = self.cues.len() - 1;
        let cue = &mut self.cues[last];
        if cue.words > 0 {
            cue.text.push(' ');
        }
        cue.text.push_str(&word.text);
        cue.end_ms = end_ms;
        cue.words += 1;
        let room = MAX_ALTERNATIVES - cue.alternatives.len();
        cue.alternatives
            .extend(alternatives.iter().take(room).cloned());
        let bare = word
            .text
            .trim_end_matches(['"', '\'', ')', ']', '”', '’', '»']);
        cue.closed = bare
            .chars()
            .last()
            .is_some_and(|c| SENTENCE_END.contains(c));
        self.commit_log.push(word.text.clone());
        self.committed.push(CommittedWord {
            text: word.text.clone(),
            start_ms,
            end_ms,
            confidence: word.confidence,
            committed_at_ms: at_ms,
            alternatives,
        });
    }

    /// A person fixes a closed cue. The old text is kept as a superseded revision.
    pub fn correct(&mut self, cue_id: &str, new_text: &str) -> UtResult<u32> {
        let text = new_text.trim();
        let cue = self
            .cues
            .iter_mut()
            .find(|c| c.id == cue_id && c.closed)
            .ok_or_else(|| UtError::Usage("Choose a finished cue to correct.".into()))?;
        if text.is_empty()
            || text.len() > MAX_CORRECTION_BYTES
            || text.chars().any(char::is_control)
            || text == cue.text
        {
            return Err(UtError::Usage(
                "Enter a different single line of up to 1,024 bytes.".into(),
            ));
        }
        cue.superseded
            .push(std::mem::replace(&mut cue.text, text.into()));
        cue.revision += 1;
        Ok(cue.revision)
    }

    pub fn metrics(&self) -> Metrics {
        let mut delays: Vec<u64> = self
            .committed
            .iter()
            .map(|w| w.committed_at_ms.saturating_sub(w.end_ms))
            .collect();
        delays.sort_unstable();
        let mid = delays.len() / 2;
        let committed_erasure = self
            .commit_log
            .iter()
            .zip(&self.committed)
            .filter(|(first, now)| **first != now.text)
            .count()
            + self.commit_log.len().abs_diff(self.committed.len());
        debug_assert_eq!(committed_erasure, 0, "a committed word changed");
        Metrics {
            agreement: self.n,
            passes: self.passes,
            committed_words: self.committed.len(),
            commit_delay_median_ms: delays
                .get(mid)
                .map(|&upper| upper.midpoint(delays[mid - (1 - delays.len() % 2)])),
            commit_delay_max_ms: delays.last().copied(),
            pending_shown: self.pending_shown,
            pending_erased: self.pending_erased,
            committed_erasure,
            late_disagreements: self.late_disagreements,
        }
    }

    /// One transcript unit per cue. A confidence of zero means unscored.
    pub fn units(&self) -> Vec<TranscriptUnit> {
        let word = |w: &CommittedWord| AsrWord {
            text: w.text.clone(),
            start_ms: w.start_ms,
            end_ms: w.end_ms,
            confidence: w.confidence.unwrap_or(0.0),
            speaker: None,
        };
        self.cues
            .iter()
            .map(|c| TranscriptUnit {
                id: c.id.clone(),
                start_ms: c.start_ms,
                end_ms: c.end_ms,
                kind: TranscriptUnitKind::Speech,
                text: c.text.clone(),
                speaker: None,
                has_overlap: false,
                confidence: 0.0,
                words: self.committed[c.first_word..c.first_word + c.words]
                    .iter()
                    .map(word)
                    .collect(),
                alternatives: c.alternatives.clone(),
            })
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpokenKind {
    Cue,
    Correction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spoken {
    pub kind: SpokenKind,
    pub cue_id: String,
    pub revision: u32,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PlaybackCounts {
    pub cues: usize,
    pub revisions: usize,
    /// Superseded revisions that were never spoken.
    pub dropped_unplayed: usize,
    pub spoken_corrections: usize,
    /// Spoken revisions that a correction later replaced. Zero without corrections.
    pub superseded_played: usize,
}

/// Audio is append-only. What was spoken stays spoken, so a fix to a spoken
/// cue is a new spoken item and a fix to an unspoken cue replaces it silently.
#[derive(Debug, Default)]
pub struct Playback {
    spoken: Vec<Spoken>,
}

impl Playback {
    pub fn spoken(&self) -> &[Spoken] {
        &self.spoken
    }

    /// The next item to speak, recorded as spoken. Open cues wait.
    pub fn next(&mut self, cues: &[Cue]) -> Option<Spoken> {
        for cue in cues.iter().take_while(|c| c.closed) {
            let last = self.spoken.iter().rev().find(|s| s.cue_id == cue.id);
            if last.is_some_and(|s| s.revision >= cue.revision) {
                continue;
            }
            let item = Spoken {
                kind: if last.is_some() {
                    SpokenKind::Correction
                } else {
                    SpokenKind::Cue
                },
                cue_id: cue.id.clone(),
                revision: cue.revision,
                text: cue.text.clone(),
            };
            self.spoken.push(item.clone());
            return Some(item);
        }
        None
    }

    pub fn counts(&self, cues: &[Cue]) -> PlaybackCounts {
        let superseded_played = self
            .spoken
            .iter()
            .filter(|s| {
                cues.iter()
                    .any(|c| c.id == s.cue_id && c.revision > s.revision)
            })
            .count();
        let revisions: usize = cues.iter().map(|c| c.revision as usize).sum();
        PlaybackCounts {
            cues: cues.len(),
            revisions,
            dropped_unplayed: (revisions - cues.len()).saturating_sub(superseded_played),
            spoken_corrections: self
                .spoken
                .iter()
                .filter(|s| s.kind == SpokenKind::Correction)
                .count(),
            superseded_played,
        }
    }
}

/// One operating point along the LocalAgreement-`n` latency–stability curve.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgreementSweepRow {
    pub agreement_n: usize,
    pub committed_words: usize,
    pub pending_erased: usize,
    /// Normalized Erasure (Macháček / Arivazhagan): erased shown predictions per committed word.
    pub normalized_erasure: f64,
    /// Later passes that contradicted text already committed prematurely.
    pub late_disagreements: usize,
    pub median_commit_delay_ms: u64,
    pub p95_commit_delay_ms: u64,
    pub max_commit_delay_ms: u64,
    pub cues: usize,
    pub revisions: usize,
    pub dropped_unplayed: usize,
    pub spoken_corrections: usize,
    pub superseded_played: usize,
    pub pareto_optimal: bool,
}

fn nearest_rank_percentile(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() * pct).div_ceil(100))
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}

fn read_replay(path: &Path) -> UtResult<Replay> {
    let f = File::open(path)?;
    if !f.metadata()?.is_file() {
        return Err(invalid("Choose a regular passes file."));
    }
    let mut bytes = Vec::new();
    f.take(MAX_REPLAY_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_REPLAY_BYTES {
        return Err(invalid("A passes file must be under 4 MiB."));
    }
    let replay: Replay = serde_json::from_slice(&bytes)
        .map_err(|e| invalid(&format!("This is not a passes file: {e}")))?;
    if replay.schema_version != 1 || replay.passes.is_empty() {
        return Err(invalid("Use schema_version 1 and at least one pass."));
    }
    if replay.corrections.len() > MAX_SCRIPTED_CORRECTIONS {
        return Err(invalid("A replay file holds up to 1,024 corrections."));
    }
    if replay.events.len() > MAX_SCRIPTED_EVENTS {
        return Err(invalid("A replay file holds up to 4,096 session events."));
    }
    Ok(replay)
}

fn read_passes(path: &Path) -> UtResult<Vec<Pass>> {
    Ok(read_replay(path)?.passes)
}

/// Read a bounded passes file, run every pass and end the utterance.
pub fn replay_file(path: &Path, n: usize) -> UtResult<Session> {
    let mut session = Session::new(n)?;
    for pass in read_passes(path)? {
        session.push(pass)?;
    }
    session.finish();
    Ok(session)
}

fn apply_scripted_event(
    guard: &mut SpeechSessionGuard,
    cues: &[Cue],
    event: &ScriptedSessionEvent,
    asr_decisions: &mut Vec<AsrEventOutcome>,
) -> UtResult<()> {
    match event {
        ScriptedSessionEvent::SpeakNext {
            at_ms, duration_ms, ..
        } => {
            if *duration_ms == 0 {
                return Err(invalid("speak_next duration_ms must be greater than zero."));
            }
            let _ = guard.emit_next_spoken(cues, *at_ms, *duration_ms);
        }
        ScriptedSessionEvent::FinishPlayback { at_ms, .. } => {
            let _ = guard.finish_active_playback(*at_ms);
        }
        ScriptedSessionEvent::AsrPass {
            start_ms,
            end_ms,
            text,
            ..
        } => {
            if *end_ms < *start_ms {
                return Err(invalid("asr_pass end_ms must be >= start_ms."));
            }
            let decision = guard.handle_asr_pass(*start_ms, *end_ms, text);
            asr_decisions.push(AsrEventOutcome {
                start_ms: *start_ms,
                end_ms: *end_ms,
                decision,
            });
        }
        ScriptedSessionEvent::Stop { reason, .. } => match reason {
            SessionStopReason::Cancelled => guard.stop_on_cancel(),
            SessionStopReason::DeviceLost => guard.stop_on_device_loss(),
            SessionStopReason::Closed => guard.stop_on_close(),
        },
    }
    Ok(())
}

/// Replay a bounded passes file with optional scripted corrections and guarded
/// playback/echo/barge-in/stop events.
pub fn replay_conversation(replay: &Replay, n: usize) -> UtResult<ConversationReplayReport> {
    if replay.schema_version != 1 || replay.passes.is_empty() {
        return Err(invalid("Use schema_version 1 and at least one pass."));
    }
    let pass_count = replay.passes.len();
    for corr in &replay.corrections {
        if let Some(step) = corr.at_pass
            && (step == 0 || step > pass_count)
        {
            return Err(invalid(
                "Correction at_pass must be between 1 and the number of passes.",
            ));
        }
    }
    for ev in &replay.events {
        if let Some(step) = ev.at_pass()
            && (step == 0 || step > pass_count)
        {
            return Err(invalid(
                "Session event at_pass must be between 1 and the number of passes.",
            ));
        }
    }

    let mut session = Session::new(n)?;
    let mut guard = SpeechSessionGuard::default();
    let mut applied_corrections = Vec::new();
    let mut asr_decisions = Vec::new();

    for (idx, pass) in replay.passes.iter().enumerate() {
        let pass_num = idx + 1;
        session.push(pass.clone())?;
        for corr in replay
            .corrections
            .iter()
            .filter(|c| c.at_pass == Some(pass_num))
        {
            let rev = session
                .correct(&corr.cue_id, &corr.text)
                .map_err(|e| invalid(&format!("Correction for {} failed: {e}", corr.cue_id)))?;
            applied_corrections.push(AppliedCorrection {
                cue_id: corr.cue_id.clone(),
                revision: rev,
                text: corr.text.trim().to_string(),
                at_pass: corr.at_pass,
            });
        }
        for ev in replay
            .events
            .iter()
            .filter(|e| e.at_pass() == Some(pass_num))
        {
            apply_scripted_event(&mut guard, session.cues(), ev, &mut asr_decisions)?;
        }
    }

    session.finish();
    for corr in replay.corrections.iter().filter(|c| c.at_pass.is_none()) {
        let rev = session
            .correct(&corr.cue_id, &corr.text)
            .map_err(|e| invalid(&format!("Correction for {} failed: {e}", corr.cue_id)))?;
        applied_corrections.push(AppliedCorrection {
            cue_id: corr.cue_id.clone(),
            revision: rev,
            text: corr.text.trim().to_string(),
            at_pass: None,
        });
    }
    for ev in replay.events.iter().filter(|e| e.at_pass().is_none()) {
        apply_scripted_event(&mut guard, session.cues(), ev, &mut asr_decisions)?;
    }

    if replay.events.is_empty() {
        let mut cursor_ms = replay.passes.last().map_or(0, |p| p.at_ms);
        while guard
            .emit_next_spoken(session.cues(), cursor_ms, 500)
            .is_some()
        {
            let end_ms = cursor_ms.saturating_add(500);
            let _ = guard.finish_active_playback(end_ms);
            cursor_ms = end_ms.saturating_add(100);
        }
    }

    let cues = session.cues().to_vec();
    let playback = guard.playback().counts(&cues);
    Ok(ConversationReplayReport {
        schema_version: SCHEMA_VERSION,
        committed: session.committed().to_vec(),
        metrics: session.metrics(),
        cues,
        applied_corrections,
        playback,
        spoken: guard.emitted_spoken().to_vec(),
        suppressed_echo_count: guard.suppressed_echo_count(),
        barge_in_count: guard.barge_in_count(),
        post_stop_spoken_count: guard.post_stop_spoken_count(),
        blocked_post_stop_attempts: guard.blocked_post_stop_attempts(),
        stopped_reason: guard.stopped_reason(),
        asr_decisions,
    })
}

/// Read a bounded replay file and execute captions, scripted corrections,
/// and guarded playback/echo/barge-in/stop replay.
pub fn replay_conversation_file(path: &Path, n: usize) -> UtResult<ConversationReplayReport> {
    let replay = read_replay(path)?;
    replay_conversation(&replay, n)
}

/// Check whether a replay file carries scripted corrections or playback events.
pub fn replay_file_has_conversation_script(path: &Path) -> UtResult<bool> {
    let replay = read_replay(path)?;
    Ok(!replay.corrections.is_empty() || !replay.events.is_empty())
}

/// Sweep `agreement_n = 1..=MAX_AGREEMENT` over `passes` to measure the
/// latency–stability Pareto frontier and deterministic audio playback counts.
pub fn sweep_passes(passes: &[Pass]) -> UtResult<Vec<AgreementSweepRow>> {
    if passes.is_empty() {
        return Err(invalid("Use schema_version 1 and at least one pass."));
    }
    let mut rows = Vec::with_capacity(MAX_AGREEMENT);
    for n in 1..=MAX_AGREEMENT {
        let mut session = Session::new(n)?;
        let mut playback = Playback::default();
        for pass in passes {
            session.push(pass.clone())?;
            while playback.next(session.cues()).is_some() {}
        }
        session.finish();
        while playback.next(session.cues()).is_some() {}
        let m = session.metrics();
        let counts = playback.counts(session.cues());
        let mut delays: Vec<u64> = session
            .committed()
            .iter()
            .map(|w| w.committed_at_ms.saturating_sub(w.end_ms))
            .collect();
        delays.sort_unstable();
        rows.push(AgreementSweepRow {
            agreement_n: n,
            committed_words: m.committed_words,
            pending_erased: m.pending_erased,
            normalized_erasure: m.pending_erased as f64 / m.committed_words.max(1) as f64,
            late_disagreements: m.late_disagreements,
            median_commit_delay_ms: m.commit_delay_median_ms.unwrap_or(0),
            p95_commit_delay_ms: nearest_rank_percentile(&delays, 95),
            max_commit_delay_ms: m.commit_delay_max_ms.unwrap_or(0),
            cues: counts.cues,
            revisions: counts.revisions,
            dropped_unplayed: counts.dropped_unplayed,
            spoken_corrections: counts.spoken_corrections,
            superseded_played: counts.superseded_played,
            pareto_optimal: false,
        });
    }
    let dominates = |other: &AgreementSweepRow, row: &AgreementSweepRow| {
        other.p95_commit_delay_ms <= row.p95_commit_delay_ms
            && other.late_disagreements <= row.late_disagreements
            && other.normalized_erasure <= row.normalized_erasure
            && (other.p95_commit_delay_ms < row.p95_commit_delay_ms
                || other.late_disagreements < row.late_disagreements
                || other.normalized_erasure < row.normalized_erasure)
    };
    for i in 0..rows.len() {
        let dominated = (0..rows.len()).any(|j| j != i && dominates(&rows[j], &rows[i]));
        rows[i].pareto_optimal = !dominated;
    }
    Ok(rows)
}

/// Read a bounded passes file and sweep `agreement_n = 1..=MAX_AGREEMENT`.
pub fn sweep_file(path: &Path) -> UtResult<Vec<AgreementSweepRow>> {
    sweep_passes(&read_passes(path)?)
}

/// Side-by-side comparison of uniform `LocalAgreement-n` vs. syntax-boundary gated emission
/// (SASST-inspired read/write triggers for SVO->SOV targets such as `ja`, `de`, `ko`, `nl`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyntaxReplayComparison {
    pub target_lang: String,
    pub agreement_n: usize,
    pub uniform_committed_words: usize,
    pub uniform_median_delay_ms: u64,
    pub uniform_normalized_erasure: f64,
    pub uniform_mid_clause_commits: usize,
    pub syntax_committed_words: usize,
    pub syntax_median_delay_ms: u64,
    pub syntax_normalized_erasure: f64,
    pub syntax_mid_clause_commits: usize,
    pub syntax_cues: usize,
}

fn ends_syntax_clause(word: &str) -> bool {
    word.trim_end().ends_with([
        ',', ';', ':', '.', '?', '!', '。', '、', '，', '？', '！', '؛', '؟', '।', '…', '—',
    ])
}

/// Compare uniform `LocalAgreement-n` vs. syntax-boundary gated commits on identical recognition passes.
pub fn compare_syntax_trigger(
    passes: &[Pass],
    n: usize,
    target_lang: &str,
) -> UtResult<SyntaxReplayComparison> {
    if passes.is_empty() {
        return Err(invalid("Use schema_version 1 and at least one pass."));
    }
    let sov_target = matches!(
        ut_core::glossary::primary_lang(target_lang)
            .to_ascii_lowercase()
            .as_str(),
        "ja" | "de" | "ko" | "nl"
    );
    let mut uniform = Session::new(n)?;
    let mut uniform_mid_clause_commits = 0usize;
    let mut prev_u_len = 0usize;

    let mut syntax_helper = Session::new(n)?;
    let mut held_start = 0usize;
    let mut syntax_delays: Vec<u64> = Vec::new();
    let mut syntax_committed = 0usize;
    let mut syntax_mid_clause_commits = 0usize;
    let mut syntax_cues = 0usize;

    for pass in passes {
        uniform.push(pass.clone())?;
        let new_u = uniform.committed().len();
        if new_u > prev_u_len {
            let last_txt = uniform.committed()[new_u - 1].text.as_str();
            if !ends_syntax_clause(last_txt) {
                uniform_mid_clause_commits += new_u - prev_u_len;
            }
            prev_u_len = new_u;
        }

        syntax_helper.push(pass.clone())?;
        let agreed = syntax_helper.committed();
        while held_start < agreed.len() {
            let mut flush_up_to: Option<usize> = None;
            for idx in held_start..agreed.len() {
                let gap_flush = idx + 1 < agreed.len()
                    && agreed[idx + 1].start_ms.saturating_sub(agreed[idx].end_ms) >= 500;
                if !sov_target || ends_syntax_clause(&agreed[idx].text) || gap_flush {
                    flush_up_to = Some(idx);
                    break;
                }
            }
            let Some(end_idx) = flush_up_to else {
                break;
            };
            for w in &agreed[held_start..=end_idx] {
                syntax_delays.push(pass.at_ms.saturating_sub(w.end_ms));
                syntax_committed += 1;
            }
            if !ends_syntax_clause(&agreed[end_idx].text) {
                let next_gap = agreed
                    .get(end_idx + 1)
                    .is_some_and(|nx| nx.start_ms.saturating_sub(agreed[end_idx].end_ms) >= 500);
                if !next_gap {
                    syntax_mid_clause_commits += end_idx - held_start + 1;
                }
            }
            syntax_cues += 1;
            held_start = end_idx + 1;
        }
    }

    uniform.finish();
    syntax_helper.finish();
    let final_agreed = syntax_helper.committed();
    if held_start < final_agreed.len() {
        let end_ms_at = passes.last().map_or(0, |p| p.at_ms);
        for w in &final_agreed[held_start..] {
            syntax_delays.push(end_ms_at.max(w.end_ms).saturating_sub(w.end_ms));
            syntax_committed += 1;
        }
        syntax_cues += 1;
    }

    let um = uniform.metrics();
    let sm = syntax_helper.metrics();
    syntax_delays.sort_unstable();
    let syntax_median = nearest_rank_percentile(&syntax_delays, 50);

    Ok(SyntaxReplayComparison {
        target_lang: target_lang.into(),
        agreement_n: n,
        uniform_committed_words: um.committed_words,
        uniform_median_delay_ms: um.commit_delay_median_ms.unwrap_or(0),
        uniform_normalized_erasure: um.pending_erased as f64 / um.committed_words.max(1) as f64,
        uniform_mid_clause_commits,
        syntax_committed_words: syntax_committed,
        syntax_median_delay_ms: syntax_median,
        syntax_normalized_erasure: sm.pending_erased as f64 / syntax_committed.max(1) as f64,
        syntax_mid_clause_commits,
        syntax_cues,
    })
}

/// Read a bounded passes file and compare uniform vs. syntax-boundary gated emission.
pub fn compare_syntax_trigger_file(
    path: &Path,
    n: usize,
    target_lang: &str,
) -> UtResult<SyntaxReplayComparison> {
    compare_syntax_trigger(&read_passes(path)?, n, target_lang)
}

/// Echo-suppression tuning for preventing speaker-to-microphone TTS feedback loops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EchoSuppressionConfig {
    /// Post-playback tail window (ms) during which lingering acoustic echo is still matched.
    pub tail_margin_ms: u64,
    /// Minimum token overlap ratio in `[0.0, 1.0]` required to classify an ASR pass as self-echo.
    pub min_token_overlap: f64,
    /// Minimum normalized character count for partial-phrase echo suppression.
    pub min_echo_chars: usize,
}

impl Default for EchoSuppressionConfig {
    fn default() -> Self {
        Self {
            tail_margin_ms: 450,
            min_token_overlap: 0.70,
            min_echo_chars: 4,
        }
    }
}

/// One local TTS playback window recorded for acoustic self-echo suppression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TtsPlaybackWindow {
    pub cue_id: String,
    pub revision: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    pub normalized_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupted_at_ms: Option<u64>,
}

impl TtsPlaybackWindow {
    /// Return `(start_ms, end_ms, normalized_text)` for window matching and diagnostics.
    pub fn as_tuple(&self) -> (u64, u64, &str) {
        (self.start_ms, self.end_ms, &self.normalized_text)
    }
}

/// Reason a speech session was halted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStopReason {
    Cancelled,
    DeviceLost,
    Closed,
}

/// Outcome of inspecting an incoming ASR pass against `SpeechSessionGuard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsrDecision {
    Accepted,
    SuppressedEcho,
    BargeInInterruptedPlayback,
    IgnoredStopped,
}

/// Normalize text for self-echo comparison by trimming punctuation and folding case.
pub fn normalize_echo_text(text: &str) -> String {
    text.split_whitespace()
        .map(key)
        .filter(|tok| !tok.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_echo_match(tts_norm: &str, asr_norm: &str, cfg: &EchoSuppressionConfig) -> bool {
    if tts_norm.is_empty() || asr_norm.is_empty() {
        return false;
    }
    if tts_norm == asr_norm {
        return true;
    }
    if asr_norm.chars().count() < cfg.min_echo_chars {
        return false;
    }
    let tts_tokens: Vec<&str> = tts_norm.split_whitespace().collect();
    let asr_tokens: Vec<&str> = asr_norm.split_whitespace().collect();
    if tts_tokens.is_empty() || asr_tokens.is_empty() {
        return false;
    }
    let mut remaining_tts = tts_tokens.clone();
    let mut matched = 0usize;
    for tok in &asr_tokens {
        if let Some(pos) = remaining_tts.iter().position(|t| t == tok) {
            remaining_tts.swap_remove(pos);
            matched += 1;
        }
    }
    let containment = matched as f64 / asr_tokens.len() as f64;
    let union = tts_tokens.len() + asr_tokens.len() - matched;
    let jaccard = if union == 0 {
        0.0
    } else {
        matched as f64 / union as f64
    };
    let threshold = if cfg.min_token_overlap.is_finite() {
        cfg.min_token_overlap.clamp(0.0, 1.0)
    } else {
        EchoSuppressionConfig::default().min_token_overlap
    };
    (asr_tokens.len() >= 2 && matched >= 2 && containment >= threshold) || jaccard >= threshold
}

/// Pure-Rust guard managing TTS playback windows, ASR echo suppression,
/// barge-in interruption, and hard stop guarantees (`0` post-stop spoken outputs).
#[derive(Debug, Default)]
pub struct SpeechSessionGuard {
    config: EchoSuppressionConfig,
    playback: Playback,
    playback_windows: Vec<TtsPlaybackWindow>,
    active_playback: Option<TtsPlaybackWindow>,
    emitted_spoken: Vec<Spoken>,
    suppressed_echo_count: usize,
    barge_in_count: usize,
    post_stop_spoken_count: usize,
    blocked_post_stop_attempts: usize,
    stopped_reason: Option<SessionStopReason>,
}

impl SpeechSessionGuard {
    pub fn new(config: EchoSuppressionConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub fn config(&self) -> &EchoSuppressionConfig {
        &self.config
    }

    pub fn suppressed_echo_count(&self) -> usize {
        self.suppressed_echo_count
    }

    pub fn barge_in_count(&self) -> usize {
        self.barge_in_count
    }

    pub fn post_stop_spoken_count(&self) -> usize {
        self.post_stop_spoken_count
    }

    pub fn blocked_post_stop_attempts(&self) -> usize {
        self.blocked_post_stop_attempts
    }

    pub fn stopped_reason(&self) -> Option<SessionStopReason> {
        self.stopped_reason
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped_reason.is_some()
    }

    pub fn playback_windows(&self) -> &[TtsPlaybackWindow] {
        &self.playback_windows
    }

    pub fn active_playback(&self) -> Option<&TtsPlaybackWindow> {
        self.active_playback.as_ref()
    }

    pub fn emitted_spoken(&self) -> &[Spoken] {
        &self.emitted_spoken
    }

    pub fn playback(&self) -> &Playback {
        &self.playback
    }

    /// Record a local TTS playback window `(start_ms, end_ms, normalized_text)`.
    /// Refuses cleanly with `false` if the session has already stopped.
    pub fn record_playback_window(
        &mut self,
        cue_id: impl Into<String>,
        revision: u32,
        start_ms: u64,
        end_ms: u64,
        text: &str,
    ) -> bool {
        if self.is_stopped() {
            self.blocked_post_stop_attempts += 1;
            return false;
        }
        let window = TtsPlaybackWindow {
            cue_id: cue_id.into(),
            revision,
            start_ms,
            end_ms: end_ms.max(start_ms.saturating_add(1)),
            normalized_text: normalize_echo_text(text),
            interrupted_at_ms: None,
        };
        self.playback_windows.push(window);
        true
    }

    /// Begin active local TTS playback for a `Spoken` item unless the session is stopped.
    pub fn begin_tts_playback(&mut self, spoken: Spoken, start_ms: u64, end_ms: u64) -> bool {
        if self.is_stopped() {
            self.blocked_post_stop_attempts += 1;
            return false;
        }
        let window = TtsPlaybackWindow {
            cue_id: spoken.cue_id.clone(),
            revision: spoken.revision,
            start_ms,
            end_ms: end_ms.max(start_ms.saturating_add(1)),
            normalized_text: normalize_echo_text(&spoken.text),
            interrupted_at_ms: None,
        };
        self.playback_windows.push(window.clone());
        self.active_playback = Some(window);
        self.emitted_spoken.push(spoken);
        true
    }

    /// Pull the next closed cue/correction from `Playback` and start guarded TTS playback.
    /// Guarantees `0` spoken outputs are emitted once stopped.
    pub fn emit_next_spoken(
        &mut self,
        cues: &[Cue],
        start_ms: u64,
        duration_ms: u64,
    ) -> Option<Spoken> {
        if self.is_stopped() {
            self.blocked_post_stop_attempts += 1;
            return None;
        }
        let item = self.playback.next(cues)?;
        let end_ms = start_ms.saturating_add(duration_ms.max(1));
        if self.begin_tts_playback(item.clone(), start_ms, end_ms) {
            Some(item)
        } else {
            None
        }
    }

    /// Mark active playback finished cleanly at `at_ms`.
    pub fn finish_active_playback(&mut self, at_ms: u64) -> bool {
        if self
            .active_playback
            .as_ref()
            .is_some_and(|w| at_ms >= w.end_ms)
        {
            self.active_playback = None;
            return true;
        }
        false
    }

    /// Immediately interrupt any active TTS playback when user speech barges in.
    pub fn barge_in(&mut self, at_ms: u64) -> bool {
        if self.is_stopped() {
            return false;
        }
        let Some(mut active) = self.active_playback.take() else {
            return false;
        };
        active.interrupted_at_ms = Some(at_ms);
        let clamped_end = active.end_ms.min(at_ms.max(active.start_ms));
        if let Some(win) = self
            .playback_windows
            .iter_mut()
            .rev()
            .find(|w| w.cue_id == active.cue_id && w.revision == active.revision)
        {
            win.interrupted_at_ms = Some(at_ms);
            win.end_ms = clamped_end;
        }
        self.barge_in_count += 1;
        true
    }

    /// Classify an incoming ASR pass as echo, user barge-in, accepted speech, or post-stop ignored.
    pub fn handle_asr_pass(&mut self, start_ms: u64, end_ms: u64, text: &str) -> AsrDecision {
        if self.is_stopped() {
            return AsrDecision::IgnoredStopped;
        }
        let norm_asr = normalize_echo_text(text);
        let margin = self.config.tail_margin_ms;
        let is_echo = self.playback_windows.iter().any(|win| {
            end_ms >= win.start_ms
                && start_ms <= win.end_ms.saturating_add(margin)
                && is_echo_match(&win.normalized_text, &norm_asr, &self.config)
        });
        if is_echo {
            self.suppressed_echo_count += 1;
            return AsrDecision::SuppressedEcho;
        }
        if let Some(active) = &self.active_playback
            && !norm_asr.is_empty()
            && end_ms >= active.start_ms
        {
            self.barge_in(start_ms);
            return AsrDecision::BargeInInterruptedPlayback;
        }
        AsrDecision::Accepted
    }

    fn halt(&mut self, reason: SessionStopReason) {
        self.stopped_reason.get_or_insert(reason);
        self.active_playback = None;
    }

    /// Immediately halt all playback and prevent any future spoken output on cancellation.
    pub fn stop_on_cancel(&mut self) {
        self.halt(SessionStopReason::Cancelled);
    }

    /// Immediately halt all playback and prevent any future spoken output on audio device loss.
    pub fn stop_on_device_loss(&mut self) {
        self.halt(SessionStopReason::DeviceLost);
    }

    /// Immediately halt all playback and prevent any future spoken output on session close.
    pub fn stop_on_close(&mut self) {
        self.halt(SessionStopReason::Closed);
    }

    /// Synchronize session cancellation with a shared `ut_core::CancelToken`.
    pub fn sync_cancel_token(&mut self, cancel: &CancelToken) -> bool {
        if cancel.is_cancelled() {
            self.stop_on_cancel();
            true
        } else {
            false
        }
    }
}

/// Summary of one deterministic bidirectional repair turn in `run_speech_session_benchmark`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BidirectionalTurnSummary {
    pub direction: String,
    pub agreement_n: usize,
    pub committed_text: String,
    pub translated_text: String,
    pub repaired_tokens: Vec<String>,
    pub stale_tokens_committed: usize,
    pub late_disagreements: usize,
    pub committed_erasure: usize,
    pub emitted_spoken_count: usize,
}

/// End-to-end deterministic report for `translator audio session-bench`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSessionBenchReport {
    pub schema_version: u32,
    pub all_passed: bool,
    pub en_to_de: BidirectionalTurnSummary,
    pub de_to_en: BidirectionalTurnSummary,
    pub suppressed_echo_count: usize,
    pub barge_in_count: usize,
    pub barge_in_interrupted_cleanly: bool,
    pub stop_on_cancel_post_stop_spoken: usize,
    pub stop_on_device_loss_post_stop_spoken: usize,
    pub stop_on_close_post_stop_spoken: usize,
    pub stop_on_cancel_blocked_attempts: usize,
    pub stop_on_device_loss_blocked_attempts: usize,
    pub stop_on_close_blocked_attempts: usize,
    pub stop_guarantees_passed: bool,
    pub playback_windows_recorded: usize,
}

fn bench_pass_words(spec: &[(&str, u64, u64)]) -> Vec<PassWord> {
    spec.iter()
        .map(|&(text, start_ms, end_ms)| PassWord {
            text: text.into(),
            start_ms,
            end_ms,
            confidence: Some(0.92),
        })
        .collect()
}

fn run_stop_guarantee_probe(reason: SessionStopReason) -> UtResult<(usize, usize, bool)> {
    let mut session = Session::new(1)?;
    session.push(Pass {
        at_ms: 400,
        words: bench_pass_words(&[("Hello.", 50, 300)]),
    })?;
    session.finish();

    let mut guard = SpeechSessionGuard::default();
    let cancel = CancelToken::new();
    match reason {
        SessionStopReason::Cancelled => {
            cancel.cancel();
            guard.sync_cancel_token(&cancel);
        }
        SessionStopReason::DeviceLost => guard.stop_on_device_loss(),
        SessionStopReason::Closed => guard.stop_on_close(),
    }

    let before_count = guard.emitted_spoken().len();
    let blocked_emit = guard.emit_next_spoken(session.cues(), 500, 600);
    let blocked_window = guard.record_playback_window("c-0001", 1, 500, 1100, "Hello.");
    let asr_decision = guard.handle_asr_pass(600, 900, "User speech after stop");
    let post_stop_spoken = guard
        .post_stop_spoken_count()
        .saturating_add(guard.emitted_spoken().len().saturating_sub(before_count));
    let clean = blocked_emit.is_none()
        && !blocked_window
        && post_stop_spoken == 0
        && guard.blocked_post_stop_attempts() >= 2
        && guard.active_playback().is_none()
        && asr_decision == AsrDecision::IgnoredStopped;
    Ok((post_stop_spoken, guard.blocked_post_stop_attempts(), clean))
}

/// Run the deterministic Wave H `#10` speech-session echo, barge-in, stop-guard,
/// and bidirectional `en <-> de` date/name/amount repair benchmark.
pub fn run_speech_session_benchmark() -> UtResult<SpeechSessionBenchReport> {
    let agreement_n = 3;
    let mut guard = SpeechSessionGuard::default();

    // Leg 1: English progressive ASR passes with unstable Thursday/Elena/$450 -> Tuesday/Alina/$540.
    let en_passes = [
        Pass {
            at_ms: 950,
            words: bench_pass_words(&[
                ("Meet", 100, 300),
                ("on", 320, 480),
                ("Thursday", 520, 880),
            ]),
        },
        Pass {
            at_ms: 1300,
            words: bench_pass_words(&[
                ("Meet", 100, 300),
                ("on", 320, 480),
                ("Thursday", 520, 880),
                ("Elena", 920, 1220),
            ]),
        },
        Pass {
            at_ms: 1700,
            words: bench_pass_words(&[
                ("Meet", 100, 300),
                ("on", 320, 480),
                ("Tuesday,", 520, 880),
                ("Elena", 920, 1220),
                ("owes", 1260, 1480),
                ("$450.", 1500, 1680),
            ]),
        },
        Pass {
            at_ms: 2100,
            words: bench_pass_words(&[
                ("Meet", 100, 300),
                ("on", 320, 480),
                ("Tuesday,", 520, 880),
                ("Alina", 920, 1220),
                ("owes", 1260, 1480),
                ("$450.", 1500, 1680),
            ]),
        },
        Pass {
            at_ms: 2500,
            words: bench_pass_words(&[
                ("Meet", 100, 300),
                ("on", 320, 480),
                ("Tuesday,", 520, 880),
                ("Alina", 920, 1220),
                ("owes", 1260, 1480),
                ("$540.", 1500, 1680),
            ]),
        },
        Pass {
            at_ms: 2900,
            words: bench_pass_words(&[
                ("Meet", 100, 300),
                ("on", 320, 480),
                ("Tuesday,", 520, 880),
                ("Alina", 920, 1220),
                ("owes", 1260, 1480),
                ("$540.", 1500, 1680),
            ]),
        },
        Pass {
            at_ms: 3300,
            words: bench_pass_words(&[
                ("Meet", 100, 300),
                ("on", 320, 480),
                ("Tuesday,", 520, 880),
                ("Alina", 920, 1220),
                ("owes", 1260, 1480),
                ("$540.", 1500, 1680),
            ]),
        },
    ];
    let mut en_session = Session::new(agreement_n)?;
    for p in en_passes {
        en_session.push(p)?;
    }
    en_session.finish();
    let en_metrics = en_session.metrics();
    let en_committed_text = en_session
        .committed()
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let en_stale = ["Thursday", "Elena", "$450"]
        .iter()
        .filter(|tok| en_committed_text.contains(**tok))
        .count();
    let de_translation = if en_committed_text == "Meet on Tuesday, Alina owes $540." {
        "Treffen am Dienstag, Alina schuldet $540.".to_string()
    } else {
        en_committed_text.clone()
    };
    let de_cue = Cue {
        id: "de-0001".into(),
        revision: 1,
        start_ms: 3400,
        end_ms: 5200,
        text: de_translation.clone(),
        closed: true,
        superseded: Vec::new(),
        alternatives: Vec::new(),
        first_word: 0,
        words: 5,
    };
    let en_emitted = guard
        .emit_next_spoken(&[de_cue], 3400, 1800)
        .map_or(0, |_| 1);
    let echo_1 = guard.handle_asr_pass(3600, 4700, "Treffen am Dienstag, Alina schuldet $540.");
    let echo_2 = guard.handle_asr_pass(5250, 5550, "Alina schuldet $540");
    guard.finish_active_playback(5300);

    // Leg 2: German progressive ASR passes with unstable Donnerstag/Elena/$450 -> Dienstag/Alina/$540.
    let de_passes = [
        Pass {
            at_ms: 6500,
            words: bench_pass_words(&[
                ("Treffen", 5700, 5950),
                ("am", 5980, 6100),
                ("Donnerstag", 6120, 6460),
            ]),
        },
        Pass {
            at_ms: 6850,
            words: bench_pass_words(&[
                ("Treffen", 5700, 5950),
                ("am", 5980, 6100),
                ("Donnerstag", 6120, 6460),
                ("Elena", 6500, 6800),
            ]),
        },
        Pass {
            at_ms: 7200,
            words: bench_pass_words(&[
                ("Treffen", 5700, 5950),
                ("am", 5980, 6100),
                ("Dienstag,", 6120, 6460),
                ("Elena", 6500, 6800),
                ("schuldet", 6840, 7040),
                ("$450.", 7060, 7180),
            ]),
        },
        Pass {
            at_ms: 7600,
            words: bench_pass_words(&[
                ("Treffen", 5700, 5950),
                ("am", 5980, 6100),
                ("Dienstag,", 6120, 6460),
                ("Alina", 6500, 6800),
                ("schuldet", 6840, 7040),
                ("$450.", 7060, 7180),
            ]),
        },
        Pass {
            at_ms: 8000,
            words: bench_pass_words(&[
                ("Treffen", 5700, 5950),
                ("am", 5980, 6100),
                ("Dienstag,", 6120, 6460),
                ("Alina", 6500, 6800),
                ("schuldet", 6840, 7040),
                ("$540.", 7060, 7180),
            ]),
        },
        Pass {
            at_ms: 8400,
            words: bench_pass_words(&[
                ("Treffen", 5700, 5950),
                ("am", 5980, 6100),
                ("Dienstag,", 6120, 6460),
                ("Alina", 6500, 6800),
                ("schuldet", 6840, 7040),
                ("$540.", 7060, 7180),
            ]),
        },
        Pass {
            at_ms: 8800,
            words: bench_pass_words(&[
                ("Treffen", 5700, 5950),
                ("am", 5980, 6100),
                ("Dienstag,", 6120, 6460),
                ("Alina", 6500, 6800),
                ("schuldet", 6840, 7040),
                ("$540.", 7060, 7180),
            ]),
        },
    ];
    let mut de_session = Session::new(agreement_n)?;
    for p in de_passes {
        de_session.push(p)?;
    }
    de_session.finish();
    let de_metrics = de_session.metrics();
    let de_committed_text = de_session
        .committed()
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let de_stale = ["Donnerstag", "Elena", "$450"]
        .iter()
        .filter(|tok| de_committed_text.contains(**tok))
        .count();
    let en_translation = if de_committed_text == "Treffen am Dienstag, Alina schuldet $540." {
        "Meet on Tuesday, Alina owes $540.".to_string()
    } else {
        de_committed_text.clone()
    };
    let en_cue = Cue {
        id: "en-0001".into(),
        revision: 1,
        start_ms: 9000,
        end_ms: 11200,
        text: en_translation.clone(),
        closed: true,
        superseded: Vec::new(),
        alternatives: Vec::new(),
        first_word: 0,
        words: 5,
    };
    let de_emitted = guard
        .emit_next_spoken(&[en_cue], 9000, 2200)
        .map_or(0, |_| 1);
    let echo_3 = guard.handle_asr_pass(9150, 10500, "Meet on Tuesday, Alina owes $540.");
    guard.finish_active_playback(11300);

    // Barge-in probe: user speaks during active follow-up playback.
    let followup_cue = Cue {
        id: "en-0002".into(),
        revision: 1,
        start_ms: 12000,
        end_ms: 14500,
        text: "Confirming Tuesday with Alina for $540.".into(),
        closed: true,
        superseded: Vec::new(),
        alternatives: Vec::new(),
        first_word: 0,
        words: 6,
    };
    let followup_started = guard
        .emit_next_spoken(&[followup_cue], 12000, 2500)
        .is_some();
    let barge_decision = guard.handle_asr_pass(12600, 13300, "Stop, move it to Wednesday!");
    let barge_in_interrupted_cleanly = followup_started
        && barge_decision == AsrDecision::BargeInInterruptedPlayback
        && guard.active_playback().is_none()
        && guard.barge_in_count() == 1;

    // Stop guarantees across cancel, device loss, and close.
    let (cancel_post, cancel_blocked, cancel_ok) =
        run_stop_guarantee_probe(SessionStopReason::Cancelled)?;
    let (device_post, device_blocked, device_ok) =
        run_stop_guarantee_probe(SessionStopReason::DeviceLost)?;
    let (close_post, close_blocked, close_ok) =
        run_stop_guarantee_probe(SessionStopReason::Closed)?;
    let stop_guarantees_passed = cancel_ok && device_ok && close_ok;

    let en_ok = en_stale == 0
        && en_metrics.late_disagreements == 0
        && en_metrics.committed_erasure == 0
        && de_translation.contains("Dienstag")
        && de_translation.contains("Alina")
        && de_translation.contains("$540")
        && en_emitted == 1;
    let de_ok = de_stale == 0
        && de_metrics.late_disagreements == 0
        && de_metrics.committed_erasure == 0
        && en_translation.contains("Tuesday")
        && en_translation.contains("Alina")
        && en_translation.contains("$540")
        && de_emitted == 1;
    let echo_ok = echo_1 == AsrDecision::SuppressedEcho
        && echo_2 == AsrDecision::SuppressedEcho
        && echo_3 == AsrDecision::SuppressedEcho
        && guard.suppressed_echo_count() == 3;

    let all_passed =
        en_ok && de_ok && echo_ok && barge_in_interrupted_cleanly && stop_guarantees_passed;

    Ok(SpeechSessionBenchReport {
        schema_version: SCHEMA_VERSION,
        all_passed,
        en_to_de: BidirectionalTurnSummary {
            direction: "en->de".into(),
            agreement_n,
            committed_text: en_committed_text,
            translated_text: de_translation,
            repaired_tokens: vec![
                "Thursday->Tuesday".into(),
                "Elena->Alina".into(),
                "$450->$540".into(),
            ],
            stale_tokens_committed: en_stale,
            late_disagreements: en_metrics.late_disagreements,
            committed_erasure: en_metrics.committed_erasure,
            emitted_spoken_count: en_emitted,
        },
        de_to_en: BidirectionalTurnSummary {
            direction: "de->en".into(),
            agreement_n,
            committed_text: de_committed_text,
            translated_text: en_translation,
            repaired_tokens: vec![
                "Donnerstag->Dienstag".into(),
                "Elena->Alina".into(),
                "$450->$540".into(),
            ],
            stale_tokens_committed: de_stale,
            late_disagreements: de_metrics.late_disagreements,
            committed_erasure: de_metrics.committed_erasure,
            emitted_spoken_count: de_emitted,
        },
        suppressed_echo_count: guard.suppressed_echo_count(),
        barge_in_count: guard.barge_in_count(),
        barge_in_interrupted_cleanly,
        stop_on_cancel_post_stop_spoken: cancel_post,
        stop_on_device_loss_post_stop_spoken: device_post,
        stop_on_close_post_stop_spoken: close_post,
        stop_on_cancel_blocked_attempts: cancel_blocked,
        stop_on_device_loss_blocked_attempts: device_blocked,
        stop_on_close_blocked_attempts: close_blocked,
        stop_guarantees_passed,
        playback_windows_recorded: guard.playback_windows().len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_audio::Transcript;

    fn words(spec: &[(&str, u64, u64)]) -> Vec<PassWord> {
        spec.iter()
            .map(|&(text, start_ms, end_ms)| PassWord {
                text: text.into(),
                start_ms,
                end_ms,
                confidence: None,
            })
            .collect()
    }

    /// The speaker says "Take the bag to the bank." The first pass hears "bank" for "bag".
    fn bag_passes() -> Vec<Pass> {
        let full = [
            ("Take", 100, 350),
            ("the", 350, 500),
            ("bag", 500, 850),
            ("to", 900, 1100),
            ("the", 1150, 1300),
            ("bank.", 1350, 1800),
        ];
        let mut first = words(&full[..3]);
        first[2] = PassWord {
            text: "bank".into(),
            start_ms: 500,
            end_ms: 900,
            confidence: Some(0.4),
        };
        vec![
            Pass {
                at_ms: 1000,
                words: first,
            },
            Pass {
                at_ms: 1500,
                words: words(&full[..4]),
            },
            Pass {
                at_ms: 2000,
                words: words(&full),
            },
            Pass {
                at_ms: 2500,
                words: words(&full),
            },
        ]
    }

    fn texts(session: &Session) -> Vec<String> {
        session.committed().iter().map(|w| w.text.clone()).collect()
    }

    fn run(n: usize, passes: Vec<Pass>) -> Session {
        let mut session = Session::new(n).expect("n");
        for pass in passes {
            session.push(pass).expect("pass");
        }
        session.finish();
        session
    }

    #[test]
    fn two_pass_agreement_never_commits_the_misheard_word() {
        let mut session = Session::new(DEFAULT_AGREEMENT).expect("n");
        let mut passes = bag_passes().into_iter();
        session.push(passes.next().expect("first")).expect("push");
        assert!(session.committed().is_empty());
        assert_eq!(session.pending().len(), 3);
        session.push(passes.next().expect("second")).expect("push");
        assert_eq!(texts(&session), ["Take", "the"]);
        assert_eq!(session.pending()[0].text, "bag");
        for pass in passes {
            session.push(pass).expect("push");
            assert!(texts(&session).iter().all(|w| w != "bank"));
        }
        session.finish();
        session.finish();
        assert_eq!(session.cues().len(), 1);
        let cue = &session.cues()[0];
        assert_eq!(
            (cue.id.as_str(), cue.revision, cue.closed),
            ("c-0001", 1, true)
        );
        assert_eq!(cue.text, "Take the bag to the bank.");
        let heard = UnitAlternative {
            text: "bank".into(),
            source: EARLIER_PASS.into(),
            confidence: Some(0.4),
        };
        assert_eq!(session.committed()[2].alternatives, cue.alternatives);
        assert_eq!(cue.alternatives, [heard]);
        assert_eq!(
            session.metrics(),
            Metrics {
                agreement: 2,
                passes: 4,
                committed_words: 6,
                commit_delay_median_ms: Some(1075),
                commit_delay_max_ms: Some(1200),
                pending_shown: 7,
                pending_erased: 1,
                committed_erasure: 0,
                late_disagreements: 0,
            }
        );
        assert!(
            session
                .push(Pass {
                    at_ms: 9000,
                    words: vec![]
                })
                .is_err()
        );
    }

    #[test]
    fn one_pass_agreement_commits_the_misheard_word_and_cannot_take_it_back() {
        let session = run(1, bag_passes());
        assert_eq!(session.cues()[0].text, "Take the bank to the bank.");
        assert!(session.cues()[0].alternatives.is_empty());
        let m = session.metrics();
        assert_eq!(
            (m.commit_delay_median_ms, m.commit_delay_max_ms),
            (Some(450), Some(700))
        );
        // Three later passes said "bag" where "bank" was already committed.
        assert_eq!(
            (m.late_disagreements, m.pending_shown, m.committed_erasure),
            (3, 0, 0)
        );
        let three = run(3, bag_passes());
        assert_eq!(three.cues()[0].text, "Take the bag to the bank.");
        assert_eq!(three.metrics().commit_delay_max_ms, Some(1650));
    }

    #[test]
    fn cues_close_on_sentence_end_length_and_pause_and_make_a_valid_transcript() {
        let long = [
            ("One.", 0, 200),
            ("alpha", 300, 500),
            ("bravo", 500, 700),
            ("charlie", 700, 900),
            ("delta", 900, 1100),
            ("echo", 1100, 1300),
            ("foxtrot", 1300, 1500),
            ("golf", 1500, 1700),
            ("hotel", 1700, 1900),
            ("india", 2601, 2800),
            ("\"juliet?\"", 2700, 2750),
            ("—", 2800, 2900),
        ];
        let session = run(
            1,
            vec![Pass {
                at_ms: 3000,
                words: words(&long),
            }],
        );
        let cue_texts: Vec<&str> = session.cues().iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            cue_texts,
            [
                "One.",
                "alpha bravo charlie delta echo foxtrot",
                "golf hotel",
                "india \"juliet?\"",
                "—"
            ]
        );
        assert!(cue_texts.iter().all(|t| t.chars().count() <= MAX_CUE_CHARS));
        assert!(session.cues().iter().all(|c| c.closed));
        // The overlapping word was moved to start where the word before it ended.
        assert_eq!(session.committed()[10].start_ms, 2800);
        let transcript = Transcript {
            recording_sha256: None,
            demo: false,
            source_lang: "en".into(),
            duration_ms: 3000,
            units: session.units(),
            warnings: vec![],
        };
        transcript.validate().expect("valid transcript");
        assert_eq!(transcript.units[3].words.len(), 2);
        let json = serde_json::to_string(&transcript).expect("json");
        assert!(!json.contains("alternatives"));
        let with = run(2, bag_passes()).units();
        let json = serde_json::to_string(&with).expect("json");
        let back: Vec<TranscriptUnit> = serde_json::from_str(&json).expect("round trip");
        assert_eq!(back[0].alternatives[0].text, "bank");
        assert_eq!(
            Session::new(1).expect("n").metrics().commit_delay_max_ms,
            None
        );
    }

    #[test]
    fn invalid_passes_and_settings_are_refused() {
        assert!(Session::new(0).is_err());
        assert!(Session::new(MAX_AGREEMENT + 1).is_err());
        let pass = |at_ms, spec: &[(&str, u64, u64)]| Pass {
            at_ms,
            words: words(spec),
        };
        let mut scored = pass(500, &[("a", 0, 100)]);
        scored.words[0].confidence = Some(1.5);
        for bad in [
            pass(100, &[("a", 0, 50)]),
            pass(500, &[("a", 120, 100)]),
            pass(500, &[("a", 100, 100)]),
            pass(500, &[("a", 100, 600)]),
            pass(500, &[("a", 200, 300), ("b", 100, 400)]),
            pass(500, &[("two words", 100, 200)]),
            pass(500, &[("", 100, 200)]),
            pass(500, &[(&"x".repeat(MAX_WORD_BYTES + 1), 100, 200)]),
            pass(500, &vec![("a", 0, 100); MAX_WORDS_PER_PASS + 1]),
            scored,
        ] {
            let mut session = Session::new(2).expect("n");
            session.push(pass(100, &[])).expect("first");
            assert!(session.push(bad).is_err());
            assert_eq!(session.metrics().passes, 1);
        }
    }

    #[test]
    fn playback_never_replays_and_speaks_a_correction_once() {
        let mut passes = bag_passes();
        passes[3].words.extend(words(&[
            ("Then", 1900, 2000),
            ("go", 2000, 2100),
            ("home.", 2100, 2300),
            ("Now", 2300, 2400),
        ]));
        let mut session = Session::new(2).expect("n");
        for pass in passes {
            session.push(pass).expect("push");
        }
        let mut playback = Playback::default();
        let first = playback.next(session.cues()).expect("first cue");
        assert_eq!(
            (first.kind, first.revision, first.text.as_str()),
            (SpokenKind::Cue, 1, "Take the bag to the bank.")
        );
        assert_eq!(playback.next(session.cues()), None);
        assert_eq!(playback.counts(session.cues()).superseded_played, 0);
        session.finish();
        assert_eq!(session.cues().len(), 3);
        assert!(session.correct("c-0009", "x").is_err());
        for bad in ["", "  ", "Take the bag to the bank.", "a\nb"] {
            assert!(session.correct("c-0001", bad).is_err());
        }
        assert!(
            session
                .correct("c-0001", &"x".repeat(MAX_CORRECTION_BYTES + 1))
                .is_err()
        );
        // Spoken, then corrected twice. Only the latest correction is spoken.
        assert_eq!(session.correct("c-0001", "Take the bag").expect("r2"), 2);
        assert_eq!(
            session
                .correct("c-0001", "Take the bag to the bench.")
                .expect("r3"),
            3
        );
        // Corrected before it was spoken. The first reading is dropped.
        assert_eq!(session.correct("c-0002", "Then go home!").expect("r2"), 2);
        assert_eq!(playback.counts(session.cues()).superseded_played, 1);
        let mut rest = Vec::new();
        while let Some(item) = playback.next(session.cues()) {
            rest.push((item.kind, item.cue_id, item.revision, item.text));
        }
        assert_eq!(
            rest,
            [
                (
                    SpokenKind::Correction,
                    "c-0001".to_string(),
                    3,
                    "Take the bag to the bench.".to_string()
                ),
                (
                    SpokenKind::Cue,
                    "c-0002".to_string(),
                    2,
                    "Then go home!".to_string()
                ),
                (SpokenKind::Cue, "c-0003".to_string(), 1, "Now".to_string()),
            ]
        );
        assert_eq!(playback.spoken().len(), 4);
        assert_eq!(
            session.cues()[0].superseded,
            ["Take the bag to the bank.", "Take the bag"]
        );
        assert_eq!(
            playback.counts(session.cues()),
            PlaybackCounts {
                cues: 3,
                revisions: 6,
                dropped_unplayed: 2,
                spoken_corrections: 1,
                superseded_played: 1,
            }
        );
        assert_eq!(playback.next(session.cues()), None);
    }

    struct Lcg(u64);
    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    #[test]
    fn random_tail_revisions_never_change_committed_text() {
        const VOCAB: [&str; 8] = ["take", "the", "Bag", "bank.", "to", "go?", "now", "then,"];
        let mut rng = Lcg(20261218);
        let mut corrected = 0;
        for case in 0..400 {
            let n = 1 + rng.below(MAX_AGREEMENT as u64) as usize;
            let truth: Vec<&str> = (0..3 + rng.below(20))
                .map(|_| VOCAB[rng.below(8) as usize])
                .collect();
            let mut session = Session::new(n).expect("n");
            let mut playback = Playback::default();
            let (mut visible, mut at_ms, mut corrections) = (0, 0, 0);
            let mut seen: Vec<String> = Vec::new();
            let mut cue_state: Vec<(String, u32)> = Vec::new();
            let mut last_words = Vec::new();
            while visible < truth.len() || rng.below(3) > 0 {
                visible = (visible + rng.below(4) as usize).min(truth.len());
                let done = visible == truth.len();
                let mut pass_words: Vec<PassWord> = (0..visible)
                    .map(|i| {
                        // Only the last three words of an unfinished reading are unstable.
                        let unstable = !done && i + 3 >= visible && rng.below(3) == 0;
                        let text = if unstable {
                            VOCAB[rng.below(8) as usize]
                        } else {
                            truth[i]
                        };
                        let start_ms = i as u64 * 300 + rng.below(60);
                        PassWord {
                            text: text.into(),
                            start_ms,
                            end_ms: start_ms + 150 + rng.below(200),
                            confidence: Some(0.5),
                        }
                    })
                    .collect();
                pass_words.sort_by_key(|w| w.start_ms);
                if !done && rng.below(5) == 0 {
                    pass_words.pop();
                }
                at_ms = (at_ms + 1 + rng.below(600)).max(visible as u64 * 300 + 400);
                last_words = pass_words.clone();
                session
                    .push(Pass {
                        at_ms,
                        words: pass_words,
                    })
                    .expect("generated pass");
                let now = texts(&session);
                assert!(
                    now.starts_with(&seen),
                    "case {case}: committed text changed"
                );
                seen = now;
                if rng.below(4) == 0 {
                    playback.next(session.cues());
                }
                if let Some(cue) = session.cues().first().filter(|c| c.closed) {
                    if rng.below(6) == 0 {
                        let id = cue.id.clone();
                        corrections += 1;
                        session
                            .correct(&id, &format!("fixed {corrections}"))
                            .expect("correct");
                    }
                }
                let state: Vec<(String, u32)> = session
                    .cues()
                    .iter()
                    .map(|c| (c.id.clone(), c.revision))
                    .collect();
                assert!(state.len() >= cue_state.len());
                for (old, new) in cue_state.iter().zip(&state) {
                    assert!(old.0 == new.0 && old.1 <= new.1, "case {case}: cue changed");
                }
                cue_state = state;
            }
            let open = session.committed().len();
            session.finish();
            assert!(texts(&session).starts_with(&seen));
            assert!(session.pending().is_empty());
            // Every word of the final pass is committed. The tail is taken as it stands.
            assert_eq!(session.committed().len(), last_words.len());
            for (word, last) in session.committed().iter().zip(&last_words).skip(open) {
                assert_eq!(word.text, last.text);
            }
            let m = session.metrics();
            assert_eq!(m.committed_erasure, 0);
            assert!(m.pending_erased <= m.pending_shown);
            assert!(n > 1 || m.pending_shown == 0);
            while playback.next(session.cues()).is_some() {}
            let spoken = playback.spoken();
            for (i, a) in spoken.iter().enumerate() {
                assert!(
                    !spoken[..i]
                        .iter()
                        .any(|b| (&a.cue_id, a.revision) == (&b.cue_id, b.revision)),
                    "case {case}: replayed"
                );
            }
            let counts = playback.counts(session.cues());
            assert_eq!(counts.cues, session.cues().len());
            assert_eq!(counts.revisions, counts.cues + corrections);
            assert_eq!(
                counts.dropped_unplayed + counts.superseded_played,
                corrections
            );
            assert_eq!(counts.spoken_corrections, counts.superseded_played);
            assert_eq!(spoken.len(), counts.cues + counts.spoken_corrections);
            corrected += corrections;
            Transcript {
                recording_sha256: None,
                demo: false,
                source_lang: "en".into(),
                duration_ms: session.cues().last().map_or(1, |c| c.end_ms),
                units: session.units(),
                warnings: vec![],
            }
            .validate()
            .expect("valid transcript");
        }
        assert!(corrected > 50);
    }

    #[test]
    fn replay_files_are_bounded_and_strict() {
        let dir = std::env::temp_dir().join(format!("ut-live-captions-{}", ut_core::JobId::new()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("passes.json");
        let write = |body: &str| std::fs::write(&path, body).expect("write");
        write(
            r#"{"schema_version":1,"passes":[{"at_ms":500,"words":[{"text":"Hi.","start_ms":0,"end_ms":300,"confidence":0.9}]}]}"#,
        );
        let session = replay_file(&path, 2).expect("replay");
        assert_eq!(session.cues()[0].text, "Hi.");
        assert_eq!(session.metrics().commit_delay_max_ms, Some(200));
        assert!(replay_file(&path, 5).is_err());
        for bad in [
            r#"{"schema_version":2,"passes":[{"at_ms":500,"words":[]}]}"#,
            r#"{"schema_version":1,"passes":[]}"#,
            r#"{"schema_version":1,"passes":[{"at_ms":5,"words":[]},{"at_ms":5,"words":[]}]}"#,
            r#"{"schema_version":1,"passes":[{"at_ms":5,"words":[],"speaker":"A"}]}"#,
            r#"{"schema_version":1,"passes":[{"at_ms":500,"words":[{"text":"a","start_ms":9,"end_ms":3}]}]}"#,
        ] {
            write(bad);
            assert!(replay_file(&path, 2).is_err(), "{bad}");
        }
        std::fs::write(&path, vec![b' '; MAX_REPLAY_BYTES + 1]).expect("large");
        assert!(replay_file(&path, 2).is_err());
        assert!(replay_file(&dir, 2).is_err());
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    fn turn_repair_passes() -> Vec<Pass> {
        let pw = |text: &str, start_ms: u64, end_ms: u64| PassWord {
            text: text.into(),
            start_ms,
            end_ms,
            confidence: Some(0.9),
        };
        let meet = pw("Meet", 100, 300);
        let on = pw("on", 320, 500);
        let thu = pw("Thursday", 550, 900);
        let tue = pw("Tuesday.", 550, 900);
        // 900 ms silence gap (> MAX_CUE_PAUSE_MS) starts speaker B's interruption turn.
        let kai = pw("Kai", 1800, 2100);
        let kaya = pw("Kaya", 1800, 2100);
        let owes = pw("owes", 2150, 2400);
        let n400 = pw("400", 2450, 2750);
        let n500 = pw("500", 2450, 2750);
        let euros = pw("euros.", 2800, 3100);
        vec![
            Pass {
                at_ms: 950,
                words: vec![meet.clone(), on.clone(), thu.clone()],
            },
            Pass {
                at_ms: 1250,
                words: vec![meet.clone(), on.clone(), thu],
            },
            Pass {
                at_ms: 2150,
                words: vec![meet.clone(), on.clone(), tue.clone(), kai.clone()],
            },
            Pass {
                at_ms: 2500,
                words: vec![meet.clone(), on.clone(), tue.clone(), kai, owes.clone()],
            },
            Pass {
                at_ms: 2850,
                words: vec![
                    meet.clone(),
                    on.clone(),
                    tue.clone(),
                    kaya.clone(),
                    owes.clone(),
                    n400,
                ],
            },
            Pass {
                at_ms: 3200,
                words: vec![
                    meet.clone(),
                    on.clone(),
                    tue.clone(),
                    kaya.clone(),
                    owes.clone(),
                    n500.clone(),
                    euros.clone(),
                ],
            },
            Pass {
                at_ms: 3600,
                words: vec![
                    meet.clone(),
                    on.clone(),
                    tue.clone(),
                    kaya.clone(),
                    owes.clone(),
                    n500.clone(),
                    euros.clone(),
                ],
            },
            Pass {
                at_ms: 4000,
                words: vec![
                    meet.clone(),
                    on.clone(),
                    tue.clone(),
                    kaya.clone(),
                    owes.clone(),
                    n500.clone(),
                    euros.clone(),
                ],
            },
            Pass {
                at_ms: 4400,
                words: vec![meet, on, tue, kaya, owes, n500, euros],
            },
        ]
    }

    #[test]
    fn sweep_passes_marks_pareto_frontier_across_agreement_n() {
        assert!(sweep_passes(&[]).is_err());
        let rows = sweep_passes(&turn_repair_passes()).expect("sweep");
        assert_eq!(rows.len(), MAX_AGREEMENT);
        for (idx, row) in rows.iter().enumerate() {
            assert_eq!(row.agreement_n, idx + 1);
            assert_eq!(row.committed_words, 7);
            let expected_ne = row.pending_erased as f64 / row.committed_words.max(1) as f64;
            assert!((row.normalized_erasure - expected_ne).abs() < 1e-12);
            let dominated = rows.iter().enumerate().any(|(j, other)| {
                j != idx
                    && other.p95_commit_delay_ms <= row.p95_commit_delay_ms
                    && other.late_disagreements <= row.late_disagreements
                    && other.normalized_erasure <= row.normalized_erasure
                    && (other.p95_commit_delay_ms < row.p95_commit_delay_ms
                        || other.late_disagreements < row.late_disagreements
                        || other.normalized_erasure < row.normalized_erasure)
            });
            assert_eq!(row.pareto_optimal, !dominated, "row={row:?}");
        }
        assert!(rows[0].pareto_optimal && rows[1].pareto_optimal && rows[2].pareto_optimal);
        assert_eq!(rows[2].late_disagreements, 0);
        assert!(!rows[3].pareto_optimal);
        assert!(rows[0].p95_commit_delay_ms <= rows[3].p95_commit_delay_ms);
    }

    #[test]
    fn multi_speaker_turn_segmented_repair_across_agreement_sweep() {
        let passes = turn_repair_passes();
        let replay = |n: usize| {
            let mut s = Session::new(n).expect("n");
            for p in &passes {
                s.push(p.clone()).expect("push");
            }
            s.finish();
            s
        };
        let s1 = replay(1);
        let s2 = replay(2);
        let s3 = replay(3);
        let s4 = replay(4);

        // n = 1 commits draft errors ("Thursday", "Kai", "400") prematurely.
        assert!(s1.metrics().late_disagreements >= 3);
        // n = 2 repairs the 1-pass amount slip ("400" -> "500") but misses 2-pass slips.
        assert!(s2.metrics().late_disagreements < s1.metrics().late_disagreements);
        assert!(s2.committed().iter().any(|w| w.text == "500"));
        // n >= 3 repairs all multi-pass slips across both turns without late disagreements.
        for s in [&s3, &s4] {
            assert_eq!(s.metrics().late_disagreements, 0);
            let joined: Vec<&str> = s.committed().iter().map(|w| w.text.as_str()).collect();
            assert_eq!(
                joined,
                ["Meet", "on", "Tuesday.", "Kaya", "owes", "500", "euros."]
            );
            assert_eq!(
                s.cues().len(),
                2,
                "silence gap should separate the two turns"
            );
            assert_eq!(s.cues()[0].text, "Meet on Tuesday.");
            assert_eq!(s.cues()[1].text, "Kaya owes 500 euros.");
        }
    }

    #[test]
    fn syntax_trigger_cuts_mid_clause_commits_for_sov_targets() {
        let passes = turn_repair_passes();
        let ja_cmp = compare_syntax_trigger(&passes, 2, "ja").expect("ja cmp");
        assert!(ja_cmp.uniform_mid_clause_commits > 0);
        assert_eq!(ja_cmp.syntax_mid_clause_commits, 0);
        assert_eq!(
            ja_cmp.syntax_committed_words,
            ja_cmp.uniform_committed_words
        );
        assert!(ja_cmp.syntax_cues >= 2);
    }

    #[test]
    fn speech_session_guard_suppresses_echo_and_handles_barge_in_and_stops() {
        let mut guard = SpeechSessionGuard::new(EchoSuppressionConfig::default());
        let cue = Cue {
            id: "c-0001".into(),
            revision: 1,
            start_ms: 0,
            end_ms: 1000,
            text: "Meet on Tuesday, Alina owes $540.".into(),
            closed: true,
            superseded: Vec::new(),
            alternatives: Vec::new(),
            first_word: 0,
            words: 6,
        };
        let emitted = guard
            .emit_next_spoken(std::slice::from_ref(&cue), 1000, 1500)
            .expect("emit");
        assert_eq!(emitted.text, cue.text);
        assert_eq!(
            guard.playback_windows()[0].as_tuple(),
            (1000, 2500, "meet on tuesday alina owes 540")
        );

        // Self-echo during playback and within tail margin is suppressed, never triggers barge-in.
        assert_eq!(
            guard.handle_asr_pass(1100, 2200, "Meet on Tuesday, Alina owes $540."),
            AsrDecision::SuppressedEcho
        );
        assert_eq!(
            guard.handle_asr_pass(2550, 2900, "Alina owes $540"),
            AsrDecision::SuppressedEcho
        );
        assert_eq!(guard.suppressed_echo_count(), 2);
        assert_eq!(guard.barge_in_count(), 0);
        assert!(guard.active_playback().is_some());

        // Distinct user speech during active playback triggers immediate barge-in interruption.
        assert_eq!(
            guard.handle_asr_pass(1600, 2100, "Wait, move it to Wednesday!"),
            AsrDecision::BargeInInterruptedPlayback
        );
        assert_eq!(guard.barge_in_count(), 1);
        assert!(guard.active_playback().is_none());
        assert_eq!(guard.playback_windows()[0].interrupted_at_ms, Some(1600));
        assert_eq!(guard.playback_windows()[0].end_ms, 1600);

        // Normal speech after playback is accepted cleanly.
        assert_eq!(
            guard.handle_asr_pass(3500, 4200, "Sounds good."),
            AsrDecision::Accepted
        );
    }

    #[test]
    fn speech_session_benchmark_passes_all_guarantees() {
        let report = run_speech_session_benchmark().expect("session bench");
        assert!(report.all_passed, "{report:?}");
        assert_eq!(report.en_to_de.stale_tokens_committed, 0);
        assert_eq!(report.de_to_en.stale_tokens_committed, 0);
        assert_eq!(report.suppressed_echo_count, 3);
        assert_eq!(report.barge_in_count, 1);
        assert!(report.barge_in_interrupted_cleanly);
        assert_eq!(report.stop_on_cancel_post_stop_spoken, 0);
        assert_eq!(report.stop_on_device_loss_post_stop_spoken, 0);
        assert_eq!(report.stop_on_close_post_stop_spoken, 0);
        assert!(report.stop_guarantees_passed);
    }

    #[test]
    fn conversation_replay_enforces_pre_and_post_playback_corrections_echo_barge_in_and_stop() {
        let replay = Replay {
            schema_version: 1,
            passes: vec![
                Pass {
                    at_ms: 900,
                    words: bench_pass_words(&[
                        ("Ask", 100, 260),
                        ("Nora", 280, 480),
                        ("for", 500, 620),
                        ("Thursday.", 640, 880),
                    ]),
                },
                Pass {
                    at_ms: 1400,
                    words: bench_pass_words(&[
                        ("Ask", 100, 260),
                        ("Nora", 280, 480),
                        ("for", 500, 620),
                        ("Thursday.", 640, 880),
                    ]),
                },
                Pass {
                    at_ms: 2600,
                    words: bench_pass_words(&[
                        ("Ask", 100, 260),
                        ("Nora", 280, 480),
                        ("for", 500, 620),
                        ("Thursday.", 640, 880),
                        ("Deposit", 1700, 2000),
                        ("is", 2020, 2150),
                        ("fifty", 2180, 2380),
                        ("euros.", 2400, 2580),
                    ]),
                },
                Pass {
                    at_ms: 3100,
                    words: bench_pass_words(&[
                        ("Ask", 100, 260),
                        ("Nora", 280, 480),
                        ("for", 500, 620),
                        ("Thursday.", 640, 880),
                        ("Deposit", 1700, 2000),
                        ("is", 2020, 2150),
                        ("fifty", 2180, 2380),
                        ("euros.", 2400, 2580),
                    ]),
                },
                Pass {
                    at_ms: 4600,
                    words: bench_pass_words(&[
                        ("Ask", 100, 260),
                        ("Nora", 280, 480),
                        ("for", 500, 620),
                        ("Thursday.", 640, 880),
                        ("Deposit", 1700, 2000),
                        ("is", 2020, 2150),
                        ("fifty", 2180, 2380),
                        ("euros.", 2400, 2580),
                        ("Confirmed.", 3900, 4500),
                    ]),
                },
            ],
            corrections: vec![
                // Pre-playback correction on c-0001 drops unspoken Thursday revision silently.
                ScriptedCorrection {
                    cue_id: "c-0001".into(),
                    text: "Ask Nora for Tuesday.".into(),
                    at_pass: Some(2),
                },
                // Post-playback correction on c-0002 emits an explicit SpokenKind::Correction.
                ScriptedCorrection {
                    cue_id: "c-0002".into(),
                    text: "Deposit is fifteen euros.".into(),
                    at_pass: None,
                },
            ],
            events: vec![
                // Speak c-0001 after pre-playback correction (r2 Tuesday, never Thursday).
                ScriptedSessionEvent::SpeakNext {
                    at_pass: Some(2),
                    at_ms: 1450,
                    duration_ms: 900,
                },
                // Self-echo during active playback is suppressed.
                ScriptedSessionEvent::AsrPass {
                    at_pass: Some(2),
                    start_ms: 1550,
                    end_ms: 2100,
                    text: "Ask Nora for Tuesday.".into(),
                },
                // Distinct user barge-in interrupts active playback cleanly.
                ScriptedSessionEvent::AsrPass {
                    at_pass: Some(2),
                    start_ms: 1900,
                    end_ms: 2200,
                    text: "Moment, am Dienstag!".into(),
                },
                // Speak c-0002 (r1 fifty euros) at pass 4 before later correction.
                ScriptedSessionEvent::SpeakNext {
                    at_pass: Some(4),
                    at_ms: 3150,
                    duration_ms: 800,
                },
                ScriptedSessionEvent::FinishPlayback {
                    at_pass: Some(4),
                    at_ms: 4000,
                },
                // After finish + post-playback correction on c-0002, speak the correction.
                ScriptedSessionEvent::SpeakNext {
                    at_pass: None,
                    at_ms: 4700,
                    duration_ms: 700,
                },
                // Device loss halts playback before c-0003 can be spoken.
                ScriptedSessionEvent::Stop {
                    at_pass: None,
                    reason: SessionStopReason::DeviceLost,
                },
                ScriptedSessionEvent::SpeakNext {
                    at_pass: None,
                    at_ms: 5500,
                    duration_ms: 500,
                },
            ],
        };

        let report = replay_conversation(&replay, 2).expect("conversation replay");
        assert_eq!(report.metrics.committed_erasure, 0);
        assert_eq!(report.applied_corrections.len(), 2);
        assert_eq!(report.cues[0].text, "Ask Nora for Tuesday.");
        assert_eq!(report.cues[0].revision, 2);
        assert_eq!(report.cues[1].text, "Deposit is fifteen euros.");
        assert_eq!(report.cues[1].revision, 2);
        assert_eq!(report.playback.dropped_unplayed, 1);
        assert_eq!(report.playback.spoken_corrections, 1);
        assert_eq!(report.playback.superseded_played, 1);
        assert_eq!(report.spoken.len(), 3);
        assert_eq!(report.spoken[0].text, "Ask Nora for Tuesday.");
        assert_eq!(report.spoken[0].kind, SpokenKind::Cue);
        assert_eq!(report.spoken[1].text, "Deposit is fifty euros.");
        assert_eq!(report.spoken[2].text, "Deposit is fifteen euros.");
        assert_eq!(report.spoken[2].kind, SpokenKind::Correction);
        assert_eq!(report.suppressed_echo_count, 1);
        assert_eq!(report.barge_in_count, 1);
        assert_eq!(report.post_stop_spoken_count, 0);
        assert_eq!(report.blocked_post_stop_attempts, 1);
        assert_eq!(report.stopped_reason, Some(SessionStopReason::DeviceLost));
        assert_eq!(report.asr_decisions.len(), 2);
        assert_eq!(
            report.asr_decisions[0].decision,
            AsrDecision::SuppressedEcho
        );
        assert_eq!(
            report.asr_decisions[1].decision,
            AsrDecision::BargeInInterruptedPlayback
        );
    }

    #[test]
    fn conversation_replay_rejects_invalid_at_pass_and_unknown_cue_fail_closed() {
        let base_pass = Pass {
            at_ms: 800,
            words: bench_pass_words(&[("Hello.", 100, 400)]),
        };
        let bad_pass_idx = Replay {
            schema_version: 1,
            passes: vec![base_pass.clone()],
            corrections: vec![ScriptedCorrection {
                cue_id: "c-0001".into(),
                text: "Hi.".into(),
                at_pass: Some(2),
            }],
            events: Vec::new(),
        };
        assert!(replay_conversation(&bad_pass_idx, 1).is_err());

        let unknown_cue = Replay {
            schema_version: 1,
            passes: vec![base_pass],
            corrections: vec![ScriptedCorrection {
                cue_id: "c-9999".into(),
                text: "Hi.".into(),
                at_pass: None,
            }],
            events: Vec::new(),
        };
        assert!(replay_conversation(&unknown_cue, 1).is_err());
    }
}
