use std::fs::File;
use std::io::Read;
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

// Bound decoded size independently of the compressed file size.
const MAX_SECONDS: usize = 3600;
const MAX_DECODED: usize = MAX_SECONDS * TARGET_SAMPLE_RATE as usize;
const TOO_LONG: &str = "Split recordings longer than one hour into shorter clips.";

fn append_samples(dst: &mut Vec<f32>, data: &[f32], limit: usize) -> Result<(), String> {
    if dst.len().saturating_add(data.len()) > limit {
        return Err(TOO_LONG.into());
    }
    if !data.iter().all(|f| f.is_finite()) {
        return Err("Invalid audio samples.".into());
    }
    dst.try_reserve(data.len())
        .map_err(|_| "Insufficient memory for recording.")?;
    dst.extend_from_slice(data);
    Ok(())
}

fn read_pcm(mut source: impl Read, limit: usize) -> Result<Vec<f32>, String> {
    let mut samples = Vec::new();
    let mut bytes = [0u8; 16384];
    let mut left = 0;
    loop {
        let n = source.read(&mut bytes[left..]).map_err(|e| e.to_string())?;
        if n == 0 {
            if left > 0 || samples.is_empty() {
                return Err("Missing or partial audio samples.".into());
            }
            return Ok(samples);
        }
        let (chunks, tail) = bytes[..left + n].as_chunks::<4>();
        let block: Vec<f32> = chunks.iter().map(|&b| f32::from_le_bytes(b)).collect();
        append_samples(&mut samples, &block, limit)?;
        left = tail.len();
        let offset = chunks.len() * 4;
        bytes.copy_within(offset..offset + left, 0);
    }
}

#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub samples_mono_f32: Vec<f32>,
    pub duration_ms: u64,
    pub decoder_used: String,
}

/// The quick voice helper accepts ordinary short PCM clips. Route longer or
/// differently encoded recordings to Media for decoding and timed review.
pub fn is_voice_clip(path: &Path) -> bool {
    hound::WavReader::open(path).is_ok_and(|reader| {
        let spec = reader.spec();
        spec.channels == 1
            && spec.sample_rate == TARGET_SAMPLE_RATE
            && spec.bits_per_sample == 16
            && spec.sample_format == hound::SampleFormat::Int
            && (1..=30 * TARGET_SAMPLE_RATE).contains(&reader.duration())
    })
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
        .filter(|sr| (1000..=384000).contains(sr))
        .ok_or_else(|| "expected a sample rate between 1 and 384 kHz".to_string())?;
    if track.codec_params.channels.is_some_and(|c| c.count() > 32)
        || track
            .codec_params
            .max_frames_per_packet
            .is_some_and(|n| n > 4_194_304)
    {
        return Err("Audio frame exceeds decoder limits.".into());
    }

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;

    let mut resampled = Vec::new();
    let mut mono = Vec::with_capacity(sample_rate as usize);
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
                let ch = spec.channels.count();
                if spec.rate != sample_rate
                    || !(1..=32).contains(&ch)
                    || frames.saturating_mul(ch as u64) > 4_194_304
                {
                    return Err("Invalid audio format or oversized frame.".into());
                }
                let mut sample_buf = SampleBuffer::<f32>::new(frames, spec);
                sample_buf.copy_interleaved_ref(decoded);
                let data = sample_buf.samples();
                for frame in data.chunks(ch) {
                    let sum: f32 = frame.iter().copied().sum();
                    mono.push(sum / frame.len() as f32);
                    if mono.len() == sample_rate as usize {
                        append_samples(
                            &mut resampled,
                            &resample_mono_16k(&mono, sample_rate),
                            MAX_DECODED,
                        )?;
                        mono.clear();
                    }
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        }
    }

    append_samples(
        &mut resampled,
        &resample_mono_16k(&mono, sample_rate),
        MAX_DECODED,
    )?;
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

    // Limit both protocols and demuxers. A local playlist is not permission
    // to follow references to additional recordings.
    let canonical = std::fs::canonicalize(path)?;
    if !canonical.is_file() {
        return Err(UtError::Usage("Choose a regular audio file.".into()));
    }
    let mut child = Command::new(&bin)
        .arg("-nostdin")
        .arg("-v")
        .arg("error")
        .arg("-protocol_whitelist")
        .arg("file")
        .arg("-format_whitelist")
        .arg("wav,flac,mp3,ogg,mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,aac,ac3,eac3,mpegts,mpeg,avi,asf,aiff,caf")
        .arg("-i")
        .arg(&canonical)
        .arg("-t").arg((MAX_SECONDS+1).to_string())
        .arg("-ac")
        .arg("1")
        .arg("-ar")
        .arg(TARGET_SAMPLE_RATE.to_string())
        .arg("-f")
        .arg("f32le")
        .arg("pipe:1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| UtError::UnsupportedInput {
            code: "FFMPEG_NOT_AVAILABLE".into(),
            message: format!(
                "External ffmpeg binary '{}' not found ({e}). Install ffmpeg explicitly or convert input to WAV/FLAC/MP3.",
                bin.display()
            ),
        })?;

    let samples = child
        .stdout
        .take()
        .ok_or_else(|| "Missing FFmpeg output.".to_owned())
        .and_then(|pipe| read_pcm(pipe, MAX_DECODED));
    if samples.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let failed = |message| UtError::UnsupportedInput {
        code: "FFMPEG_DECODE_FAILED".into(),
        message,
    };
    let samples = samples.map_err(failed)?;
    if !status.success() {
        return Err(failed("FFmpeg could not decode the recording.".into()));
    }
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

#[cfg(test)]
mod bounds {
    use super::*;
    #[test]
    fn pipe_rejects_oversize_partial_empty_and_nonfinite_audio() {
        let frame = 0.5f32.to_le_bytes();
        assert_eq!(read_pcm(&frame[..], 1).expect("sample"), vec![0.5]);
        assert!(read_pcm(&frame[..], 0).is_err());
        assert!(read_pcm(&[][..], 1).is_err());
        assert!(read_pcm(&frame[..3], 1).is_err());
        assert!(read_pcm(&f32::NAN.to_le_bytes()[..], 1).is_err());
        let bytes = frame.repeat(4100);
        assert_eq!(
            read_pcm((&bytes[..1]).chain(&bytes[1..]), 4100)
                .expect("split read")
                .len(),
            4100
        );
    }
}
