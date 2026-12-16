use std::fs::File;
use std::path::Path;
use std::process::{Command, Stdio};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use ut_core::{UtError, UtResult};

pub const TARGET_SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub samples_mono_f32: Vec<f32>,
    pub duration_ms: u64,
    pub decoder_used: String,
}

/// Tier 1 built-in pure-Rust audio decoder (`symphonia`) -> 16 kHz mono f32 PCM.
/// Falls back to explicit Tier 2 user/PATH `ffmpeg` ONLY if `allow_external_ffmpeg` is true.
pub fn decode_audio_file(path: &Path, allow_external_ffmpeg: bool) -> UtResult<DecodedAudio> {
    match decode_via_symphonia(path) {
        Ok(audio) => Ok(audio),
        Err(symph_err) => {
            if allow_external_ffmpeg {
                decode_audio_via_ffmpeg(path)
            } else {
                Err(UtError::UnsupportedInput {
                    code: "UNSUPPORTED_AUDIO_CODEC".into(),
                    message: format!(
                        "Built-in pure-Rust decoder could not decode '{}' ({symph_err}). Note: Opus/HE-AAC/AC-3/video containers require enabling the explicit external `--allow-ffmpeg` adapter.",
                        path.display()
                    ),
                })
            }
        }
    }
}

fn decode_via_symphonia(path: &Path) -> Result<DecodedAudio, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "no default audio track found".to_string())?;
    let track_id = track.id;
    let sample_rate = track
        .codec_params
        .sample_rate
        .filter(|&sr| sr > 0)
        .ok_or_else(|| "missing or zero sample rate metadata".to_string())?;
    let channels = track
        .codec_params
        .channels
        .map(|c| c.count())
        .unwrap_or(1)
        .max(1);

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;

    let mut mono = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };

        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let frames = decoded.capacity() as u64;
                let mut sample_buf = SampleBuffer::<f32>::new(frames, spec);
                sample_buf.copy_interleaved_ref(decoded);
                let data = sample_buf.samples();
                let ch = spec.channels.count().max(channels);
                for frame in data.chunks(ch) {
                    let sum: f32 = frame.iter().copied().sum();
                    mono.push(sum / frame.len() as f32);
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }

    let resampled = resample_mono_16k(&mono, sample_rate);
    let duration_ms = ((resampled.len() as u64) * 1000) / TARGET_SAMPLE_RATE as u64;
    Ok(DecodedAudio {
        sample_rate: TARGET_SAMPLE_RATE,
        samples_mono_f32: resampled,
        duration_ms,
        decoder_used: "symphonia-pure-rust".into(),
    })
}

/// Tier 2 explicit external FFmpeg pipe (never auto-downloads; invokes user-installed `ffmpeg`).
pub fn decode_audio_via_ffmpeg(path: &Path) -> UtResult<DecodedAudio> {
    let bin = std::env::var_os("UT_FFMPEG_BIN")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("ffmpeg"));

    // Restrict FFmpeg strictly to local `file,pipe` protocols (zero network egress / HLS / HTTP playlist SSRF!)
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let out = Command::new(&bin)
        .arg("-nostdin")
        .arg("-v")
        .arg("error")
        .arg("-protocol_whitelist")
        .arg("file,pipe")
        .arg("-i")
        .arg(&canonical)
        .arg("-ac")
        .arg("1")
        .arg("-ar")
        .arg(TARGET_SAMPLE_RATE.to_string())
        .arg("-f")
        .arg("f32le")
        .arg("pipe:1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| UtError::UnsupportedInput {
            code: "FFMPEG_NOT_AVAILABLE".into(),
            message: format!(
                "External ffmpeg binary '{}' not found ({e}). Install ffmpeg explicitly or convert input to WAV/FLAC/MP3.",
                bin.display()
            ),
        })?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(UtError::UnsupportedInput {
            code: "FFMPEG_DECODE_FAILED".into(),
            message: format!(
                "ffmpeg failed to decode '{}': {}",
                path.display(),
                stderr.trim()
            ),
        });
    }

    let samples: Vec<f32> = out
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&c| f32::from_le_bytes(c))
        .collect();
    let duration_ms = ((samples.len() as u64) * 1000) / TARGET_SAMPLE_RATE as u64;
    Ok(DecodedAudio {
        sample_rate: TARGET_SAMPLE_RATE,
        samples_mono_f32: samples,
        duration_ms,
        decoder_used: "external-ffmpeg-pipe".into(),
    })
}

/// Pure-Rust windowed linear+lowpass resampling to 16 kHz mono f32 (zero C library dependency).
pub fn resample_mono_16k(samples: &[f32], src_rate: u32) -> Vec<f32> {
    if src_rate == 0 || src_rate == TARGET_SAMPLE_RATE || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = src_rate as f64 / TARGET_SAMPLE_RATE as f64;
    let out_len = ((samples.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    // Anti-aliasing box-average when downsampling significantly + linear interpolation
    let half_win = if ratio > 1.5 {
        (ratio * 0.5).floor() as isize
    } else {
        0
    };
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        if half_win > 0 {
            let center = pos.round() as isize;
            let lo = (center - half_win).max(0) as usize;
            let hi = (center + half_win).min(samples.len() as isize - 1) as usize;
            let sum: f32 = samples[lo..=hi].iter().copied().sum();
            out.push(sum / (hi - lo + 1) as f32);
        } else {
            let idx = (pos.floor() as usize).min(samples.len() - 1);
            let next = (idx + 1).min(samples.len() - 1);
            let frac = (pos - idx as f64) as f32;
            out.push(samples[idx] * (1.0 - frac) + samples[next] * frac);
        }
    }
    out
}

/// Write 16 kHz mono 16-bit PCM WAV using pure-Rust `hound`.
pub fn write_wav_16k_mono(path: &Path, samples: &[f32]) -> UtResult<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| UtError::Internal(format!("wav create error: {e}")))?;
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer
            .write_sample(clamped)
            .map_err(|e| UtError::Internal(format!("wav write error: {e}")))?;
    }
    writer
        .finalize()
        .map_err(|e| UtError::Internal(format!("wav finalize error: {e}")))?;
    Ok(())
}
