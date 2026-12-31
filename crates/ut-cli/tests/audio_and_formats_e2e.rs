use std::fs;
use std::path::PathBuf;
use std::process::Command;

use ut_audio::{Transcript, decode_audio_file, write_wav_16k_mono};
use ut_core::{CancelToken, CollisionPolicy, JobId, StyleProfile, UtError};
use ut_engine::{SubtitleMode, TranslateJobOptions, transcribe_audio_file, translate_file};
use ut_ooxml::OoxmlPolicy;

fn translator_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

fn synthesize_speech_like_wav(path: &std::path::Path) {
    // 16 kHz mono: 400ms silence + 500ms voiced tone + 700ms silence + 500ms voiced tone + 300ms silence
    let sr = 16_000usize;
    let mut pcm = Vec::with_capacity(sr * 3);
    pcm.extend(std::iter::repeat_n(0.0f32, sr * 4 / 10));
    for i in 0..(sr / 2) {
        let t = i as f32 / sr as f32;
        pcm.push(0.42 * (2.0 * std::f32::consts::PI * 340.0 * t).sin());
    }
    pcm.extend(std::iter::repeat_n(0.0f32, sr * 7 / 10));
    for i in 0..(sr / 2) {
        let t = i as f32 / sr as f32;
        pcm.push(0.45 * (2.0 * std::f32::consts::PI * 460.0 * t).sin());
    }
    pcm.extend(std::iter::repeat_n(0.0f32, sr * 3 / 10));
    write_wav_16k_mono(path, &pcm).expect("write wav");
}

#[test]
fn editable_transcript_json_roundtrip_and_fluent_file_translation() {
    let dir = std::env::temp_dir().join(format!("ut-audio-e2e-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let wav = dir.join("interview.wav");
    let transcript_json = dir.join("interview.ut-transcript.json");
    let ja_vtt = dir.join("interview.ja.vtt");
    let db_path = dir.join("jobs.utdb");
    synthesize_speech_like_wav(&wav);

    // 1. Transcribe WAV directly into editable `.ut-transcript.json`
    let (tr, written) = transcribe_audio_file(&wav, &transcript_json, "en", "fake", false)
        .expect("transcribe to json");
    assert_eq!(written, transcript_json);
    assert!(
        tr.units
            .iter()
            .any(|u| u.text.contains("Universal Translator"))
    );

    // 2. Human fixes a misheard proper noun ONCE in `.ut-transcript.json`
    let mut editable: Transcript =
        serde_json::from_str(&fs::read_to_string(&transcript_json).expect("read json"))
            .expect("parse json");
    for u in &mut editable.units {
        u.text = u
            .text
            .replace("Universal Translator", "Akira-San Translator");
    }
    fs::write(
        &transcript_json,
        serde_json::to_string_pretty(&editable).expect("ser"),
    )
    .expect("save edited");

    // 3. Translate edited `.ut-transcript.json` directly into target `.vtt` subtitles
    let opts = TranslateJobOptions {
        input_path: transcript_json.clone(),
        output_path: Some(ja_vtt.clone()),
        source_lang: "en".into(),
        target_lang: "ja".into(),
        backend_spec: "fake".into(),
        asr_spec: "fake".into(),
        worker_exe: translator_bin(),
        project_id: "audio-proj".into(),
        db_path: Some(db_path.clone()),
        glossary: None,
        style: StyleProfile::default_for("ja"),
        collision: CollisionPolicy::Fail,
        allow_ffmpeg: false,
        bilingual_subtitles: false,
        subtitle_mode: SubtitleMode::PreserveCues,
        write_receipt_file: false,
        ooxml_policy: OoxmlPolicy::default(),
        revise_from_doc_rev_id: None,
        concurrency: 1,
        format_mode: None,
        catalog_context: None,
    };
    let receipt = translate_file(&opts, &CancelToken::new()).expect("translate transcript");
    assert_eq!(receipt.format, "ut-transcript->vtt");
    let mut auto_path = opts.clone();
    auto_path.output_path = None;
    let automatic = translate_file(&auto_path, &CancelToken::new()).expect("auto path");
    assert!(
        automatic
            .output_path
            .as_deref()
            .expect("written")
            .ends_with(".ja.vtt")
    );
    let mut blocked = opts.clone();
    blocked.db_path = Some(dir.join("unopened.utdb"));
    blocked.backend_spec = "index:q4".into();
    assert!(translate_file(&blocked, &CancelToken::new()).is_err());
    assert!(!dir.join("unopened.utdb").exists());
    let vtt_text = fs::read_to_string(&ja_vtt).expect("read vtt");
    assert!(vtt_text.starts_with("WEBVTT"));
    // Japanese CPL line-wrapping may split long Latin tokens across two lines; verify unwrapped cue content!
    let normalized_vtt = vtt_text.replace('\n', " ");
    assert!(
        normalized_vtt.contains("Akira-San") && normalized_vtt.contains("Translator"),
        "edited proper noun missing from translated WebVTT:\n{vtt_text}"
    );

    // 4. End-to-end Project Fluent `.ftl` file translation through engine
    let ftl_in = dir.join("app.ftl");
    let ftl_out = dir.join("app.de.ftl");
    fs::write(
        &ftl_in,
        "-brand = Universal Translator\nhello = Hello { $name }, welcome to { -brand }!\n",
    )
    .expect("write ftl");
    let mut ftl_opts = opts;
    ftl_opts.input_path = ftl_in;
    ftl_opts.output_path = Some(ftl_out.clone());
    ftl_opts.target_lang = "de".into();
    let ftl_receipt = translate_file(&ftl_opts, &CancelToken::new()).expect("translate ftl");
    assert_eq!(ftl_receipt.format, "fluent_ftl");
    let ftl_rendered = fs::read_to_string(&ftl_out).expect("read ftl out");
    assert!(ftl_rendered.contains("-brand = Universal Translator"));
    assert!(ftl_rendered.contains("{ $name }"));
    assert!(ftl_rendered.contains("{ -brand }"));

    // 5. Direct WebVTT translation with `--subtitle-mode resegment-turns` merges fragmented cues!
    let frag_vtt = dir.join("fragmented.vtt");
    let reseg_vtt = dir.join("fragmented.ja.vtt");
    fs::write(
        &frag_vtt,
        concat!(
            "WEBVTT\n\n",
            "1\n00:00:00.000 --> 00:00:01.600\n<v Speaker 1>- When the offline translator</v>\n\n",
            "2\n00:00:01.800 --> 00:00:03.600\n<v Speaker 1>- runs locally on disk.</v>\n\n",
            "3\n00:00:03.900 --> 00:00:05.500\n<v Speaker 2>- Zero cloud upload occurs.</v>\n"
        ),
    )
    .expect("write frag vtt");
    let mut sub_opts = ftl_opts;
    sub_opts.input_path = frag_vtt;
    sub_opts.output_path = Some(reseg_vtt.clone());
    sub_opts.target_lang = "ja".into();
    sub_opts.subtitle_mode = SubtitleMode::ResegmentTurns;
    let sub_rec = translate_file(&sub_opts, &CancelToken::new()).expect("translate vtt resegment");
    assert_eq!(sub_rec.format, "vtt");
    let out_vtt = fs::read_to_string(&reseg_vtt).expect("read reseg vtt");
    assert!(out_vtt.contains("<v Speaker 1>"));
    assert!(out_vtt.contains("<v Speaker 2>"));
    // Fragmented Speaker 1 cues must have been translated as ONE merged sentence turn (1 `[ja]` tag for Speaker 1, 1 for Speaker 2 = 2 total)!
    assert_eq!(
        out_vtt.matches("[ja]").count(),
        2,
        "2 fragmented Speaker 1 cues + 1 Speaker 2 cue must translate as 2 turns, not 3:\n{out_vtt}"
    );
    // CJK wrapping must keep ASCII brand/English words intact (never slicing 'translator' mid-word!)
    assert!(
        out_vtt.contains("translator") && out_vtt.contains("locally"),
        "CJK subtitle wrapping must preserve whole ASCII words:\n{out_vtt}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn multicodec_tier1_symphonia_vs_tier2_opt_in_ffmpeg_opus() {
    let dir = std::env::temp_dir().join(format!("ut-codec-e2e-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let wav = dir.join("clip.wav");
    synthesize_speech_like_wav(&wav);

    // Tier 1 pure-Rust WAV ALWAYS works with zero external tools
    let dec_wav = decode_audio_file(&wav, false).expect("tier1 wav");
    assert_eq!(dec_wav.decoder_used, "symphonia-pure-rust");
    assert_eq!(dec_wav.sample_rate, 16_000);
    assert!(dec_wav.duration_ms >= 2000);

    // If system ffmpeg is installed (verified on this workstation), prove FLAC/MP3/M4A native Symphonia + Opus boundary!
    let ffmpeg_ok = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if ffmpeg_ok {
        let playlist = dir.join("playlist.wav");
        fs::write(&playlist, "ffconcat version 1.0\nfile clip.wav\n").expect("local playlist");
        assert!(decode_audio_file(&playlist, true).is_err());
        let flac = dir.join("clip.flac");
        let mp3 = dir.join("clip.mp3");
        let m4a = dir.join("clip.m4a");
        let opus = dir.join("clip.ogg");

        for (out, extra) in [
            (&flac, vec!["-c:a", "flac"]),
            (&mp3, vec!["-c:a", "libmp3lame", "-b:a", "128k"]),
            (&m4a, vec!["-c:a", "aac", "-b:a", "128k"]),
            (&opus, vec!["-c:a", "libopus", "-b:a", "64k"]),
        ] {
            let status = Command::new("ffmpeg")
                .args(["-nostdin", "-y", "-v", "error", "-i"])
                .arg(&wav)
                .args(&extra)
                .arg(out)
                .status()
                .expect("run ffmpeg transcode");
            assert!(
                status.success(),
                "ffmpeg transcode to {} failed",
                out.display()
            );
        }

        // Pure-Rust Tier 1 Symphonia MUST decode FLAC, MP3, and M4A (AAC) natively without ffmpeg!
        for native in [&flac, &mp3, &m4a] {
            let dec = decode_audio_file(native, false)
                .unwrap_or_else(|e| panic!("Tier 1 Symphonia failed on {}: {e}", native.display()));
            assert_eq!(dec.decoder_used, "symphonia-pure-rust");
            assert_eq!(dec.sample_rate, 16_000);
            assert!(dec.duration_ms >= 1800);
        }

        // Pure-Rust Tier 1 MUST cleanly refuse OGG Opus with UNSUPPORTED_AUDIO_CODEC (never silent ffmpeg!)
        let err =
            decode_audio_file(&opus, false).expect_err("Opus must refuse without --allow-ffmpeg");
        assert!(
            matches!(err, UtError::UnsupportedInput { ref code, .. } if code == "UNSUPPORTED_AUDIO_CODEC"),
            "unexpected error for opus without ffmpeg: {err:?}"
        );

        // Explicit Tier 2 `--allow-ffmpeg` MUST decode OGG Opus cleanly!
        let dec_opus = decode_audio_file(&opus, true).expect("Tier 2 ffmpeg opus");
        assert_eq!(dec_opus.decoder_used, "external-ffmpeg-pipe");
        assert_eq!(dec_opus.sample_rate, 16_000);
        assert!(dec_opus.duration_ms >= 1800);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_live_captions_playback_runs_corrections_echo_barge_in_and_stop_guards() {
    let dir = std::env::temp_dir().join(format!("ut-live-cap-e2e-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("mkdir");
    let script_path = dir.join("conversation_replay.json");
    let script = serde_json::json!({
        "schema_version": 1,
        "passes": [
            {
                "at_ms": 900,
                "words": [
                    {"text": "Ask", "start_ms": 100, "end_ms": 250},
                    {"text": "Nora", "start_ms": 280, "end_ms": 480},
                    {"text": "Thursday.", "start_ms": 500, "end_ms": 850}
                ]
            },
            {
                "at_ms": 1400,
                "words": [
                    {"text": "Ask", "start_ms": 100, "end_ms": 250},
                    {"text": "Nora", "start_ms": 280, "end_ms": 480},
                    {"text": "Thursday.", "start_ms": 500, "end_ms": 850}
                ]
            },
            {
                "at_ms": 2600,
                "words": [
                    {"text": "Ask", "start_ms": 100, "end_ms": 250},
                    {"text": "Nora", "start_ms": 280, "end_ms": 480},
                    {"text": "Thursday.", "start_ms": 500, "end_ms": 850},
                    {"text": "Fifty", "start_ms": 1700, "end_ms": 2050},
                    {"text": "euros.", "start_ms": 2100, "end_ms": 2500}
                ]
            },
            {
                "at_ms": 3100,
                "words": [
                    {"text": "Ask", "start_ms": 100, "end_ms": 250},
                    {"text": "Nora", "start_ms": 280, "end_ms": 480},
                    {"text": "Thursday.", "start_ms": 500, "end_ms": 850},
                    {"text": "Fifty", "start_ms": 1700, "end_ms": 2050},
                    {"text": "euros.", "start_ms": 2100, "end_ms": 2500}
                ]
            }
        ],
        "corrections": [
            {"cue_id": "c-0001", "text": "Ask Nora Tuesday.", "at_pass": 2},
            {"cue_id": "c-0002", "text": "Fifteen euros."}
        ],
        "events": [
            {"at_pass": 2, "kind": "speak_next", "at_ms": 1450, "duration_ms": 800},
            {"at_pass": 2, "kind": "asr_pass", "start_ms": 1500, "end_ms": 2000, "text": "Ask Nora Tuesday."},
            {"at_pass": 2, "kind": "asr_pass", "start_ms": 1850, "end_ms": 2150, "text": "Moment, am Dienstag!"},
            {"at_pass": 4, "kind": "speak_next", "at_ms": 3150, "duration_ms": 600},
            {"at_pass": 4, "kind": "finish_playback", "at_ms": 3800},
            {"kind": "speak_next", "at_ms": 4100, "duration_ms": 600},
            {"kind": "stop", "reason": "cancelled"},
            {"kind": "speak_next", "at_ms": 4800, "duration_ms": 500}
        ]
    });
    fs::write(
        &script_path,
        serde_json::to_string_pretty(&script).expect("json"),
    )
    .expect("write script");

    let bin = env!("CARGO_BIN_EXE_translator");
    let out = Command::new(bin)
        .args(["live-captions"])
        .arg(&script_path)
        .args(["--playback", "--json"])
        .output()
        .expect("run translator live-captions --playback --json");
    assert!(
        out.status.success(),
        "stdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("parse json");
    assert_eq!(parsed["metrics"]["committed_erasure"], 0);
    assert_eq!(parsed["playback"]["dropped_unplayed"], 1);
    assert_eq!(parsed["playback"]["spoken_corrections"], 1);
    assert_eq!(parsed["playback"]["superseded_played"], 1);
    assert_eq!(parsed["suppressed_echo_count"], 1);
    assert_eq!(parsed["barge_in_count"], 1);
    assert_eq!(parsed["post_stop_spoken_count"], 0);
    assert_eq!(parsed["blocked_post_stop_attempts"], 1);
    assert_eq!(parsed["stopped_reason"], "cancelled");

    // Text output mode also succeeds and surfaces superseded + spoken lines.
    let txt = Command::new(bin)
        .args(["live-captions"])
        .arg(&script_path)
        .arg("--playback")
        .output()
        .expect("run translator live-captions --playback");
    assert!(txt.status.success());
    let stdout = String::from_utf8_lossy(&txt.stdout);
    assert!(stdout.contains("superseded: Ask Nora Thursday."));
    assert!(stdout.contains("spoken [correction] c-0002 r2: Fifteen euros."));
    assert!(stdout.contains("suppressed_echo=1, barge_in=1, post_stop_spoken=0"));

    // Invalid correction cue_id fails closed with exit code 4 (INVALID_PASSES).
    let bad_path = dir.join("bad_correction.json");
    fs::write(
        &bad_path,
        r#"{"schema_version":1,"passes":[{"at_ms":500,"words":[{"text":"Hi.","start_ms":100,"end_ms":300}]}],"corrections":[{"cue_id":"c-9999","text":"Bye."}]}"#,
    )
    .expect("write bad");
    let bad = Command::new(bin)
        .args(["live-captions"])
        .arg(&bad_path)
        .args(["--n", "1", "--playback", "--json"])
        .output()
        .expect("run bad replay");
    assert_eq!(bad.status.code(), Some(4));

    let _ = fs::remove_dir_all(&dir);
}
