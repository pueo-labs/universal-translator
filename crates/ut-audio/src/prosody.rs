//! Pure-Rust PCM acoustic prosody extractor.
//!
//! Implements:
//! - YIN fundamental frequency (`F0`) tracking (de Cheveigné & Kawahara, 2002) with CMNDF + parabolic refinement,
//! - Short-time RMS energy contour & acoustic `<focus>` peak detection,
//! - Speaking-rate & articulation-rate syllable nuclei extraction,
//! - Internal pause interval segmentation (`<pause ms="..."/>`),
//! - Phrase-final intonation slope / excursion detection (`<rising-q>`),
//! - Inline prosodic markup emission and word-aligned prosodic annotation.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProsodyConfig {
    pub frame_ms: u32,
    pub hop_ms: u32,
    pub min_f0_hz: f32,
    pub max_f0_hz: f32,
    pub yin_threshold: f32,
    pub min_pause_ms: u64,
    pub focus_prominence_db: f32,
    pub rising_q_semitones: f32,
}

impl Default for ProsodyConfig {
    fn default() -> Self {
        Self {
            frame_ms: 40,
            hop_ms: 10,
            min_f0_hz: 60.0,
            max_f0_hz: 450.0,
            yin_threshold: 0.15,
            min_pause_ms: 120,
            focus_prominence_db: 3.5,
            rising_q_semitones: 2.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitchFrame {
    pub time_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f0_hz: Option<f32>,
    pub rms: f32,
    pub rms_db: f32,
    pub voiced: bool,
    pub periodicity: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyllableNucleus {
    pub time_ms: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub peak_rms: f32,
    pub peak_rms_db: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f0_hz: Option<f32>,
    pub is_focus: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FocusSpan {
    pub start_ms: u64,
    pub end_ms: u64,
    pub peak_ms: u64,
    pub prominence_db: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_f0_hz: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseInterval {
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tag", rename_all = "snake_case")]
pub enum ProsodicTag {
    Focus {
        start_ms: u64,
        end_ms: u64,
        prominence_db: f32,
    },
    RisingQuestion {
        start_ms: u64,
        end_ms: u64,
        excursion_semitones: f32,
    },
    Pause {
        start_ms: u64,
        end_ms: u64,
        duration_ms: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProsodyReport {
    pub sample_rate: u32,
    pub duration_ms: u64,
    pub pitch_contour: Vec<PitchFrame>,
    pub syllable_nuclei: Vec<SyllableNucleus>,
    pub focus_peaks: Vec<FocusSpan>,
    pub pauses: Vec<PauseInterval>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voiced_f0_mean_hz: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voiced_f0_min_hz: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voiced_f0_max_hz: Option<f32>,
    pub speaking_rate_sps: f32,
    pub articulation_rate_sps: f32,
    pub is_rising_question: bool,
    pub final_pitch_excursion_semitones: f32,
    pub tags: Vec<ProsodicTag>,
    pub inline_markup: String,
}

/// Extract acoustic prosody (`YIN F0`, RMS focus peaks, syllable nuclei, pauses, and rising-question tags)
/// from raw mono PCM `f32` samples.
pub fn extract_prosody(samples: &[f32], sample_rate: u32) -> ProsodyReport {
    extract_prosody_with_config(samples, sample_rate, &ProsodyConfig::default())
}

pub fn extract_prosody_with_config(
    samples: &[f32],
    sample_rate: u32,
    config: &ProsodyConfig,
) -> ProsodyReport {
    if samples.is_empty() || sample_rate == 0 {
        return ProsodyReport {
            sample_rate,
            duration_ms: 0,
            pitch_contour: Vec::new(),
            syllable_nuclei: Vec::new(),
            focus_peaks: Vec::new(),
            pauses: Vec::new(),
            voiced_f0_mean_hz: None,
            voiced_f0_min_hz: None,
            voiced_f0_max_hz: None,
            speaking_rate_sps: 0.0,
            articulation_rate_sps: 0.0,
            is_rising_question: false,
            final_pitch_excursion_semitones: 0.0,
            tags: Vec::new(),
            inline_markup: String::new(),
        };
    }

    let duration_ms = ((samples.len() as u64) * 1000) / sample_rate as u64;
    let clean: Vec<f32> = samples
        .iter()
        .map(|&s| if s.is_finite() { s } else { 0.0 })
        .collect();

    let min_f0 = config.min_f0_hz.clamp(30.0, 300.0);
    let max_f0 = config.max_f0_hz.clamp(min_f0 + 40.0, 1000.0);
    let tau_min = ((sample_rate as f32 / max_f0).floor() as usize).max(2);
    let tau_max = ((sample_rate as f32 / min_f0).ceil() as usize).max(tau_min + 2);
    let frame_len = (((sample_rate as u64 * config.frame_ms.max(10) as u64) / 1000) as usize)
        .max(2 * tau_max + 4);
    let hop_len = (((sample_rate as u64 * config.hop_ms.max(2) as u64) / 1000) as usize).max(1);

    if clean.len() < frame_len {
        return ProsodyReport {
            sample_rate,
            duration_ms,
            pitch_contour: Vec::new(),
            syllable_nuclei: Vec::new(),
            focus_peaks: Vec::new(),
            pauses: Vec::new(),
            voiced_f0_mean_hz: None,
            voiced_f0_min_hz: None,
            voiced_f0_max_hz: None,
            speaking_rate_sps: 0.0,
            articulation_rate_sps: 0.0,
            is_rising_question: false,
            final_pitch_excursion_semitones: 0.0,
            tags: Vec::new(),
            inline_markup: String::new(),
        };
    }

    let mut raw_rms = Vec::new();
    let mut starts = Vec::new();
    let mut pos = 0usize;
    while pos + frame_len <= clean.len() {
        let win = &clean[pos..pos + frame_len];
        let rms = (win.iter().map(|s| s * s).sum::<f32>() / frame_len as f32).sqrt();
        raw_rms.push(rms);
        starts.push(pos);
        pos += hop_len;
    }

    let max_rms = raw_rms.iter().copied().fold(0.0f32, f32::max);
    if max_rms < 1e-4 {
        return ProsodyReport {
            sample_rate,
            duration_ms,
            pitch_contour: starts
                .iter()
                .map(|&st| PitchFrame {
                    time_ms: ((st + frame_len / 2) as u64 * 1000) / sample_rate as u64,
                    f0_hz: None,
                    rms: 0.0,
                    rms_db: -120.0,
                    voiced: false,
                    periodicity: 0.0,
                })
                .collect(),
            syllable_nuclei: Vec::new(),
            focus_peaks: Vec::new(),
            pauses: Vec::new(),
            voiced_f0_mean_hz: None,
            voiced_f0_min_hz: None,
            voiced_f0_max_hz: None,
            speaking_rate_sps: 0.0,
            articulation_rate_sps: 0.0,
            is_rising_question: false,
            final_pitch_excursion_semitones: 0.0,
            tags: Vec::new(),
            inline_markup: String::new(),
        };
    }

    let mut sorted_rms = raw_rms.clone();
    sorted_rms.sort_by(|a, b| a.total_cmp(b));
    let noise_floor = sorted_rms
        .get(sorted_rms.len() / 10)
        .copied()
        .unwrap_or(0.0)
        .min(max_rms * 0.25);
    let speech_thresh = (noise_floor * 2.5).max(max_rms * 0.12).max(1e-4);

    // Run YIN F0 on every frame whose energy exceeds speech_thresh
    let half_w = frame_len / 2;
    let effective_tau_max = tau_max.min(frame_len - half_w - 2);
    let mut frames: Vec<PitchFrame> = Vec::with_capacity(starts.len());

    for (idx, &st) in starts.iter().enumerate() {
        let rms = raw_rms[idx];
        let rms_db = if rms > 1e-7 {
            20.0 * rms.log10()
        } else {
            -120.0
        };
        let time_ms = (((st + frame_len / 2) as u64) * 1000) / sample_rate as u64;

        if rms < speech_thresh || effective_tau_max <= tau_min {
            frames.push(PitchFrame {
                time_ms,
                f0_hz: None,
                rms,
                rms_db,
                voiced: false,
                periodicity: 0.0,
            });
            continue;
        }

        let (f0_opt, periodicity) = yin_frame_f0(
            &clean[st..st + frame_len],
            sample_rate,
            half_w,
            tau_min,
            effective_tau_max,
            config.yin_threshold,
        );
        frames.push(PitchFrame {
            time_ms,
            f0_hz: f0_opt,
            rms,
            rms_db,
            voiced: f0_opt.is_some(),
            periodicity,
        });
    }

    // 3-frame median filter on voiced F0 to suppress isolated octave jumps
    let raw_f0s: Vec<Option<f32>> = frames.iter().map(|f| f.f0_hz).collect();
    for i in 1..frames.len().saturating_sub(1) {
        if let (Some(a), Some(b), Some(c)) = (raw_f0s[i - 1], raw_f0s[i], raw_f0s[i + 1]) {
            let mut tri = [a, b, c];
            tri.sort_by(|x, y| x.total_cmp(y));
            frames[i].f0_hz = Some(tri[1]);
        }
    }

    // Extract active speech boundaries and internal pause intervals
    let active_flags: Vec<bool> = frames.iter().map(|f| f.rms >= speech_thresh).collect();
    let first_active = active_flags.iter().position(|&a| a);
    let last_active = active_flags.iter().rposition(|&a| a);

    let mut pauses = Vec::new();
    if let (Some(lo), Some(hi)) = (first_active, last_active) {
        let mut i = lo;
        while i <= hi {
            if !active_flags[i] {
                let start_idx = i;
                while i <= hi && !active_flags[i] {
                    i += 1;
                }
                let end_idx = i - 1;
                let start_ms = frames[start_idx].time_ms;
                let end_ms = frames[end_idx].time_ms + config.hop_ms as u64;
                let dur = end_ms.saturating_sub(start_ms);
                if dur >= config.min_pause_ms {
                    pauses.push(PauseInterval {
                        start_ms,
                        end_ms,
                        duration_ms: dur,
                    });
                }
            } else {
                i += 1;
            }
        }
    }

    // Smooth RMS contour with 3-tap triangular window for robust syllable nuclei detection
    let mut env = vec![0.0f32; frames.len()];
    for i in 0..frames.len() {
        let left = if i > 0 {
            frames[i - 1].rms
        } else {
            frames[i].rms
        };
        let mid = frames[i].rms;
        let right = if i + 1 < frames.len() {
            frames[i + 1].rms
        } else {
            frames[i].rms
        };
        env[i] = 0.25 * left + 0.5 * mid + 0.25 * right;
    }

    // Active baseline RMS (median of active frames)
    let mut active_rms: Vec<f32> = frames
        .iter()
        .filter(|f| f.rms >= speech_thresh)
        .map(|f| f.rms)
        .collect();
    active_rms.sort_by(|a, b| a.total_cmp(b));
    let baseline_rms = active_rms
        .get(active_rms.len() / 2)
        .copied()
        .unwrap_or(speech_thresh);

    // Peak-pick syllable nuclei separated by >= 90 ms with intervening valley dips
    let min_sep_frames = ((90.0 / config.hop_ms.max(1) as f32).round() as usize).max(2);
    let mut candidate_peaks: Vec<usize> = Vec::new();
    for i in 1..env.len().saturating_sub(1) {
        if env[i] >= speech_thresh * 1.05 && env[i] >= env[i - 1] && env[i] >= env[i + 1] {
            if let Some(&prev) = candidate_peaks.last() {
                if i - prev < min_sep_frames {
                    if env[i] > env[prev] {
                        candidate_peaks.pop();
                        candidate_peaks.push(i);
                    }
                    continue;
                }
                let min_valley = env[prev..=i].iter().copied().fold(f32::INFINITY, f32::min);
                let ref_peak = env[prev].min(env[i]);
                // Require either a 28% amplitude dip OR a silent pause gap between peaks
                let has_pause_between = active_flags[prev..=i].iter().any(|&a| !a);
                if min_valley <= 0.72 * ref_peak || has_pause_between {
                    candidate_peaks.push(i);
                } else if env[i] > env[prev] {
                    candidate_peaks.pop();
                    candidate_peaks.push(i);
                }
            } else {
                candidate_peaks.push(i);
            }
        }
    }

    // Fallback for short single-plateau burst with flat top
    if candidate_peaks.is_empty()
        && let (Some(lo), Some(hi)) = (first_active, last_active)
        && let Some((max_i, _)) = env[lo..=hi]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
    {
        candidate_peaks.push(lo + max_i);
    }

    let mut voiced_vals: Vec<f32> = frames.iter().filter_map(|f| f.f0_hz).collect();
    voiced_vals.sort_by(|a, b| a.total_cmp(b));
    let median_f0 = voiced_vals.get(voiced_vals.len() / 2).copied();

    let mut syllable_nuclei = Vec::with_capacity(candidate_peaks.len());
    let mut focus_peaks = Vec::new();

    for &pk in &candidate_peaks {
        let peak_rms = env[pk];
        let peak_rms_db = 20.0 * peak_rms.max(1e-7).log10();
        let prominence_db = 20.0 * (peak_rms / baseline_rms.max(1e-7)).log10();

        // Expand syllable span left & right down to half-peak or pause boundary
        let mut l = pk;
        while l > 0
            && active_flags[l - 1]
            && env[l - 1] >= peak_rms * 0.45
            && env[l - 1] <= env[l] + 1e-4
        {
            l -= 1;
        }
        let mut r = pk;
        while r + 1 < env.len()
            && active_flags[r + 1]
            && env[r + 1] >= peak_rms * 0.45
            && env[r + 1] <= env[r] + 1e-4
        {
            r += 1;
        }

        let start_ms = frames[l].time_ms.saturating_sub(config.hop_ms as u64 / 2);
        let end_ms = (frames[r].time_ms + config.hop_ms as u64).min(duration_ms);
        let f0_hz = frames[pk]
            .f0_hz
            .or_else(|| frames[l..=r].iter().find_map(|f| f.f0_hz));
        let f0_boost_st = match (f0_hz, median_f0) {
            (Some(f), Some(mf)) if mf > 1.0 => 12.0 * (f / mf).log2(),
            _ => 0.0,
        };
        let is_focus = prominence_db >= config.focus_prominence_db
            || (prominence_db >= 2.0 && f0_boost_st >= 3.0);

        syllable_nuclei.push(SyllableNucleus {
            time_ms: frames[pk].time_ms,
            start_ms,
            end_ms,
            peak_rms,
            peak_rms_db,
            f0_hz,
            is_focus,
        });

        if is_focus {
            focus_peaks.push(FocusSpan {
                start_ms,
                end_ms,
                peak_ms: frames[pk].time_ms,
                prominence_db,
                peak_f0_hz: f0_hz,
            });
        }
    }

    // Voiced F0 summary & Rising Question detection
    let voiced_pts: Vec<(u64, f32)> = frames
        .iter()
        .filter_map(|f| f.f0_hz.map(|hz| (f.time_ms, hz)))
        .collect();

    let (voiced_f0_mean_hz, voiced_f0_min_hz, voiced_f0_max_hz) = if voiced_pts.is_empty() {
        (None, None, None)
    } else {
        let sum: f32 = voiced_pts.iter().map(|(_, f)| *f).sum();
        let min = voiced_pts
            .iter()
            .map(|(_, f)| *f)
            .fold(f32::INFINITY, f32::min);
        let max = voiced_pts
            .iter()
            .map(|(_, f)| *f)
            .fold(f32::NEG_INFINITY, f32::max);
        (Some(sum / voiced_pts.len() as f32), Some(min), Some(max))
    };

    let (is_rising_question, final_pitch_excursion_semitones, rising_start_ms, rising_end_ms) =
        detect_rising_question(&voiced_pts, config.rising_q_semitones);

    // Speaking rate (nuclei / total active utterance span) & articulation rate (excluding pauses)
    let (speaking_rate_sps, articulation_rate_sps) =
        if let (Some(lo), Some(hi)) = (first_active, last_active) {
            let span_ms = (frames[hi].time_ms + config.hop_ms as u64)
                .saturating_sub(frames[lo].time_ms)
                .max(1);
            let pause_ms: u64 = pauses.iter().map(|p| p.duration_ms).sum();
            let art_ms = span_ms.saturating_sub(pause_ms).max(1);
            let count = syllable_nuclei.len() as f32;
            (
                count / (span_ms as f32 / 1000.0),
                count / (art_ms as f32 / 1000.0),
            )
        } else {
            (0.0, 0.0)
        };

    // Assemble time-ordered ProsodicTag list & inline markup
    let mut tags: Vec<ProsodicTag> = Vec::new();
    for f in &focus_peaks {
        tags.push(ProsodicTag::Focus {
            start_ms: f.start_ms,
            end_ms: f.end_ms,
            prominence_db: f.prominence_db,
        });
    }
    for p in &pauses {
        tags.push(ProsodicTag::Pause {
            start_ms: p.start_ms,
            end_ms: p.end_ms,
            duration_ms: p.duration_ms,
        });
    }
    if is_rising_question {
        tags.push(ProsodicTag::RisingQuestion {
            start_ms: rising_start_ms,
            end_ms: rising_end_ms,
            excursion_semitones: final_pitch_excursion_semitones,
        });
    }
    tags.sort_by_key(|t| match t {
        ProsodicTag::Focus { start_ms, .. }
        | ProsodicTag::RisingQuestion { start_ms, .. }
        | ProsodicTag::Pause { start_ms, .. } => *start_ms,
    });

    let inline_markup = format_inline_prosody_timeline(
        &syllable_nuclei,
        &pauses,
        is_rising_question,
        rising_start_ms,
    );

    ProsodyReport {
        sample_rate,
        duration_ms,
        pitch_contour: frames,
        syllable_nuclei,
        focus_peaks,
        pauses,
        voiced_f0_mean_hz,
        voiced_f0_min_hz,
        voiced_f0_max_hz,
        speaking_rate_sps,
        articulation_rate_sps,
        is_rising_question,
        final_pitch_excursion_semitones,
        tags,
        inline_markup,
    }
}

/// Annotate word-timed tokens `(word, start_ms, end_ms)` with inline `<focus>`, `<pause ms="..."/>`,
/// and `<rising-q>` prosodic tags from an extracted `ProsodyReport`.
pub fn annotate_timed_tokens(report: &ProsodyReport, tokens: &[(&str, u64, u64)]) -> String {
    if tokens.is_empty() {
        return report.inline_markup.clone();
    }
    let rising_start = report.tags.iter().find_map(|t| match t {
        ProsodicTag::RisingQuestion { start_ms, .. } => Some(*start_ms),
        _ => None,
    });

    let mut out = Vec::new();
    let mut in_rising = false;
    let mut emitted_pauses = vec![false; report.pauses.len()];

    for (idx, &(word, w_start, w_end)) in tokens.iter().enumerate() {
        if idx > 0 {
            let prev_end = tokens[idx - 1].2;
            for (p_idx, p) in report.pauses.iter().enumerate() {
                if !emitted_pauses[p_idx] && p.end_ms >= prev_end && p.start_ms <= w_start {
                    out.push(format!("<pause ms=\"{}\"/>", p.duration_ms));
                    emitted_pauses[p_idx] = true;
                }
            }
        }
        let is_focus = report.focus_peaks.iter().any(|f| {
            f.peak_ms >= w_start && f.peak_ms <= w_end || (f.start_ms < w_end && f.end_ms > w_start)
        });
        let mut piece = if is_focus {
            format!("<focus>{word}</focus>")
        } else {
            word.to_string()
        };

        if report.is_rising_question
            && !in_rising
            && rising_start.is_some_and(|rs| w_end >= rs || idx + 1 == tokens.len())
        {
            piece = format!("<rising-q>{piece}");
            in_rising = true;
        }
        out.push(piece);
    }

    let mut joined = out.join(" ");
    if in_rising {
        joined.push_str("</rising-q>");
    }
    joined
}

fn format_inline_prosody_timeline(
    nuclei: &[SyllableNucleus],
    pauses: &[PauseInterval],
    is_rising_question: bool,
    rising_start_ms: u64,
) -> String {
    if nuclei.is_empty() && pauses.is_empty() {
        return String::new();
    }
    #[derive(Clone)]
    enum Item {
        Syl(usize, u64),
        Pause(usize, u64),
    }
    let mut items = Vec::with_capacity(nuclei.len() + pauses.len());
    for (i, n) in nuclei.iter().enumerate() {
        items.push(Item::Syl(i, n.start_ms));
    }
    for (i, p) in pauses.iter().enumerate() {
        items.push(Item::Pause(i, p.start_ms));
    }
    items.sort_by_key(|it| match it {
        Item::Syl(_, t) | Item::Pause(_, t) => *t,
    });

    let mut parts = Vec::new();
    let mut rising_open = false;
    for (pos, it) in items.iter().enumerate() {
        match *it {
            Item::Pause(idx, _) => {
                let p = &pauses[idx];
                parts.push(format!("<pause ms=\"{}\"/>", p.duration_ms));
            }
            Item::Syl(idx, _) => {
                let n = &nuclei[idx];
                let core = if n.is_focus {
                    format!("<focus>[{}-{}ms]</focus>", n.start_ms, n.end_ms)
                } else {
                    format!("[{}-{}ms]", n.start_ms, n.end_ms)
                };
                if is_rising_question
                    && !rising_open
                    && (n.end_ms >= rising_start_ms || pos + 1 == items.len())
                {
                    parts.push(format!("<rising-q>{core}"));
                    rising_open = true;
                } else {
                    parts.push(core);
                }
            }
        }
    }
    let mut text = parts.join(" ");
    if is_rising_question && !rising_open {
        text = format!("<rising-q>{text}</rising-q>");
    } else if rising_open {
        text.push_str("</rising-q>");
    }
    text
}

fn yin_frame_f0(
    frame: &[f32],
    sample_rate: u32,
    half_w: usize,
    tau_min: usize,
    tau_max: usize,
    threshold: f32,
) -> (Option<f32>, f32) {
    let mut diff = vec![0.0f32; tau_max + 1];
    for (tau, d_slot) in diff.iter_mut().enumerate().skip(1) {
        let mut sum = 0.0f32;
        for j in 0..half_w {
            let d = frame[j] - frame[j + tau];
            sum += d * d;
        }
        *d_slot = sum;
    }

    let mut cmndf = vec![1.0f32; tau_max + 1];
    let mut running = 0.0f32;
    for tau in 1..=tau_max {
        running += diff[tau];
        cmndf[tau] = if running > 1e-12 {
            diff[tau] * (tau as f32) / running
        } else {
            1.0
        };
    }

    let mut best_tau: Option<usize> = None;
    let mut tau = tau_min;
    while tau <= tau_max {
        if cmndf[tau] < threshold {
            while tau < tau_max && cmndf[tau + 1] < cmndf[tau] {
                tau += 1;
            }
            best_tau = Some(tau);
            break;
        }
        tau += 1;
    }

    let Some(t_star) = best_tau else {
        let min_val = cmndf[tau_min..=tau_max]
            .iter()
            .copied()
            .fold(1.0f32, f32::min);
        return (None, (1.0 - min_val).clamp(0.0, 1.0));
    };

    // Parabolic interpolation around t_star
    let refined_tau = if t_star > 1 && t_star < tau_max {
        let y_m1 = cmndf[t_star - 1];
        let y_0 = cmndf[t_star];
        let y_p1 = cmndf[t_star + 1];
        let denom = 2.0 * (y_m1 - 2.0 * y_0 + y_p1);
        if denom.abs() > 1e-9 {
            let delta = ((y_m1 - y_p1) / denom).clamp(-0.5, 0.5);
            t_star as f32 + delta
        } else {
            t_star as f32
        }
    } else {
        t_star as f32
    };

    let f0 = sample_rate as f32 / refined_tau.max(1.0);
    let periodicity = (1.0 - cmndf[t_star]).clamp(0.0, 1.0);
    (Some(f0), periodicity)
}

fn detect_rising_question(voiced_pts: &[(u64, f32)], min_semitones: f32) -> (bool, f32, u64, u64) {
    if voiced_pts.len() < 6 {
        let start = voiced_pts.first().map(|(t, _)| *t).unwrap_or(0);
        let end = voiced_pts.last().map(|(t, _)| *t).unwrap_or(0);
        return (false, 0.0, start, end);
    }

    let split_base = (voiced_pts.len() * 3 / 5).max(2);
    let tail_start = (voiced_pts.len() * 3 / 4).min(voiced_pts.len() - 2);

    let base_f0 = median_f32(
        &voiced_pts[..split_base]
            .iter()
            .map(|(_, f)| *f)
            .collect::<Vec<_>>(),
    );
    let tail_f0 = median_f32(
        &voiced_pts[tail_start..]
            .iter()
            .map(|(_, f)| *f)
            .collect::<Vec<_>>(),
    );
    let excursion_st = 12.0 * (tail_f0 / base_f0.max(1.0)).log2();

    // Linear slope over the final 40% of voiced frames in semitones / sec
    let slope_idx = (voiced_pts.len() * 3 / 5).min(voiced_pts.len() - 2);
    let tail_slice = &voiced_pts[slope_idx..];
    let xs: Vec<f32> = tail_slice.iter().map(|(t, _)| *t as f32 / 1000.0).collect();
    let ys: Vec<f32> = tail_slice
        .iter()
        .map(|(_, f)| 12.0 * (f / base_f0.max(1.0)).log2())
        .collect();
    let mx = xs.iter().sum::<f32>() / xs.len() as f32;
    let my = ys.iter().sum::<f32>() / ys.len() as f32;
    let sxx: f32 = xs.iter().map(|x| (x - mx) * (x - mx)).sum();
    let sxy: f32 = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum();
    let slope_st_per_sec = if sxx > 1e-6 { sxy / sxx } else { 0.0 };

    let rising = excursion_st >= min_semitones && slope_st_per_sec > 1.0;
    let start_ms = voiced_pts[slope_idx].0;
    let end_ms = voiced_pts.last().map(|(t, _)| *t).unwrap_or(start_ms);
    (rising, excursion_st, start_ms, end_ms)
}

fn median_f32(vals: &[f32]) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut s = vals.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[s.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthesize a harmonic vowel-like syllable with smooth envelope and instantaneous frequency contour.
    fn append_syllable(
        buf: &mut Vec<f32>,
        sr: u32,
        dur_ms: u32,
        f0_start: f32,
        f0_end: f32,
        amp: f32,
    ) {
        let n = (sr as usize * dur_ms as usize) / 1000;
        let mut phase = 0.0f32;
        for i in 0..n {
            let u = i as f32 / n.max(1) as f32;
            let f0 = f0_start + (f0_end - f0_start) * u;
            phase += 2.0 * std::f32::consts::PI * f0 / sr as f32;
            let env = (u * 8.0).min(1.0) * ((1.0 - u) * 8.0).min(1.0);
            let harm = 0.65 * phase.sin() + 0.25 * (2.0 * phase).sin() + 0.10 * (3.0 * phase).sin();
            buf.push(amp * env * harm);
        }
    }

    fn append_silence(buf: &mut Vec<f32>, sr: u32, dur_ms: u32) {
        let n = (sr as usize * dur_ms as usize) / 1000;
        buf.extend(std::iter::repeat_n(0.0f32, n));
    }

    #[test]
    fn yin_f0_tracks_known_pitch_and_distinguishes_declarative_vs_rising_question() {
        let sr = 16_000u32;

        // 1. Declarative contour: steady -> falling pitch (160 Hz -> 115 Hz), with an internal 260 ms pause
        let mut decl = Vec::new();
        append_syllable(&mut decl, sr, 240, 160.0, 158.0, 0.30);
        append_silence(&mut decl, sr, 50);
        append_syllable(&mut decl, sr, 240, 155.0, 150.0, 0.30);
        append_silence(&mut decl, sr, 260);
        append_syllable(&mut decl, sr, 260, 145.0, 115.0, 0.30);

        let decl_rep = extract_prosody(&decl, sr);
        assert!(
            !decl_rep.is_rising_question,
            "declarative utterance must not emit rising-q"
        );
        assert!(decl_rep.final_pitch_excursion_semitones < -1.0);
        assert!(!decl_rep.inline_markup.contains("<rising-q>"));
        assert_eq!(decl_rep.pauses.len(), 1);
        assert!(
            (decl_rep.pauses[0].duration_ms as i64 - 260).abs() <= 45,
            "expected ~260ms pause, got {}ms",
            decl_rep.pauses[0].duration_ms
        );
        assert!(decl_rep.inline_markup.contains("<pause ms=\""));
        assert!(
            decl_rep.syllable_nuclei.len() >= 3,
            "expected >= 3 syllable nuclei, got {}",
            decl_rep.syllable_nuclei.len()
        );
        let mean_f0 = decl_rep.voiced_f0_mean_hz.expect("voiced F0");
        assert!(
            (mean_f0 - 146.0).abs() < 15.0,
            "expected YIN mean F0 ~146 Hz, got {mean_f0:.1}"
        );

        // 2. Rising-question contour with stressed 2nd syllable (0.75 vs 0.25 amplitude = +9.5 dB focus!)
        let mut quest = Vec::new();
        append_syllable(&mut quest, sr, 220, 140.0, 140.0, 0.25);
        append_silence(&mut quest, sr, 60);
        append_syllable(&mut quest, sr, 240, 145.0, 150.0, 0.75);
        append_silence(&mut quest, sr, 220);
        append_syllable(&mut quest, sr, 280, 150.0, 225.0, 0.28);

        let q_rep = extract_prosody(&quest, sr);
        assert!(
            q_rep.is_rising_question,
            "rising pitch 140->225 Hz must trigger <rising-q>, excursion={:.2} st",
            q_rep.final_pitch_excursion_semitones
        );
        assert!(q_rep.final_pitch_excursion_semitones > 3.0);
        assert!(
            !q_rep.focus_peaks.is_empty(),
            "stressed 0.75 syllable must produce <focus> peak"
        );
        assert!(q_rep.inline_markup.contains("<focus>"));
        assert!(q_rep.inline_markup.contains("<rising-q>"));
        assert!(q_rep.inline_markup.contains("<pause ms=\""));
        assert!(
            q_rep.speaking_rate_sps > 1.5 && q_rep.articulation_rate_sps > q_rep.speaking_rate_sps
        );

        // Word-level inline tag annotation check
        let annotated = annotate_timed_tokens(
            &q_rep,
            &[("did", 0, 230), ("you", 260, 520), ("leave", 740, 1020)],
        );
        assert!(annotated.contains("<focus>you</focus>"));
        assert!(annotated.contains("<pause ms=\""));
        assert!(annotated.contains("<rising-q>"));
    }

    #[test]
    fn silence_and_flat_unstressed_utterance_emit_no_spurious_tags() {
        let sr = 16_000u32;
        let silence = vec![0.0f32; sr as usize];
        let sil_rep = extract_prosody(&silence, sr);
        assert!(sil_rep.syllable_nuclei.is_empty());
        assert!(sil_rep.focus_peaks.is_empty());
        assert!(!sil_rep.is_rising_question);
        assert!(sil_rep.inline_markup.is_empty());

        let mut flat = Vec::new();
        for _ in 0..3 {
            append_syllable(&mut flat, sr, 200, 150.0, 150.0, 0.30);
            append_silence(&mut flat, sr, 50);
        }
        let flat_rep = extract_prosody(&flat, sr);
        assert!(
            flat_rep.focus_peaks.is_empty(),
            "equal-energy syllables should have no <focus>"
        );
        assert!(!flat_rep.is_rising_question);
    }

    #[test]
    fn high_sample_rate_48k_prosody_extraction_matches_expected_tags() {
        let sr = 48_000u32;
        let mut buf = Vec::new();
        append_syllable(&mut buf, sr, 200, 120.0, 120.0, 0.25);
        append_silence(&mut buf, sr, 220);
        append_syllable(&mut buf, sr, 220, 125.0, 130.0, 0.70);
        append_silence(&mut buf, sr, 60);
        append_syllable(&mut buf, sr, 250, 135.0, 210.0, 0.28);

        let rep = extract_prosody(&buf, sr);
        assert!(rep.is_rising_question);
        assert!(!rep.focus_peaks.is_empty());
        assert_eq!(rep.pauses.len(), 1);
        assert!(rep.inline_markup.contains("<focus>"));
        assert!(rep.inline_markup.contains("<rising-q>"));
        assert!(rep.inline_markup.contains("<pause ms=\""));
    }
}
