use serde::{Deserialize, Serialize};

use crate::ingest::TARGET_SAMPLE_RATE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VadSpanKind {
    Speech,
    Silence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VadSpan {
    pub start_ms: u64,
    pub end_ms: u64,
    pub kind: VadSpanKind,
    pub avg_rms_db: f32,
    pub speech_prob: f32,
}

#[derive(Debug, Clone)]
pub struct VadConfig {
    pub frame_ms: u64,
    /// Conservative RMS speech floor (linear 0..1) above stationary noise floor.
    pub energy_threshold: f32,
    /// Pre/post speech padding in ms so quiet plosives are never clipped.
    pub padding_ms: u64,
    pub min_speech_ms: u64,
    pub min_silence_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            frame_ms: 32,
            energy_threshold: 0.015,
            padding_ms: 200,
            min_speech_ms: 250,
            min_silence_ms: 350,
        }
    }
}

/// Pluggable VAD trait (pure-Rust Energy+ZCR baseline built-in; Silero VAD v5 ONNX plugs in cleanly).
pub trait VadEngine {
    fn segment(&self, samples_16k: &[f32]) -> Vec<VadSpan>;
}

/// Pure-Rust adaptive energy + zero-crossing rate VAD preserving exact original millisecond coordinates.
/// Rejects pure silence and low-level stationary hum before ASR so Whisper never hallucinates on silence.
#[derive(Default)]
pub struct EnergySpectralVad {
    pub config: VadConfig,
}

impl VadEngine for EnergySpectralVad {
    fn segment(&self, samples_16k: &[f32]) -> Vec<VadSpan> {
        let total_ms = ((samples_16k.len() as u64) * 1000) / TARGET_SAMPLE_RATE as u64;
        if samples_16k.is_empty() {
            return Vec::new();
        }
        let frame_samples =
            ((TARGET_SAMPLE_RATE as u64 * self.config.frame_ms) / 1000).max(1) as usize;
        let frames: Vec<(f32, f32)> = samples_16k
            .chunks(frame_samples)
            .map(|chunk| {
                let rms = (chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32).sqrt();
                let mut zc = 0usize;
                for pair in chunk.windows(2) {
                    if (pair[0] >= 0.0) != (pair[1] >= 0.0) {
                        zc += 1;
                    }
                }
                let zcr = zc as f32 / chunk.len().max(1) as f32;
                (rms, zcr)
            })
            .collect();

        // Estimate adaptive stationary noise floor from lower 10th percentile, capped below speech energy
        // so short speech-dense clips do not mistake speech frames for background noise.
        let mut sorted_rms: Vec<f32> = frames.iter().map(|(r, _)| *r).collect();
        sorted_rms.sort_by(|a, b| a.total_cmp(b));
        let noise_floor = sorted_rms
            .get(sorted_rms.len() / 10)
            .copied()
            .unwrap_or(0.0)
            .min(0.04);
        let dyn_thresh = self.config.energy_threshold.max(noise_floor * 2.2);

        let mut raw_speech: Vec<bool> = frames
            .iter()
            .map(|&(rms, zcr)| {
                // Human speech has meaningful energy above floor and moderate ZCR (filters pure DC hum / ultrasonic hiss)
                rms > dyn_thresh && (0.005..=0.55).contains(&zcr)
            })
            .collect();

        // Pad speech frames by `padding_ms`
        let pad_frames = (self.config.padding_ms / self.config.frame_ms.max(1)) as usize;
        if pad_frames > 0 {
            let orig = raw_speech.clone();
            for (i, &is_sp) in orig.iter().enumerate() {
                if is_sp {
                    let lo = i.saturating_sub(pad_frames);
                    let hi = (i + pad_frames).min(raw_speech.len() - 1);
                    for slot in &mut raw_speech[lo..=hi] {
                        *slot = true;
                    }
                }
            }
        }

        // Coalesce contiguous runs into Speech / Silence spans on original timeline
        let mut spans: Vec<VadSpan> = Vec::new();
        let mut run_start = 0usize;
        while run_start < raw_speech.len() {
            let is_sp = raw_speech[run_start];
            let mut run_end = run_start + 1;
            while run_end < raw_speech.len() && raw_speech[run_end] == is_sp {
                run_end += 1;
            }
            let start_ms = (run_start as u64) * self.config.frame_ms;
            let end_ms = ((run_end as u64) * self.config.frame_ms).min(total_ms);
            let avg_rms = frames[run_start..run_end]
                .iter()
                .map(|(r, _)| *r)
                .sum::<f32>()
                / (run_end - run_start) as f32;
            let avg_rms_db = if avg_rms > 1e-7 {
                20.0 * avg_rms.log10()
            } else {
                -120.0
            };
            let kind = if is_sp && end_ms.saturating_sub(start_ms) >= self.config.min_speech_ms {
                VadSpanKind::Speech
            } else {
                VadSpanKind::Silence
            };
            let prob = if kind == VadSpanKind::Speech {
                ((avg_rms / dyn_thresh.max(1e-5)) * 0.5).clamp(0.55, 0.99)
            } else {
                0.05
            };

            if let Some(prev) = spans.last_mut() {
                if prev.kind == kind {
                    prev.end_ms = end_ms;
                    prev.avg_rms_db = (prev.avg_rms_db + avg_rms_db) * 0.5;
                    run_start = run_end;
                    continue;
                }
            }
            spans.push(VadSpan {
                start_ms,
                end_ms,
                kind,
                avg_rms_db,
                speech_prob: prob,
            });
            run_start = run_end;
        }
        spans
    }
}
