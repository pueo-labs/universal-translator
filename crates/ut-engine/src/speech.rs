//! Only decoded samples enter the optional local speech process. No temporary recordings.
use super::*;
use std::io::Write;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use ut_audio::Transcript;
use ut_audio::asr::{TimedSpeech, transcript_from_speech};

const MAX_SAMPLES: usize = 30 * 60 * 16_000;
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

pub fn runtime() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let py = PathBuf::from(std::env::var_os("UT_VOICE_PYTHON")?);
    let dir = PathBuf::from(std::env::var_os("UT_VOICE_MODELS")?);
    let script = std::env::var_os("UT_VOICE_SCRIPT")
        .map(PathBuf::from)
        .or_else(|| {
            Some(
                std::env::current_exe()
                    .ok()?
                    .parent()?
                    .parent()?
                    .join("scripts/local_voice.py"),
            )
        })?;
    (py.is_absolute()
        && py.is_file()
        && dir.is_absolute()
        && dir.is_dir()
        && script.is_absolute()
        && script.is_file())
    .then_some((py, dir, script))
}

fn recording_runtime() -> Option<(PathBuf, PathBuf, PathBuf)> {
    runtime().filter(|(_, root, _)| {
        let model = root.join("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
        root.join("silero-vad-v6.3.onnx").is_file()
            && [
                "tokens.txt",
                "encoder.int8.onnx",
                "decoder.int8.onnx",
                "joiner.int8.onnx",
            ]
            .iter()
            .all(|f| model.join(f).is_file())
    })
}

pub fn available() -> bool {
    recording_runtime().is_some()
}

fn run(cmd: Command, samples: Vec<f32>, cancel: &CancelToken) -> UtResult<Vec<TimedSpeech>> {
    run_pcm(cmd, samples, cancel, false)
}

fn run_pcm(
    mut cmd: Command,
    samples: Vec<f32>,
    cancel: &CancelToken,
    playback: bool,
) -> UtResult<Vec<TimedSpeech>> {
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    if samples.is_empty() || samples.len() > MAX_SAMPLES || !samples.iter().all(|s| s.is_finite()) {
        return Err(UtError::Usage(
            "Choose a recording up to 30 minutes with valid audio samples.".into(),
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let error = || {
        if playback {
            UtError::Worker(
                "Cannot play this caption. Check the sound output and local voice setup.".into(),
            )
        } else {
            UtError::Worker("Cannot transcribe this recording. Check the local Parakeet and Silero files and Python environment.".into())
        }
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| error())?;
    let mut input = child.stdin.take().ok_or_else(error)?;
    let reader = child.stdout.take().ok_or_else(error)?;
    let writer = thread::spawn(move || -> std::io::Result<()> {
        let mut buffer = Vec::with_capacity(65536);
        for chunk in samples.chunks(16384) {
            buffer.clear();
            buffer.extend(chunk.iter().flat_map(|x| x.to_le_bytes()));
            input.write_all(&buffer)?;
        }
        Ok(())
    });
    let output = thread::spawn(move || {
        let mut data = Vec::new();
        reader
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut data)
            .map(|_| data)
    });
    let begin = Instant::now();
    let status = loop {
        if cancel.is_cancelled()
            || begin.elapsed() > Duration::from_secs(if playback { 45 } else { 1800 })
        {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let sent = writer.join();
    let data = output.join();
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    if !status.is_some_and(|s| s.success()) || !matches!(sent, Ok(Ok(()))) {
        return Err(error());
    }
    let data = data.map_err(|_| error())?.map_err(|_| error())?;
    if data.len() as u64 > MAX_OUTPUT {
        return Err(error());
    }
    serde_json::from_slice(&data).map_err(|_| error())
}

/// Transcribe into memory for review. Persist only on an explicit export.
pub fn recognize(
    path: &Path,
    source: &str,
    spec: &str,
    ffmpeg: bool,
    cancel: &CancelToken,
) -> UtResult<Transcript> {
    ut_core::validate_lang_code(source, true)?;
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    if !path.is_file() {
        return Err(UtError::Usage("Choose a regular audio file.".into()));
    }
    let digest = sha256_file(path)?;
    let mut tr = recognize_inner(path, source, spec, ffmpeg, cancel)?;
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    check_source(path, digest.as_str())?;
    tr.recording_sha256 = Some(digest);
    tr.demo = spec == "fake";
    tr.validate()?;
    Ok(tr)
}

fn recognize_inner(
    path: &Path,
    source: &str,
    spec: &str,
    ffmpeg: bool,
    cancel: &CancelToken,
) -> UtResult<Transcript> {
    if spec == "parakeet" {
        let (py, dir, script) = recording_runtime().ok_or_else(|| UtError::ModelNotInstalled(
            "Set up Parakeet and Silero for recordings. Check UT_VOICE_MODELS and UT_VOICE_PYTHON.".into()))?;
        let mut cmd = Command::new(py);
        cmd.args(["-I", "-B"])
            .arg(script)
            .arg("--models")
            .arg(dir)
            .arg("--segments");
        let decoded = decode_audio_file(path, ffmpeg)?;
        let duration = decoded.duration_ms;
        let rows = run(cmd, decoded.samples_mono_f32, cancel)?;
        return transcript_from_speech(rows, source, duration);
    }
    let mut asr = build_asr_backend(spec)?;
    let decoded = decode_audio_file(path, ffmpeg)?;
    let transcript = transcribe_pcm_with_guardrails(
        &decoded.samples_mono_f32,
        source,
        &EnergySpectralVad::default(),
        asr.as_mut(),
    )?;
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    Ok(transcript)
}

/// Reopen only a user-chosen recording. A transcript cannot name a file to read.
pub fn verify_recording(path: &Path, tr: &Transcript) -> UtResult<()> {
    let expected = tr.recording_sha256.as_ref().ok_or_else(||UtError::Usage("This transcript has no recording fingerprint. Transcribe the original to enable playback.".into()))?;
    if !path.is_file() || &sha256_file(path)? != expected {
        return Err(UtError::Usage(
            "Choose the same recording that produced these captions.".into(),
        ));
    }
    Ok(())
}

fn cue_samples(
    path: &Path,
    tr: &Transcript,
    index: usize,
    ffmpeg: bool,
    cancel: &CancelToken,
) -> UtResult<Vec<f32>> {
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    tr.validate()?;
    let cue = tr
        .units
        .get(index)
        .filter(|u| {
            u.kind != ut_audio::asr::TranscriptUnitKind::Silence && u.end_ms - u.start_ms <= 30_000
        })
        .ok_or_else(|| UtError::Usage("Select a caption up to 30 seconds long.".into()))?;
    verify_recording(path, tr)?;
    let decoded = decode_audio_file(path, ffmpeg)?;
    verify_recording(path, tr)?;
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    decoded
        .samples_mono_f32
        .get(cue.start_ms as usize * 16..cue.end_ms as usize * 16)
        .map(<[f32]>::to_vec)
        .ok_or_else(|| UtError::Usage("Caption exceeds the recording.".into()))
}

pub fn play_cue(
    path: &Path,
    tr: &Transcript,
    index: usize,
    ffmpeg: bool,
    cancel: &CancelToken,
) -> UtResult<()> {
    let (py, dir, script) = runtime().ok_or_else(|| {
        UtError::ModelNotInstalled("Set up the local voice helper for playback.".into())
    })?;
    let samples = cue_samples(path, tr, index, ffmpeg, cancel)?;
    let mut cmd = Command::new(py);
    cmd.args(["-I", "-B"])
        .arg(script)
        .arg("--models")
        .arg(dir)
        .arg("--play-cue");
    run_pcm(cmd, samples, cancel, true)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playback_uses_only_verified_original_samples_and_rejects_a_replaced_recording() {
        let path = std::env::temp_dir().join(format!("{}.wav", JobId::new().as_str()));
        let mut pcm = vec![0.1; 16000];
        pcm[1600..4800].fill(0.5);
        ut_audio::write_wav_16k_mono(&path, &pcm).expect("wave");
        let mut tr = transcript_from_speech(
            vec![TimedSpeech {
                start_ms: 100,
                end_ms: 300,
                text: "Hi".into(),
            }],
            "en",
            1000,
        )
        .expect("speech");
        let token = CancelToken::new();
        assert!(cue_samples(&path, &tr, 1, false, &token).is_err());
        tr.recording_sha256 = Some(sha256_file(&path).expect("hash"));
        assert!(cue_samples(&path, &tr, 0, false, &token).is_err());
        let samples = cue_samples(&path, &tr, 1, false, &token).expect("slice");
        assert_eq!(samples.len(), 3200);
        assert!(samples.iter().all(|s| (*s - 0.5).abs() < 0.001));
        fs::write(&path, b"another recording").expect("replace");
        assert!(cue_samples(&path, &tr, 1, false, &token).is_err());
        token.cancel();
        assert!(matches!(
            cue_samples(&path, &tr, 1, false, &token),
            Err(UtError::Cancelled)
        ));
        fs::remove_file(path).expect("cleanup");
    }

    #[test]
    fn reject_invalid_audio_before_spawning() {
        let cmd = || Command::new("missing-audio-runtime");
        let token = CancelToken::new();
        for samples in [vec![], vec![f32::NAN], vec![f32::INFINITY]] {
            assert!(matches!(
                run(cmd(), samples, &token),
                Err(UtError::Usage(_))
            ));
        }
        token.cancel();
        assert!(matches!(
            run(cmd(), vec![0.1], &token),
            Err(UtError::Cancelled)
        ));
        assert!(matches!(
            recognize(Path::new("missing"), "en", "parakeet", false, &token),
            Err(UtError::Cancelled)
        ));
    }

    #[test]
    fn helper_rejects_malformed_output_and_honors_cancellation() {
        let cmd = || {
            let mut c = Command::new(std::env::current_exe().expect("test exe"));
            c.args([
                "--exact",
                "speech::tests::reject_invalid_audio_before_spawning",
            ]);
            c
        };
        assert!(matches!(
            run(cmd(), vec![0.1], &CancelToken::new()),
            Err(UtError::Worker(_))
        ));
        let mut slow = Command::new(std::env::current_exe().expect("test exe"));
        slow.args(["--exact", "speech::tests::sleeping_child"])
            .env("UT_TEST_WAITING", "1");
        let token = CancelToken::new();
        let stop = token.clone();
        let canceller = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            stop.cancel()
        });
        let result = run(slow, vec![0.1; 65536], &token);
        canceller.join().expect("cancel");
        assert!(matches!(result, Err(UtError::Cancelled)));
    }

    #[test]
    fn sleeping_child() {
        if std::env::var_os("UT_TEST_WAITING").is_some() {
            thread::sleep(Duration::from_secs(10));
        }
    }
}
