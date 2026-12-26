use std::f32::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use ut_audio::write_wav_16k_mono;
use ut_core::JobId;

fn translator_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_translator"))
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(translator_bin())
        .env_remove("UT_INDEX_DIR")
        .env_remove("UT_HY_DIR")
        .env_remove("UT_LLAMA_SERVER")
        .env("UT_OLLAMA_PORT", "0")
        .args(args)
        .output()
        .expect("execute translator cli")
}

fn run_cli_json(args: &[&str]) -> Value {
    let out = run_cli(args);
    assert!(
        out.status.success(),
        "cli {args:?} failed (code={:?}):\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|err| {
        panic!(
            "invalid json for {args:?}: {err}\nstdout={}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ut-phd-waves-{tag}-{}", JobId::new()));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn append_syllable(buf: &mut Vec<f32>, sr: u32, dur_ms: u32, f0_start: f32, f0_end: f32, amp: f32) {
    let n = (sr as usize * dur_ms as usize) / 1000;
    let mut phase = 0.0f32;
    for i in 0..n {
        let u = i as f32 / n.max(1) as f32;
        let f0 = f0_start + (f0_end - f0_start) * u;
        phase += 2.0 * PI * f0 / sr as f32;
        let env = (u * 8.0).min(1.0) * ((1.0 - u) * 8.0).min(1.0);
        let harm = 0.65 * phase.sin() + 0.25 * (2.0 * phase).sin() + 0.10 * (3.0 * phase).sin();
        buf.push(amp * env * harm);
    }
}

fn append_chirp_motif(
    buf: &mut Vec<f32>,
    sr: u32,
    dur_ms: u32,
    f_start: f32,
    f_mid: f32,
    f_end: f32,
    amp: f32,
) {
    let n = (sr as usize * dur_ms as usize) / 1000;
    let mut phase = 0.0f32;
    for i in 0..n {
        let u = i as f32 / n.max(1) as f32;
        let f = if u < 0.5 {
            f_start + (f_mid - f_start) * (u * 2.0)
        } else {
            f_mid + (f_end - f_mid) * ((u - 0.5) * 2.0)
        };
        phase += 2.0 * PI * f / sr as f32;
        let env = (u * 10.0).min(1.0) * ((1.0 - u) * 10.0).min(1.0);
        let s = 0.60 * phase.sin() + 0.25 * (2.0 * phase).sin() + 0.15 * (3.0 * phase).sin();
        buf.push(amp * env * s);
    }
}

fn append_silence(buf: &mut Vec<f32>, sr: u32, dur_ms: u32) {
    let n = (sr as usize * dur_ms as usize) / 1000;
    buf.extend(std::iter::repeat_n(0.0f32, n));
}

#[test]
fn detect_conformal_ood_codeswitch_romanization_and_zero_mutation_contract() {
    let dir = temp_test_dir("detect");
    let sample_path = dir.join("mixed.txt");
    let sample_content = "Das Projekt ist ready for deployment";
    fs::write(&sample_path, sample_content).expect("write sample.txt");

    // 1. Default `detect --json` MUST keep exact schema without additive PhD fields.
    let base_text = run_cli_json(&[
        "detect",
        "Review the quarterly budget locally without cloud upload.",
        "--json",
    ]);
    assert_eq!(base_text["lang"], "en");
    assert_eq!(base_text["status"], "identified");
    assert_eq!(base_text["format"], "text");
    assert!(base_text["spans"].is_array());
    assert!(base_text.get("conformal_prediction").is_none());
    assert!(base_text.get("code_switches").is_none());
    assert!(base_text.get("romanization").is_none());

    let base_file = run_cli_json(&["detect", sample_path.to_str().expect("path"), "--json"]);
    assert_eq!(base_file["format"], "txt");
    assert_eq!(base_file["status"], "mixed");
    assert_eq!(base_file["lang"], "und");
    assert!(base_file.get("conformal_prediction").is_none());
    assert!(base_file.get("code_switches").is_none());
    assert!(base_file.get("romanization").is_none());

    // 2. Conformal prediction with default and custom --alpha, preserving core fields.
    let conf_en = run_cli_json(&[
        "detect",
        "Please check the local document before sharing it.",
        "--conformal",
        "--alpha",
        "0.05",
        "--json",
    ]);
    assert_eq!(conf_en["lang"], "en");
    assert_eq!(conf_en["status"], "identified");
    assert_eq!(conf_en["conformal_prediction"]["is_ood"], false);
    assert_eq!(conf_en["conformal_prediction"]["alpha"], 0.05);
    assert!(
        conf_en["conformal_prediction"]["prediction_set"]
            .as_array()
            .expect("prediction_set")
            .iter()
            .any(|v| v == "en")
    );
    assert!(conf_en["romanization"].is_null());

    // Ambiguous da/no pair keeps lang="und", status="ambiguous", conformal set has both.
    let conf_nordic = run_cli_json(&[
        "detect",
        "Det er ikke en god dag for os i dag.",
        "--conformal",
        "--json",
    ]);
    assert_eq!(conf_nordic["lang"], "und");
    assert_eq!(conf_nordic["status"], "ambiguous");
    let nordic_set = conf_nordic["conformal_prediction"]["prediction_set"]
        .as_array()
        .expect("nordic set");
    assert!(nordic_set.iter().any(|v| v == "da"));
    assert!(nordic_set.iter().any(|v| v == "no"));

    // 3. OOD rejection on gibberish & unseen Latin languages.
    for ood in [
        "xkqz wjtp mnbv rtyf ghjk pqzm",
        "Mae'r rhaglen hon yn helpu pobl i ddysgu Cymraeg bob dydd",
    ] {
        let res = run_cli_json(&["detect", ood, "--conformal", "--json"]);
        assert_eq!(res["lang"], "und", "{ood}");
        assert_eq!(res["status"], "unknown", "{ood}");
        assert_eq!(res["conformal_prediction"]["is_ood"], true, "{ood}");
        assert_eq!(
            res["conformal_prediction"]["prediction_set"]
                .as_array()
                .expect("empty set")
                .len(),
            0
        );
    }

    // 4. Sub-sentence code-switching on inline text and file input.
    let cs_inline = run_cli_json(&[
        "detect",
        "Vamos al meeting en München mañana",
        "--code-switches",
        "--json",
    ]);
    assert_eq!(cs_inline["lang"], "und");
    assert_eq!(cs_inline["status"], "mixed");
    let cs_spans = cs_inline["code_switches"]
        .as_array()
        .expect("code_switches");
    assert!(cs_spans.len() >= 2, "{cs_inline}");
    assert!(cs_spans.iter().any(|s| s["lang"] == "es"));

    let cs_file = run_cli_json(&[
        "detect",
        sample_path.to_str().expect("path"),
        "--conformal",
        "--code-switches",
        "--json",
    ]);
    assert_eq!(cs_file["format"], "txt");
    assert_eq!(cs_file["status"], "mixed");
    let file_switches = cs_file["code_switches"].as_array().expect("file switches");
    assert!(file_switches.len() >= 2, "{cs_file}");
    assert!(file_switches.iter().any(|s| s["lang"] == "de"));
    assert!(file_switches.iter().any(|s| s["lang"] == "en"));
    assert!(cs_file["conformal_prediction"].is_object());

    // 5. Arabizi & Pinyin withholding.
    let arabizi = run_cli_json(&[
        "detect",
        "mar7aba ya 7abibi keef 7alak",
        "--conformal",
        "--json",
    ]);
    assert_eq!(arabizi["lang"], "und");
    assert_eq!(arabizi["status"], "unknown");
    assert_eq!(arabizi["romanization"], "Arabizi");
    assert_eq!(arabizi["conformal_prediction"]["is_ood"], true);

    let pinyin = run_cli_json(&[
        "detect",
        "nǐ hǎo, zhōngguó běijīng",
        "--conformal",
        "--json",
    ]);
    assert_eq!(pinyin["lang"], "und");
    assert_eq!(pinyin["status"], "unknown");
    assert_eq!(pinyin["romanization"], "Pinyin");
    assert_eq!(pinyin["conformal_prediction"]["is_ood"], true);

    // Invalid alpha fails cleanly with usage code 2; --alpha alone also enables conformal output.
    let bad_alpha = run_cli(&["detect", "Hello world", "--alpha", "1.5", "--json"]);
    assert_eq!(bad_alpha.status.code(), Some(2));
    let alpha_only = run_cli_json(&[
        "detect",
        "Please check the local document before sharing it.",
        "--alpha",
        "0.05",
        "--json",
    ]);
    assert_eq!(alpha_only["conformal_prediction"]["alpha"], 0.05);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn frame_analyze_checks_temporal_order_and_underspecification_alerts() {
    let dir = temp_test_dir("frame");
    let src_file = dir.join("schedule.txt");
    fs::write(&src_file, "The 09:30 meeting was moved to 11:00.").expect("write schedule");

    // 1. Compatible temporal order.
    let ok = run_cli_json(&[
        "frame",
        "analyze",
        "--src",
        "The 09:30 meeting was moved to 11:00.",
        "--tgt",
        "Die Besprechung um 09:30 Uhr wurde auf 11:00 Uhr verschoben.",
        "--from",
        "en",
        "--to",
        "de",
        "--json",
    ]);
    assert_eq!(ok["temporal_comparison"]["status"], "compatible");
    assert!(ok["temporal_mismatch"].is_null());
    assert!(
        !ok["frame"]["temporal_graph"]["edges"]
            .as_array()
            .expect("edges")
            .is_empty()
    );

    // 2. Reversed temporal shift caught from --file input.
    let reversed = run_cli_json(&[
        "frame",
        "analyze",
        "--file",
        src_file.to_str().expect("file"),
        "--tgt",
        "Die Besprechung um 11:00 Uhr wurde auf 09:30 Uhr verschoben.",
        "--from",
        "en",
        "--to",
        "de",
        "--json",
    ]);
    assert_ne!(reversed["temporal_comparison"]["status"], "compatible");
    assert!(
        reversed["temporal_mismatch"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );

    // 3. Before/after subordination reversal caught.
    let sub_rev = run_cli_json(&[
        "frame",
        "analyze",
        "--src",
        "Please sign the form, before the session ends.",
        "--tgt",
        "Bitte unterschreiben Sie das Formular, nachdem die Sitzung endet.",
        "--from",
        "en",
        "--to",
        "de",
        "--json",
    ]);
    assert_ne!(sub_rev["temporal_comparison"]["status"], "compatible");
    assert!(sub_rev["temporal_mismatch"].is_string());

    // 4. Typological under-specification alerts.
    let clusivity_alert = run_cli_json(&[
        "frame",
        "analyze",
        "--src",
        "We will send the report tomorrow.",
        "--from",
        "en",
        "--to",
        "id",
        "--clusivity",
        "--json",
    ]);
    assert!(
        clusivity_alert["underspec_alerts"]
            .as_array()
            .expect("alerts")
            .iter()
            .any(|a| a["code"] == "CLUSIVITY_AMBIGUOUS")
    );

    let clusivity_clear = run_cli_json(&[
        "frame",
        "analyze",
        "--src",
        "You and I will send the report tomorrow.",
        "--from",
        "en",
        "--to",
        "id",
        "--clusivity",
        "--json",
    ]);
    assert_eq!(
        clusivity_clear["underspec_alerts"]
            .as_array()
            .expect("alerts")
            .len(),
        0
    );

    let evidential_alert = run_cli_json(&[
        "frame",
        "analyze",
        "--src",
        "Mara arrived in Ankara yesterday.",
        "--from",
        "en",
        "--to",
        "tr",
        "--evidential",
        "--json",
    ]);
    assert!(
        evidential_alert["underspec_alerts"]
            .as_array()
            .expect("alerts")
            .iter()
            .any(|a| a["code"] == "EVIDENTIAL_UNSPECIFIED")
    );

    let honorific_alert = run_cli_json(&[
        "frame",
        "analyze",
        "--src",
        "Can you review this report?",
        "--from",
        "en",
        "--to",
        "ja",
        "--honorific",
        "--json",
    ]);
    assert!(
        honorific_alert["underspec_alerts"]
            .as_array()
            .expect("alerts")
            .iter()
            .any(|a| a["code"] == "HONORIFIC_UNSPECIFIED")
    );

    // Underspec flag without --to must return usage error 2.
    let missing_to = run_cli(&[
        "frame",
        "analyze",
        "--src",
        "We will leave soon.",
        "--clusivity",
    ]);
    assert_eq!(missing_to.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn langpack_igt_ingest_retrieve_and_verify_end_to_end() {
    let dir = temp_test_dir("langpack");
    let igt_path = dir.join("sample.igt.txt");
    let pack_path = dir.join("kalamang.pack.json");

    let igt_content = "\
(1) Ma he bo
    ma he bo
    3SG go market
    'She went to the market.'

(2) Ka bo-ko se
    ka bo-ko se
    1SG market-LOC stay
    'I stay at the market.'

(3) Ma se he
    ma se he
    3SG stay go
    'She stays and goes.'
";
    fs::write(&igt_path, igt_content).expect("write igt");

    let ingested = run_cli_json(&[
        "langpack",
        "ingest-igt",
        igt_path.to_str().expect("igt"),
        "--iso",
        "kgv",
        "--name",
        "Kalamang",
        "--to",
        "en",
        "--out",
        pack_path.to_str().expect("pack"),
        "--json",
    ]);
    assert_eq!(ingested["ok"], true);
    assert_eq!(ingested["iso_tag"], "kgv");
    assert_eq!(ingested["examples_count"], 3);
    assert!(ingested["lexicon_entries"].as_u64().unwrap_or(0) >= 4);
    assert!(pack_path.is_file());

    let retrieved = run_cli_json(&[
        "langpack",
        "retrieve",
        pack_path.to_str().expect("pack"),
        "--text",
        "he bo zxqplk",
        "--max-chars",
        "512",
        "--json",
    ]);
    assert!(retrieved["total_chars"].as_u64().unwrap_or(9999) <= 512);
    assert!(
        retrieved["unknown_tokens"]
            .as_array()
            .expect("unknown")
            .iter()
            .any(|t| t == "zxqplk")
    );
    assert!(
        !retrieved["retrieved_examples"]
            .as_array()
            .expect("examples")
            .is_empty()
    );
    assert!(
        !retrieved["translator_notes"]
            .as_array()
            .expect("notes")
            .is_empty()
    );

    let verified_ok = run_cli_json(&[
        "langpack",
        "verify",
        pack_path.to_str().expect("pack"),
        "--src",
        "he bo",
        "--tgt",
        "go market",
        "--json",
    ]);
    assert_eq!(verified_ok["passed"], true);
    assert_eq!(verified_ok["glossed_lexicon_coverage"], 1.0);

    let verified_missing = run_cli_json(&[
        "langpack",
        "verify",
        pack_path.to_str().expect("pack"),
        "--src",
        "he bo",
        "--tgt",
        "sleep river",
        "--json",
    ]);
    assert_eq!(verified_missing["passed"], false);
    assert!(
        !verified_missing["missing_glosses"]
            .as_array()
            .expect("missing")
            .is_empty()
    );

    let verified_unknown = run_cli_json(&[
        "langpack",
        "verify",
        pack_path.to_str().expect("pack"),
        "--src",
        "he zxqplk",
        "--tgt",
        "go dragon",
        "--json",
    ]);
    assert_eq!(verified_unknown["passed"], false);
    assert_eq!(verified_unknown["abstention_recommended"], true);
    assert_eq!(
        verified_unknown["unknown_stems"],
        serde_json::json!(["zxqplk"])
    );

    let verified_abstain = run_cli_json(&[
        "langpack",
        "verify",
        pack_path.to_str().expect("pack"),
        "--src",
        "he zxqplk",
        "--tgt",
        "[ABSTAIN] unknown stem zxqplk",
        "--json",
    ]);
    assert_eq!(verified_abstain["passed"], true);
    assert_eq!(verified_abstain["model_abstained"], true);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn morphology_mdl_segmentation_discovers_affixes_and_compresses() {
    let dir = temp_test_dir("morph");
    let corpus_path = dir.join("morph.txt");
    let corpus = "\
walk walks walked walking rewalk
talk talks talked talking retalk
play plays played playing replay
work works worked working rework
jump jumps jumped jumping rejump
pack packs packed packing repack
walk walks walked walking rewalk
talk talks talked talking retalk
play plays played playing replay
work works worked working rework
";
    fs::write(&corpus_path, corpus).expect("write morph corpus");

    let seg = run_cli_json(&[
        "morphology",
        "segment",
        corpus_path.to_str().expect("corpus"),
        "--iters",
        "12",
        "--json",
    ]);
    let base_bits = seg["baseline_dl_bits"].as_f64().expect("baseline bits");
    let seg_bits = seg["segmented_dl_bits"].as_f64().expect("seg bits");
    assert!(
        seg_bits < base_bits,
        "expected MDL compression {seg_bits} < {base_bits}"
    );
    assert!(seg["compression_ratio"].as_f64().unwrap_or(2.0) < 1.0);
    assert!(
        !seg["discovered_affixes"]
            .as_array()
            .expect("affixes")
            .is_empty()
    );
    assert!(seg["iterations_run"].as_u64().unwrap_or(0) >= 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn first_contact_ccg_bench_rsa_demo_and_decipher_controls_work_end_to_end() {
    let dir = temp_test_dir("fc2");

    // 1. CCG + Active EIG + EquivalenceClass isomorphism bench
    let ccg = run_cli_json(&["first-contact", "ccg-bench", "--json"]);
    assert_eq!(ccg["structural_grammars_checked"], 64);
    assert_eq!(ccg["all_grammars_derive_s"], true);
    assert_eq!(ccg["combinators_ok"], true);
    assert_eq!(ccg["all_passed"], true);
    let worlds = ccg["worlds"].as_array().expect("worlds");
    assert_eq!(worlds.len(), 4);
    for w in worlds {
        assert!(w["target_word_order_posterior"].as_f64().unwrap_or(0.0) > 0.90);
        assert_eq!(w["heldout_parse_ok"], true);
        assert_eq!(w["heldout_compose_ok"], true);
    }
    assert_eq!(ccg["isomorphism_check"]["single_obs_abstained"], true);
    assert_eq!(ccg["isomorphism_check"]["sov_isomorphism_detected"], true);
    assert_eq!(
        ccg["isomorphism_check"]["ambiguous_interpret_abstained"],
        true
    );

    // 2. RSA scalar implicature + collaborative repair without lexicon mutation
    let rsa = run_cli_json(&["first-contact", "rsa-demo", "--json"]);
    assert_eq!(rsa["lexicon_mutated"], false);
    assert_eq!(rsa["scalar_implicature"]["outcome"]["outcome"], "confident");
    assert_eq!(
        rsa["scalar_implicature"]["outcome"]["meaning_id"],
        "some_not_all"
    );
    assert_eq!(
        rsa["repair_turn1_ambiguous"]["outcome"]["outcome"],
        "abstain"
    );
    assert_eq!(rsa["repair_turn2_resolved"]["repair_detected"], true);
    assert_eq!(
        rsa["repair_turn2_resolved"]["contrastive_target_id"],
        "give_cup"
    );
    assert_eq!(
        rsa["repair_turn2_resolved"]["outcome"]["outcome"],
        "confident"
    );

    // 3. Decipherment ScriptEntropyProfile + Shuffled-Anchor negative control
    let syll_path = dir.join("syllabary.txt");
    let syll_lines = build_synthetic_syllabary_lines(42, 420);
    fs::write(&syll_path, syll_lines.join("\n")).expect("write syllabary");

    let dec = run_cli_json(&[
        "first-contact",
        "decipher",
        syll_path.to_str().expect("syll"),
        "--shuffle-control",
        "--json",
    ]);
    assert_eq!(dec["profile"]["regime"], "structured_linguistic_candidate");
    assert!(
        dec["profile"]["excess_bigram_mi_bits"]
            .as_f64()
            .unwrap_or(0.0)
            >= 0.10
    );
    assert!(
        dec["profile"]["zipf_mandelbrot_alpha"]
            .as_f64()
            .unwrap_or(0.0)
            >= 0.40
    );
    assert_ne!(
        dec["shuffled_corpus_profile"]["regime"],
        "structured_linguistic_candidate"
    );
    assert!(
        dec["shuffled_corpus_profile"]["excess_bigram_mi_bits"]
            .as_f64()
            .unwrap_or(1.0)
            < 0.10
    );
    assert_eq!(
        dec["ot_shuffle_control"]["valid_alignment"]["global_abstained"],
        false
    );
    assert!(
        dec["ot_shuffle_control"]["valid_alignment"]["heldout_accuracy"]
            .as_f64()
            .unwrap_or(0.0)
            >= 0.625
    );
    assert_eq!(
        dec["ot_shuffle_control"]["shuffled_anchor_control"]["global_abstained"],
        true
    );
    assert_eq!(
        dec["ot_shuffle_control"]["shuffled_anchor_control"]["committed_non_anchor_count"],
        0
    );

    // Uniform random noise corpus negative control
    let noise_path = dir.join("noise.txt");
    let mut rng = 123_456_789u64;
    let mut noise_lines = Vec::new();
    for _ in 0..320 {
        let mut row = Vec::new();
        for _ in 0..5 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let sym = ((rng >> 32) as usize) % 12;
            row.push(format!("N_{sym:02}"));
        }
        noise_lines.push(row.join(" "));
    }
    fs::write(&noise_path, noise_lines.join("\n")).expect("write noise");
    let dec_noise = run_cli_json(&[
        "first-contact",
        "decipher",
        noise_path.to_str().expect("noise"),
        "--json",
    ]);
    assert_eq!(dec_noise["profile"]["regime"], "uniform_random_noise");

    let _ = fs::remove_dir_all(&dir);
}

fn build_synthetic_syllabary_lines(seed: u64, count: usize) -> Vec<String> {
    let mut rng = seed.wrapping_mul(6364136223846793005).wrapping_add(17);
    let mut next_u64 = || -> u64 {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        rng
    };
    let pick_zipf = |rng_fn: &mut dyn FnMut() -> u64, items: &[usize]| -> usize {
        let r = (rng_fn() >> 32) as f64 / (u32::MAX as f64);
        let weights: Vec<f64> = (0..items.len())
            .map(|i| 1.0 / (i as f64 + 1.0).powf(1.2))
            .collect();
        let tot: f64 = weights.iter().sum();
        let mut acc = 0.0;
        for (&item, w) in items.iter().zip(weights) {
            acc += w / tot;
            if r <= acc {
                return item;
            }
        }
        items[0]
    };

    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let mut toks = Vec::new();
        let s0 = pick_zipf(&mut next_u64, &[0, 1, 2]);
        toks.push(format!("SYL_{s0:02}"));
        let s1 = match s0 {
            0 => pick_zipf(&mut next_u64, &[3, 4, 5]),
            1 => pick_zipf(&mut next_u64, &[4, 5, 6]),
            _ => pick_zipf(&mut next_u64, &[5, 6, 3]),
        };
        toks.push(format!("SYL_{s1:02}"));
        let s2 = match s1 {
            3 | 4 => pick_zipf(&mut next_u64, &[7, 8]),
            _ => pick_zipf(&mut next_u64, &[8, 9]),
        };
        toks.push(format!("SYL_{s2:02}"));
        let s3 = if s2 == 7 {
            10
        } else {
            pick_zipf(&mut next_u64, &[10, 11])
        };
        toks.push(format!("SYL_{s3:02}"));
        if (next_u64() >> 32).is_multiple_of(3) {
            let s4 = pick_zipf(&mut next_u64, &[3, 4, 6]);
            toks.push(format!("SYL_{s4:02}"));
            let s5 = pick_zipf(&mut next_u64, &[10, 11]);
            toks.push(format!("SYL_{s5:02}"));
        }
        out.push(toks.join(" "));
    }
    out
}

#[test]
fn audio_prosody_and_dtw_motif_discovery_work_end_to_end() {
    let dir = temp_test_dir("audio");
    let sr = 16_000u32;

    // 1. Prosody rising-question WAV with stressed focus syllable and internal pause.
    let prosody_wav = dir.join("question.wav");
    let mut q_pcm = Vec::new();
    append_syllable(&mut q_pcm, sr, 220, 140.0, 140.0, 0.25);
    append_silence(&mut q_pcm, sr, 60);
    append_syllable(&mut q_pcm, sr, 240, 145.0, 150.0, 0.75);
    append_silence(&mut q_pcm, sr, 220);
    append_syllable(&mut q_pcm, sr, 280, 150.0, 225.0, 0.28);
    write_wav_16k_mono(&prosody_wav, &q_pcm).expect("write prosody wav");

    let pros = run_cli_json(&[
        "audio",
        "prosody",
        prosody_wav.to_str().expect("wav"),
        "--json",
    ]);
    assert_eq!(pros["decoder_used"], "symphonia-pure-rust");
    assert_eq!(pros["is_rising_question"], true);
    assert!(
        !pros["focus_peaks"]
            .as_array()
            .expect("focus_peaks")
            .is_empty()
    );
    assert_eq!(pros["pauses"].as_array().expect("pauses").len(), 1);
    let markup = pros["inline_markup"].as_str().expect("inline_markup");
    assert!(markup.contains("<focus>"));
    assert!(markup.contains("<rising-q>"));
    assert!(markup.contains("<pause ms=\""));

    // 2. Motif discovery WAV: 2 time-warped & gain-scaled motifs (A x2, B x2) + 1 singleton.
    let motif_wav = dir.join("motifs.wav");
    let mut m_pcm = Vec::new();
    append_silence(&mut m_pcm, sr, 80);
    append_chirp_motif(&mut m_pcm, sr, 240, 320.0, 780.0, 950.0, 0.50);
    append_silence(&mut m_pcm, sr, 140);
    append_chirp_motif(&mut m_pcm, sr, 240, 1450.0, 820.0, 420.0, 0.45);
    append_silence(&mut m_pcm, sr, 140);
    append_chirp_motif(&mut m_pcm, sr, 290, 320.0, 780.0, 950.0, 0.28);
    append_silence(&mut m_pcm, sr, 140);
    append_chirp_motif(&mut m_pcm, sr, 230, 600.0, 610.0, 600.0, 0.40);
    append_silence(&mut m_pcm, sr, 140);
    append_chirp_motif(&mut m_pcm, sr, 200, 1450.0, 820.0, 420.0, 0.65);
    append_silence(&mut m_pcm, sr, 80);
    write_wav_16k_mono(&motif_wav, &m_pcm).expect("write motif wav");

    let motifs = run_cli_json(&[
        "audio",
        "motifs",
        motif_wav.to_str().expect("wav"),
        "--json",
    ]);
    assert_eq!(motifs["decoder_used"], "symphonia-pure-rust");
    assert_eq!(motifs["cluster_count"], 2);
    let clusters = motifs["clusters"].as_array().expect("clusters");
    assert_eq!(clusters.len(), 2);
    assert_eq!(clusters[0]["instances"].as_array().expect("inst").len(), 2);
    assert_eq!(clusters[1]["instances"].as_array().expect("inst").len(), 2);

    // 3. White-noise negative control yields zero motif clusters.
    let noise_wav = dir.join("noise.wav");
    let mut rng = 987_654_321u64;
    let mut noise_pcm = Vec::new();
    for _ in 0..4 {
        for _ in 0..(sr as usize / 4) {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let u1 = ((rng >> 32) as f32 / u32::MAX as f32) * 2.0 - 1.0;
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let u2 = ((rng >> 32) as f32 / u32::MAX as f32) * 2.0 - 1.0;
            noise_pcm.push(0.3 * (u1 + u2) * 0.5);
        }
        append_silence(&mut noise_pcm, sr, 140);
    }
    write_wav_16k_mono(&noise_wav, &noise_pcm).expect("write noise wav");
    let noise_motifs = run_cli_json(&[
        "audio",
        "motifs",
        noise_wav.to_str().expect("wav"),
        "--json",
    ]);
    assert_eq!(noise_motifs["cluster_count"], 0);

    // 4. Help includes new PhD subcommands cleanly alongside existing ones.
    let help = run_cli(&["--help"]);
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).expect("utf8 help");
    for expected in [
        "translator frame analyze",
        "translator langpack ingest-igt",
        "translator morphology segment",
        "translator first-contact ccg-bench|rsa-demo",
        "translator first-contact decipher",
        "translator audio prosody|motifs",
        "translator pdf extract",
        "translator live-captions",
    ] {
        assert!(help_text.contains(expected), "help missing '{expected}'");
    }

    // Missing file check does not panic.
    let missing = Path::new("nonexistent-phd-file.wav");
    let missing_out = run_cli(&[
        "audio",
        "prosody",
        missing.to_str().expect("path"),
        "--json",
    ]);
    assert!(!missing_out.status.success());

    // Human-readable (non-JSON) outputs across new subcommands render cleanly.
    let hr_detect = run_cli(&[
        "detect",
        "Please check the local document before sharing it.",
        "--conformal",
        "--code-switches",
    ]);
    assert!(hr_detect.status.success());
    assert!(String::from_utf8_lossy(&hr_detect.stdout).contains("conformal("));

    let hr_frame = run_cli(&[
        "frame",
        "analyze",
        "--src",
        "We will send the report tomorrow.",
        "--from",
        "en",
        "--to",
        "id",
        "--clusivity",
    ]);
    assert!(hr_frame.status.success());
    assert!(String::from_utf8_lossy(&hr_frame.stdout).contains("CLUSIVITY_AMBIGUOUS"));

    let hr_prosody = run_cli(&["audio", "prosody", prosody_wav.to_str().expect("wav")]);
    assert!(hr_prosody.status.success());
    assert!(String::from_utf8_lossy(&hr_prosody.stdout).contains("Audio Prosody"));

    let hr_motifs = run_cli(&["audio", "motifs", motif_wav.to_str().expect("wav")]);
    assert!(hr_motifs.status.success());
    assert!(String::from_utf8_lossy(&hr_motifs.stdout).contains("2 cluster(s)"));

    let hr_ccg = run_cli(&["first-contact", "ccg-bench"]);
    assert!(hr_ccg.status.success());
    assert!(
        String::from_utf8_lossy(&hr_ccg.stdout).contains("First Contact CCG Bench: passed=true")
    );

    let hr_rsa = run_cli(&["first-contact", "rsa-demo"]);
    assert!(hr_rsa.status.success());
    assert!(String::from_utf8_lossy(&hr_rsa.stdout).contains("First Contact RSA Demo"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn explicit_from_correction_preserves_exact_source_bytes_and_span_offsets() {
    let dir = temp_test_dir("exact-bytes-spans");
    let src_path = dir.join("ambiguous-source.txt");
    let auto_out = dir.join("auto-should-not-exist.de.txt");
    let out_path = dir.join("explicit.de.txt");
    let packet_path = dir.join("discover.packet.json");
    let db_path = dir.join("jobs.utdb");

    // Ambiguous Danish/Norwegian text with UTF-8 BOM, leading/trailing spaces, CRLF, blank line,
    // tab, and multi-byte UTF-8 letters/symbols ('å', '—', '€').
    let tricky_text = "\u{FEFF}  Det er ikke en god dag for os i dag.  \r\n\r\n\tPå en dag med en bok — €42.  \r\n";
    let original_bytes = tricky_text.as_bytes();
    let original_digest = ut_core::sha256_bytes(original_bytes).0;
    fs::write(&src_path, original_bytes).expect("write tricky source");

    // 1. Initial detect withholds (`lang="und"`, `status="ambiguous"`) and emits exact UTF-8 byte spans.
    let detect_auto = run_cli_json(&[
        "detect",
        src_path.to_str().expect("src"),
        "--conformal",
        "--code-switches",
        "--json",
    ]);
    assert_eq!(detect_auto["format"], "txt");
    assert_eq!(detect_auto["lang"], "und");
    assert_eq!(detect_auto["status"], "ambiguous");
    let auto_spans = detect_auto["spans"].as_array().expect("auto spans");
    assert_eq!(auto_spans.len(), 2, "{detect_auto}");
    let span0_text = "Det er ikke en god dag for os i dag";
    let span1_text = "På en dag med en bok";
    let span0_start = tricky_text.find(span0_text).expect("span0 start");
    let span1_start = tricky_text.find(span1_text).expect("span1 start");
    assert_eq!((span0_start, span0_start + span0_text.len()), (5, 40));
    assert_eq!((span1_start, span1_start + span1_text.len()), (48, 69));
    assert_eq!(auto_spans[0]["start"], span0_start as u64);
    assert_eq!(
        auto_spans[0]["end"],
        (span0_start + span0_text.len()) as u64
    );
    assert_eq!(auto_spans[1]["start"], span1_start as u64);
    assert_eq!(
        auto_spans[1]["end"],
        (span1_start + span1_text.len()) as u64
    );

    let assert_valid_byte_spans = |spans: &[Value], expected_slices: &[&str]| {
        let mut prev_end = 0usize;
        assert_eq!(spans.len(), expected_slices.len(), "{spans:?}");
        for (sp, expected) in spans.iter().zip(expected_slices.iter()) {
            let start = sp["start"].as_u64().expect("start") as usize;
            let end = sp["end"].as_u64().expect("end") as usize;
            assert!(prev_end <= start && start < end && end <= original_bytes.len());
            let slice = std::str::from_utf8(&original_bytes[start..end]).expect("utf8 span");
            assert_eq!(slice, *expected);
            prev_end = end;
        }
    };
    assert_valid_byte_spans(
        auto_spans,
        &[
            "Det er ikke en god dag for os i dag",
            "På en dag med en bok",
        ],
    );

    let auto_cs = detect_auto["code_switches"]
        .as_array()
        .expect("code_switches");
    assert!(!auto_cs.is_empty());
    let mut prev_cs_end = 0usize;
    for cs in auto_cs {
        let start = cs["start"].as_u64().expect("cs start") as usize;
        let end = cs["end"].as_u64().expect("cs end") as usize;
        assert!(prev_cs_end <= start && start < end && end <= original_bytes.len());
        assert!(std::str::from_utf8(&original_bytes[start..end]).is_ok());
        prev_cs_end = end;
    }

    // 2. Auto-detect translation MUST refuse (`SOURCE_UNCERTAIN`) and leave input/DB/output untouched.
    let auto_tx = run_cli(&[
        "translate",
        src_path.to_str().expect("src"),
        "--from",
        "auto",
        "--to",
        "de",
        "--out",
        auto_out.to_str().expect("auto_out"),
        "--db",
        db_path.to_str().expect("db"),
        "--backend",
        "fake",
        "--json",
    ]);
    assert_eq!(auto_tx.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&auto_tx.stdout).contains("SOURCE_UNCERTAIN")
            || String::from_utf8_lossy(&auto_tx.stderr).contains("SOURCE_UNCERTAIN")
    );
    assert!(!auto_out.exists());
    assert_eq!(fs::read(&src_path).expect("unmutated"), original_bytes);

    // 3. Explicit `--from da` sets status="explicit" while preserving identical byte span offsets.
    let detect_explicit = run_cli_json(&[
        "detect",
        src_path.to_str().expect("src"),
        "--from",
        "da",
        "--to",
        "de",
        "--conformal",
        "--code-switches",
        "--explore",
        packet_path.to_str().expect("packet"),
        "--json",
    ]);
    assert_eq!(detect_explicit["status"], "explicit");
    assert_eq!(detect_explicit["lang"], "da");
    assert_eq!(detect_explicit["target"], "de");
    assert_eq!(detect_explicit["spans"], detect_auto["spans"]);
    assert_eq!(
        detect_explicit["code_switches"],
        detect_auto["code_switches"]
    );

    // Reopen saved Explore packet and verify exact unmutated UTF-8 bytes & SHA-256 digest.
    let reopened_packet = run_cli_json(&[
        "explore",
        "report",
        packet_path.to_str().expect("packet"),
        "--json",
    ]);
    assert_eq!(reopened_packet["documents"][0]["text"], tricky_text);
    assert_eq!(reopened_packet["documents"][0]["sha256"], original_digest);
    assert_eq!(reopened_packet["documents"][0]["prior"]["language"], "da");
    assert_eq!(
        reopened_packet["documents"][0]["prior"]["status"],
        "Explicit"
    );

    // 4. Translate & save job with explicit `--from da`.
    let receipt = run_cli_json(&[
        "translate",
        src_path.to_str().expect("src"),
        "--from",
        "da",
        "--to",
        "de",
        "--out",
        out_path.to_str().expect("out"),
        "--db",
        db_path.to_str().expect("db"),
        "--backend",
        "fake",
        "--receipt",
        "--json",
    ]);
    assert!(
        matches!(
            receipt["status"].as_str(),
            Some("completed" | "completed_with_warnings")
        ),
        "{receipt}"
    );
    assert_eq!(receipt["coverage"]["total_segments"], 2);
    assert_eq!(receipt["coverage"]["translated"], 2);
    assert_eq!(receipt["source_lang"], "da");
    assert_eq!(receipt["target_lang"], "de");
    assert_eq!(receipt["source_sha256"], original_digest);

    // Output preserves tricky BOM, spaces, CRLF blank line, tab, trailing spaces, and UTF-8.
    let out_text = fs::read_to_string(&out_path).expect("read translated output");
    assert!(out_text.starts_with("\u{FEFF}  "), "{out_text:?}");
    assert!(out_text.contains("  \r\n\r\n\t"), "{out_text:?}");
    assert!(out_text.contains("— €42."), "{out_text:?}");
    assert!(out_text.ends_with("  \r\n"), "{out_text:?}");

    // 5. Inspect source and reopen saved job/receipt after translation: exact bytes, digest, and spans survive.
    assert_eq!(fs::read(&src_path).expect("re-read source"), original_bytes);
    let inspected = run_cli_json(&["inspect", src_path.to_str().expect("src"), "--json"]);
    assert_eq!(inspected["source_sha256"], original_digest);
    assert_eq!(inspected["format"], "txt");
    assert_eq!(inspected["supported"], true);

    let jobs = run_cli_json(&[
        "jobs",
        "list",
        "--db",
        db_path.to_str().expect("db"),
        "--json",
    ]);
    let jobs_arr = jobs.as_array().expect("jobs list");
    assert_eq!(jobs_arr.len(), 1);
    let saved_job = &jobs_arr[0];
    assert_eq!(saved_job["job_id"], receipt["job_id"]);
    assert_eq!(saved_job["source_lang"], "da");
    assert_eq!(saved_job["target_lang"], "de");
    assert_eq!(saved_job["source_sha256"], original_digest);
    assert_eq!(saved_job["state"], receipt["status"]);
    let saved_receipt: Value =
        serde_json::from_str(saved_job["receipt_json"].as_str().expect("receipt_json"))
            .expect("parse saved receipt");
    assert_eq!(saved_receipt["source_sha256"], original_digest);
    assert_eq!(saved_receipt["source_lang"], "da");

    let disk_receipt: Value = serde_json::from_slice(
        &fs::read(format!("{}.ut-receipt.json", out_path.display())).expect("read receipt file"),
    )
    .expect("parse disk receipt");
    assert_eq!(disk_receipt["source_sha256"], original_digest);

    // Re-detect after save/inspect still yields identical byte span offsets into unmutated bytes.
    let redetect = run_cli_json(&[
        "detect",
        src_path.to_str().expect("src"),
        "--from",
        "da",
        "--conformal",
        "--code-switches",
        "--json",
    ]);
    assert_eq!(redetect["spans"], detect_auto["spans"]);
    assert_eq!(redetect["code_switches"], detect_auto["code_switches"]);
    assert_valid_byte_spans(
        redetect["spans"].as_array().expect("redetect spans"),
        &[
            "Det er ikke en god dag for os i dag",
            "På en dag med en bok",
        ],
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn audio_session_bench_enforces_echo_barge_in_stop_and_bidirectional_repair() {
    let bench = run_cli_json(&["audio", "session-bench", "--json"]);
    assert_eq!(bench["all_passed"], true, "{bench}");
    assert_eq!(bench["suppressed_echo_count"], 3);
    assert_eq!(bench["barge_in_count"], 1);
    assert_eq!(bench["barge_in_interrupted_cleanly"], true);
    assert_eq!(bench["stop_guarantees_passed"], true);
    assert_eq!(bench["stop_on_cancel_post_stop_spoken"], 0);
    assert_eq!(bench["stop_on_device_loss_post_stop_spoken"], 0);
    assert_eq!(bench["stop_on_close_post_stop_spoken"], 0);
    assert!(
        bench["stop_on_cancel_blocked_attempts"]
            .as_u64()
            .unwrap_or(0)
            >= 2
    );
    assert!(
        bench["stop_on_device_loss_blocked_attempts"]
            .as_u64()
            .unwrap_or(0)
            >= 2
    );
    assert!(
        bench["stop_on_close_blocked_attempts"]
            .as_u64()
            .unwrap_or(0)
            >= 2
    );

    let en_to_de = &bench["en_to_de"];
    assert_eq!(en_to_de["direction"], "en->de");
    assert_eq!(en_to_de["stale_tokens_committed"], 0);
    assert_eq!(en_to_de["late_disagreements"], 0);
    assert_eq!(en_to_de["committed_erasure"], 0);
    let de_txt = en_to_de["translated_text"].as_str().expect("de text");
    assert!(de_txt.contains("Dienstag") && de_txt.contains("Alina") && de_txt.contains("$540"));
    assert!(
        !de_txt.contains("Donnerstag") && !de_txt.contains("Elena") && !de_txt.contains("$450")
    );

    let de_to_en = &bench["de_to_en"];
    assert_eq!(de_to_en["direction"], "de->en");
    assert_eq!(de_to_en["stale_tokens_committed"], 0);
    assert_eq!(de_to_en["late_disagreements"], 0);
    assert_eq!(de_to_en["committed_erasure"], 0);
    let en_txt = de_to_en["translated_text"].as_str().expect("en text");
    assert!(en_txt.contains("Tuesday") && en_txt.contains("Alina") && en_txt.contains("$540"));
    assert!(!en_txt.contains("Thursday") && !en_txt.contains("Elena") && !en_txt.contains("$450"));

    let hr = run_cli(&["audio", "session-bench"]);
    assert!(hr.status.success());
    assert!(String::from_utf8_lossy(&hr.stdout).contains("Audio Session Bench: all_passed=true"));

    let bad = run_cli(&["audio", "session-bench", "unexpected-arg"]);
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn comedy_brief_audience_pun_guards_and_missing_voice_preserve_script_e2e() {
    use ut_engine::comedy::{
        ComedyBrief, ComedyCheckOptions, ComedyFormatKind, check_script_with_brief,
        guard_comedy_script, validate_comedy_brief, verify_missing_voice_preserves_text,
    };

    let example_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("examples")
        .join("office-lights.utset");
    let checked = run_cli_json(&[
        "comedy",
        "check",
        example_path.to_str().expect("utset path"),
        "--json",
    ]);
    assert_eq!(checked["beats_count"], 4);
    assert_eq!(checked["warnings"].as_array().expect("warnings").len(), 0);

    let brief = ComedyBrief {
        format: ComedyFormatKind::TwoPersonExchange,
        venue: "Tokyo office party".into(),
        relationship: "peers".into(),
        persona: "new hire".into(),
        language_level: "conversational peers".into(),
        protected_facts: vec!["10分".into(), "手を振る".into()],
        comic_target: "motion sensor lights".into(),
        boundaries: vec!["no Kansai stereotype".into()],
        invention_tag: "invented_waving_roster".into(),
    };
    validate_comedy_brief(&brief).expect("valid brief");

    let approved_script = "A: {10分|じゅっぷん}ごとに手を振る係を雇ったんだ。\n[600] B: スイッチ買えよ。\nA: じゃあ、この人は？\n[320] B: スイッチ押す係。";
    let ok = check_script_with_brief(approved_script, &brief, &ComedyCheckOptions::default())
        .expect("check brief");
    assert!(ok.passed, "{:?}", ok.warnings);

    // Missing protected fact + pun literal fallback + Kansai register mismatch.
    let broken = guard_comedy_script(
        "A: なんでやねん、手を振るんだ。\n[300] B: lightは直訳するとこうだよ。",
        &brief,
        &["light"],
        &ComedyCheckOptions::default(),
    )
    .expect("guard");
    let codes: Vec<_> = broken.warnings.iter().map(|w| w.code.as_str()).collect();
    assert!(
        codes.contains(&"COMEDY_PROTECTED_FACT_MISSING"),
        "{codes:?}"
    );
    assert!(codes.contains(&"COMEDY_PUN_LITERAL_FALLBACK"), "{codes:?}");
    assert!(
        codes.contains(&"COMEDY_AUDIENCE_REGISTER_MISMATCH"),
        "{codes:?}"
    );

    // Missing local voice leaves approved script text and cues byte-for-byte identical.
    let missing_voice_dir = temp_test_dir("missing-voice-root");
    let voice_report = verify_missing_voice_preserves_text(
        approved_script,
        &ComedyCheckOptions::default(),
        Some(&missing_voice_dir),
    )
    .expect("verify missing voice");
    assert!(!voice_report.voice_available);
    assert_eq!(voice_report.voice_status_code, "LOCAL_VOICE_MISSING");
    assert!(voice_report.text_identical);
    assert!(voice_report.cues_identical);
    assert_eq!(voice_report.preserved_script, approved_script);
    assert_eq!(voice_report.preserved_beats.len(), 4);
    assert_eq!(voice_report.preserved_beats[1].pause_ms, 600);
    let _ = fs::remove_dir_all(&missing_voice_dir);
}

#[test]
fn comedy_check_cli_enforces_brief_audience_protected_facts_and_pun_sources() {
    use ut_engine::comedy::{ComedyBrief, ComedyFormatKind};

    let dir = temp_test_dir("comedy-cli-guard");
    let brief_path = dir.join("brief.json");
    let bad_script_path = dir.join("bad.txt");
    let good_script_path = dir.join("good.txt");
    let embedded_utset_path = dir.join("embedded.utset");

    let brief = ComedyBrief {
        format: ComedyFormatKind::TwoPersonExchange,
        venue: "Executive client summit".into(),
        relationship: "client formal".into(),
        persona: "new hire".into(),
        language_level: "formal polite keigo".into(),
        protected_facts: vec!["10分".into(), "手を振る".into()],
        comic_target: "motion sensor lights".into(),
        boundaries: vec!["forbid:Tanaka-san".into(), "no Kansai stereotype".into()],
        invention_tag: "invented_waving_roster".into(),
    };
    fs::write(
        &brief_path,
        serde_json::to_string_pretty(&brief).expect("serialize brief"),
    )
    .expect("write brief");

    // Drops "10分", leaks "light", uses blunt casual imperative + Kansai + forbidden name.
    fs::write(
        &bad_script_path,
        "A: なんでやねん、Tanaka-sanが手を振るんだよ。\n[300] B: スイッチ買えよ、lightは直訳だから。",
    )
    .expect("write bad script");

    fs::write(
        &good_script_path,
        "A: {10分|じゅっぷん}ごとに手を振る担当でございます。\n[350] B: スイッチをご購入いただけますでしょうか。",
    )
    .expect("write good script");

    // 1. CLI with --brief and --pun-source catches all guard failures in --json output.
    let flagged = run_cli_json(&[
        "comedy",
        "check",
        bad_script_path.to_str().expect("bad path"),
        "--brief",
        brief_path.to_str().expect("brief path"),
        "--pun-source",
        "light",
        "--json",
    ]);
    assert_eq!(flagged["beats_count"], 2);
    assert_eq!(flagged["brief_guard"]["passed"], false);
    assert_eq!(
        flagged["brief_guard"]["missing_protected_facts"],
        serde_json::json!(["10分"])
    );
    let codes: Vec<_> = flagged["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .filter_map(|w| w["code"].as_str())
        .collect();
    for expected in [
        "COMEDY_PROTECTED_FACT_MISSING",
        "COMEDY_AUDIENCE_REGISTER_MISMATCH",
        "COMEDY_PUN_LITERAL_FALLBACK",
        "COMEDY_BOUNDARY_VIOLATION",
    ] {
        assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
    }

    // 2. Clean formal script passes --brief check cleanly.
    let passed = run_cli_json(&[
        "comedy",
        "check",
        good_script_path.to_str().expect("good path"),
        "--brief",
        brief_path.to_str().expect("brief path"),
        "--json",
    ]);
    assert_eq!(passed["brief_guard"]["passed"], true, "{passed}");
    assert_eq!(passed["warnings"].as_array().expect("warnings").len(), 0);

    // 3. Inline --audience + repeatable & comma-separated --protected-fact + --pun-source without --brief.
    let inline = run_cli_json(&[
        "comedy",
        "check",
        bad_script_path.to_str().expect("bad path"),
        "--audience",
        "formal polite keigo",
        "--protected-fact",
        "10分,電気",
        "--protected-fact",
        "手を振る",
        "--pun-source",
        "light",
        "--json",
    ]);
    assert_eq!(inline["brief_guard"]["passed"], false);
    assert_eq!(
        inline["brief_guard"]["missing_protected_facts"],
        serde_json::json!(["10分", "電気"])
    );
    let inline_codes: Vec<_> = inline["warnings"]
        .as_array()
        .expect("inline warnings")
        .iter()
        .filter_map(|w| w["code"].as_str())
        .collect();
    assert!(inline_codes.contains(&"COMEDY_PROTECTED_FACT_MISSING"));
    assert!(inline_codes.contains(&"COMEDY_AUDIENCE_REGISTER_MISMATCH"));
    assert!(inline_codes.contains(&"COMEDY_PUN_LITERAL_FALLBACK"));

    // Human-readable output surfaces brief guard summary & warnings cleanly.
    let text_out = run_cli(&[
        "comedy",
        "check",
        bad_script_path.to_str().expect("bad path"),
        "--audience",
        "formal polite keigo",
        "--protected-fact",
        "10分",
    ]);
    assert!(text_out.status.success());
    let stdout = String::from_utf8_lossy(&text_out.stdout);
    assert!(stdout.contains("brief guard"), "{stdout}");
    assert!(stdout.contains("COMEDY_PROTECTED_FACT_MISSING"), "{stdout}");

    // 4. Embedded brief_details in .utset triggers guard without extra CLI flags.
    let embedded = serde_json::json!({
        "version": 1,
        "format": 2,
        "source": "en",
        "target": "ja",
        "brief": "Office sensor lights",
        "script": "A: 手を振るんです。\n[300] B: そうなんですね。",
        "audience": "formal polite keigo",
        "keep": "",
        "feedback": "",
        "brief_details": {
            "venue": "Client summit",
            "relationship": "client formal",
            "persona": "volunteer",
            "language_level": "formal polite keigo",
            "protected_facts": ["10分"],
            "comic_target": "lighting sensor",
            "boundaries": "no Kansai stereotype"
        }
    });
    fs::write(&embedded_utset_path, embedded.to_string()).expect("write embedded utset");
    let utset_checked = run_cli_json(&[
        "comedy",
        "check",
        embedded_utset_path.to_str().expect("utset"),
        "--json",
    ]);
    assert_eq!(utset_checked["brief_guard"]["passed"], false);
    assert_eq!(
        utset_checked["brief_guard"]["missing_protected_facts"],
        serde_json::json!(["10分"])
    );

    // 5. Missing --brief file fails cleanly with non-zero exit code.
    let missing_brief = run_cli(&[
        "comedy",
        "check",
        good_script_path.to_str().expect("good path"),
        "--brief",
        dir.join("missing.json").to_str().expect("missing"),
        "--json",
    ]);
    assert!(!missing_brief.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn discover_multimodal_solari_bench_artifacts_and_translate_langpack_work_end_to_end() {
    let dir = temp_test_dir("discover-m2");
    let arts_dir = dir.join("solari");
    let pack_path = dir.join("solari-pack.json");
    let db_path = dir.join("jobs.utdb");
    let out_path = dir.join("out.txt");

    // 1. Run `translator discover bench --seeds 2 --export-artifacts ... --export-pack ... --json`
    let bench = run_cli_json(&[
        "discover",
        "bench",
        "--seeds",
        "2",
        "--export-artifacts",
        arts_dir.to_str().expect("arts"),
        "--export-pack",
        pack_path.to_str().expect("pack"),
        "--json",
    ]);
    assert_eq!(bench["all_passed"], true, "{bench}");
    assert_eq!(bench["iso_tag"], "qas");
    assert_eq!(bench["language_name"], "Solari");
    assert_eq!(bench["negative_control_wrong_links"], 0);
    assert_eq!(bench["negative_controls_passed"], true);
    assert_eq!(bench["induced_pack_valid"], true);
    assert!(bench["visual_cluster_purity"].as_f64().unwrap_or(0.0) >= 0.70);
    assert!(bench["visual_word_boundary_f1"].as_f64().unwrap_or(0.0) >= 0.70);
    assert!(bench["audio_unit_purity"].as_f64().unwrap_or(0.0) >= 0.70);
    assert!(bench["audio_lexicon_purity"].as_f64().unwrap_or(0.0) >= 0.70);
    assert!(bench["text_mdl_affix_f1"].as_f64().unwrap_or(0.0) >= 0.70);
    assert!(
        bench["cross_modal_alignment_precision"]
            .as_f64()
            .unwrap_or(0.0)
            >= 0.70
    );
    let heldout_n = bench["heldout_sentences"].as_u64().unwrap_or(0);
    assert!(heldout_n >= 8);
    assert_eq!(bench["heldout_verified_passed"], heldout_n);

    // Verify --export-pack & all 6 exported artifacts exist and are valid
    assert!(pack_path.is_file());
    let expected_files = [
        "solari-pack.json",
        "solari-corpus.txt",
        "solari-heldout.txt",
        "solari-reference-en.txt",
        "solari-sample.wav",
        "solari-sample.png",
    ];
    for name in expected_files {
        let p = arts_dir.join(name);
        assert!(p.is_file(), "missing artifact {}", p.display());
        assert!(
            fs::metadata(&p).expect("meta").len() > 0,
            "empty artifact {}",
            p.display()
        );
    }

    let heldout_lines: Vec<String> = fs::read_to_string(arts_dir.join("solari-heldout.txt"))
        .expect("read heldout")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let ref_lines: Vec<String> = fs::read_to_string(arts_dir.join("solari-reference-en.txt"))
        .expect("read ref")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(heldout_lines.len(), heldout_n as usize);
    assert_eq!(heldout_lines.len(), ref_lines.len());

    let loaded_pack =
        ut_engine::langpack::load_language_pack_file(&arts_dir.join("solari-pack.json"))
            .expect("load exported pack");
    assert_eq!(loaded_pack.iso_tag, "qas");
    assert!(loaded_pack.lexicon.len() >= 24);
    assert!(!loaded_pack.morphology_rules.is_empty());

    // 2. Standalone CLI modal discoverers on exported artifacts
    let disc_text = run_cli_json(&[
        "discover",
        "text",
        arts_dir.join("solari-corpus.txt").to_str().expect("corpus"),
        "--json",
    ]);
    assert_eq!(disc_text["abstained"], false);
    assert_eq!(disc_text["dominant_script"], "Latin");
    assert!(disc_text["mdl_compression_ratio"].as_f64().unwrap_or(2.0) < 1.0);
    assert!(
        !disc_text["discovered_affixes"]
            .as_array()
            .expect("affixes")
            .is_empty()
    );

    let disc_audio = run_cli_json(&[
        "discover",
        "audio",
        arts_dir.join("solari-sample.wav").to_str().expect("wav"),
        "--json",
    ]);
    assert_eq!(disc_audio["is_speech_like"], true);
    assert_eq!(disc_audio["abstained"], false);
    assert!(!disc_audio["spans"].as_array().expect("spans").is_empty());
    assert!(
        !disc_audio["pseudo_transcript"]
            .as_str()
            .unwrap_or("")
            .is_empty()
    );

    let disc_vis = run_cli_json(&[
        "discover",
        "visual",
        arts_dir.join("solari-sample.png").to_str().expect("png"),
        "--json",
    ]);
    assert_eq!(disc_vis["abstained"], false);
    assert_eq!(disc_vis["format"], "png");
    assert!(disc_vis["glyph_count"].as_u64().unwrap_or(0) > 0);
    assert!(disc_vis["line_count"].as_u64().unwrap_or(0) > 0);
    assert!(disc_vis["word_count"].as_u64().unwrap_or(0) > 0);
    assert!(
        !disc_vis["glyph_transcript"]
            .as_str()
            .unwrap_or("")
            .is_empty()
    );

    // 3. `translator translate` on held-out Solari sentences with `--langpack` & `--backend fake`
    let tx_receipt = run_cli_json(&[
        "translate",
        arts_dir
            .join("solari-heldout.txt")
            .to_str()
            .expect("heldout"),
        "--from",
        "qas",
        "--to",
        "en",
        "--langpack",
        pack_path.to_str().expect("pack"),
        "--backend",
        "fake",
        "--db",
        db_path.to_str().expect("db"),
        "--out",
        out_path.to_str().expect("out"),
        "--receipt",
        "--json",
    ]);
    assert!(
        matches!(
            tx_receipt["status"].as_str(),
            Some("completed" | "completed_with_warnings")
        ),
        "{tx_receipt}"
    );
    assert_eq!(tx_receipt["source_lang"], "qas");
    assert_eq!(tx_receipt["target_lang"], "en");
    assert_eq!(
        tx_receipt["coverage"]["total_segments"],
        serde_json::json!(heldout_n)
    );
    assert_eq!(
        tx_receipt["coverage"]["translated"],
        serde_json::json!(heldout_n)
    );

    let out_lines: Vec<String> = fs::read_to_string(&out_path)
        .expect("read translated")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(out_lines.len(), heldout_lines.len());

    let job_id = tx_receipt["job_id"].as_str().expect("job_id");
    let store = ut_store::UtStore::open(&db_path).expect("open db");
    let persisted_lp = store
        .latest_job_event(job_id, "langpack_v1")
        .expect("load langpack_v1")
        .expect("langpack_v1 present");
    let parsed_lp =
        ut_engine::langpack::LanguagePack::from_json_str(&persisted_lp).expect("valid pack");
    assert_eq!(parsed_lp.iso_tag, "qas");

    // 4. Help output, human-readable outputs, and usage error bounds
    let help = run_cli(&["--help"]);
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).expect("utf8 help");
    for expected in [
        "translator discover text",
        "translator discover audio",
        "translator discover visual",
        "translator discover bench",
    ] {
        assert!(help_text.contains(expected), "help missing '{expected}'");
    }

    let hr_bench = run_cli(&["discover", "bench", "--seeds", "1"]);
    assert!(hr_bench.status.success());
    assert!(String::from_utf8_lossy(&hr_bench.stdout).contains("Discover Solari (qas) Bench"));

    let bad_seeds_zero = run_cli(&["discover", "bench", "--seeds", "0", "--json"]);
    assert_eq!(bad_seeds_zero.status.code(), Some(2));
    let bad_seeds_over = run_cli(&["discover", "bench", "--seeds", "33", "--json"]);
    assert_eq!(bad_seeds_over.status.code(), Some(2));
    let bad_sub = run_cli(&["discover", "unknown-mode", "--json"]);
    assert_eq!(bad_sub.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn vaelor_stress_bench_bank_card_fixtures_decipher_cognates_and_langpack_draft_e2e() {
    let dir = temp_test_dir("vaelor-p2");
    let fixtures_dir = dir.join("fixtures");
    let arts_dir = dir.join("vaelor-arts");
    let cog_pack_path = dir.join("cognate-pack.json");

    // 1. Real bank.png visual discovery
    let bank_png = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("docs")
        .join("eval")
        .join("bank.png");
    let bank_vis = run_cli_json(&[
        "discover",
        "visual",
        bank_png.to_str().expect("bank.png path"),
        "--json",
    ]);
    assert_eq!(bank_vis["abstained"], false, "{bank_vis}");
    assert!(
        bank_vis["glyph_count"].as_u64().unwrap_or(0) >= 30,
        "{bank_vis}"
    );
    assert!(
        bank_vis["word_count"].as_u64().unwrap_or(0) >= 8,
        "{bank_vis}"
    );

    // 2. Generated fixtures pure-sine interview-sample.wav abstains cleanly
    let gen_out = run_cli(&[
        "fixtures",
        "generate",
        fixtures_dir.to_str().expect("fixtures dir"),
    ]);
    assert!(
        gen_out.status.success(),
        "fixtures generate failed: {}",
        String::from_utf8_lossy(&gen_out.stderr)
    );
    let sine_wav = fixtures_dir.join("interview-sample.wav");
    assert!(sine_wav.is_file());
    let sine_aud = run_cli_json(&[
        "discover",
        "audio",
        sine_wav.to_str().expect("sine wav"),
        "--json",
    ]);
    assert_eq!(sine_aud["is_speech_like"], false, "{sine_aud}");
    assert_eq!(sine_aud["abstained"], true, "{sine_aud}");

    // 3. `translator discover stress-bench --seeds 2 --export-artifacts <tmp> --json`
    let stress = run_cli_json(&[
        "discover",
        "stress-bench",
        "--seeds",
        "2",
        "--export-artifacts",
        arts_dir.to_str().expect("arts dir"),
        "--json",
    ]);
    assert_eq!(stress["all_passed"], true, "{stress}");
    assert_eq!(stress["iso_tag"], "qav");
    assert_eq!(stress["cognate_iso_tag"], "qao");
    assert_eq!(stress["visual_rtl_all_detected"], true);
    assert!(stress["visual_abs_skew_deg_min"].as_f64().unwrap_or(0.0) >= 3.0);
    assert_eq!(stress["audio_tonal_all_detected"], true);
    assert!(
        stress["audio_min_tone_inventory_size"]
            .as_u64()
            .unwrap_or(0)
            >= 2
    );
    assert_eq!(stress["cognate_all_shifts_recovered"], true);
    assert_eq!(stress["negative_controls_passed"], true);
    assert_eq!(stress["negative_control_wrong_links"], 0);
    assert_eq!(stress["induced_pack_valid"], true);

    let expected_artifacts = [
        "vaelor-pack.json",
        "vaelor-corpus.txt",
        "vaelor-heldout.txt",
        "vaelor-reference-en.txt",
        "vaelor-sample.wav",
        "vaelor-sample.png",
        "vaelor-unknown-words.txt",
        "old-vaeloric-known.json",
    ];
    for name in expected_artifacts {
        let p = arts_dir.join(name);
        assert!(p.is_file(), "missing artifact {}", p.display());
        assert!(fs::metadata(&p).expect("meta").len() > 0, "empty {name}");
    }

    let vaelor_vis = run_cli_json(&[
        "discover",
        "visual",
        arts_dir.join("vaelor-sample.png").to_str().expect("png"),
        "--json",
    ]);
    assert_eq!(vaelor_vis["abstained"], false, "{vaelor_vis}");
    assert_eq!(vaelor_vis["reading_direction"], "right_to_left");
    assert!(
        vaelor_vis["estimated_skew_deg"]
            .as_f64()
            .unwrap_or(0.0)
            .abs()
            >= 3.0
    );

    let vaelor_aud = run_cli_json(&[
        "discover",
        "audio",
        arts_dir.join("vaelor-sample.wav").to_str().expect("wav"),
        "--json",
    ]);
    assert_eq!(vaelor_aud["is_speech_like"], true, "{vaelor_aud}");
    assert_eq!(vaelor_aud["abstained"], false, "{vaelor_aud}");
    assert_eq!(vaelor_aud["is_tonal_candidate"], true, "{vaelor_aud}");
    assert!(
        vaelor_aud["tone_inventory_size"].as_u64().unwrap_or(0) >= 2,
        "{vaelor_aud}"
    );

    // 4. `translator decipher cognates` on Vaelor + Old Vaeloric and negative random control
    let cog = run_cli_json(&[
        "decipher",
        "cognates",
        arts_dir
            .join("vaelor-unknown-words.txt")
            .to_str()
            .expect("unk"),
        "--known",
        arts_dir
            .join("old-vaeloric-known.json")
            .to_str()
            .expect("known"),
        "--export-pack",
        cog_pack_path.to_str().expect("export pack"),
        "--json",
    ]);
    assert_eq!(cog["abstained"], false, "{cog}");
    let laws = cog["sound_laws"].as_array().expect("sound_laws");
    for (u_seg, k_seg) in [("p", "v"), ("t", "r"), ("k", "x"), ("a", "o")] {
        assert!(
            laws.iter()
                .any(|l| l["unknown_seg"] == u_seg && l["known_seg"] == k_seg),
            "missing shift {u_seg}->{k_seg} in {laws:?}"
        );
    }
    assert!(cog["cognates"].as_array().expect("cognates").len() >= 18);
    assert!(cog_pack_path.is_file());
    let induced_cog_pack =
        ut_engine::langpack::load_language_pack_file(&cog_pack_path).expect("load cognate pack");
    assert!(!induced_cog_pack.lexicon.is_empty());

    // Negative control: unrelated random vocabulary cleanly abstains
    let neg_unk = dir.join("neg-unk.txt");
    let neg_known = dir.join("neg-known.json");
    let mut rng = 0xCAFE_1234_5678_9ABCu64;
    let mut gen_rand_words = |n: usize| -> Vec<String> {
        let cs = [
            'b', 'd', 'g', 'm', 'n', 's', 'f', 'l', 'w', 'z', 'p', 't', 'k',
        ];
        let vs = ['a', 'e', 'i', 'o', 'u'];
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let mut w = String::new();
            for _ in 0..(2 + (i % 2)) {
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                w.push(cs[((rng >> 32) as usize) % cs.len()]);
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                w.push(vs[((rng >> 32) as usize) % vs.len()]);
            }
            out.push(w);
        }
        out
    };
    let unk_rand = gen_rand_words(24);
    let known_rand: Vec<Value> = gen_rand_words(24)
        .into_iter()
        .enumerate()
        .map(|(i, w)| serde_json::json!({"word": w, "gloss": format!("g_{i}")}))
        .collect();
    fs::write(&neg_unk, unk_rand.join("\n")).expect("write neg unk");
    fs::write(
        &neg_known,
        serde_json::to_string_pretty(&known_rand).expect("json"),
    )
    .expect("write neg known");
    let cog_neg = run_cli_json(&[
        "decipher",
        "cognates",
        neg_unk.to_str().expect("neg unk"),
        "--known",
        neg_known.to_str().expect("neg known"),
        "--json",
    ]);
    assert_eq!(cog_neg["abstained"], true, "{cog_neg}");
    assert_eq!(
        cog_neg["cognates"].as_array().expect("cognates").len(),
        0,
        "{cog_neg}"
    );

    // 5. `translator langpack draft <pack.json> <text> --to en --json`
    let heldout_first = fs::read_to_string(arts_dir.join("vaelor-heldout.txt"))
        .expect("read heldout")
        .lines()
        .find(|l| !l.trim().is_empty())
        .expect("non-empty heldout")
        .to_string();
    let draft = run_cli_json(&[
        "langpack",
        "draft",
        arts_dir
            .join("vaelor-pack.json")
            .to_str()
            .expect("vaelor pack"),
        &heldout_first,
        "--to",
        "en",
        "--json",
    ]);
    assert_eq!(draft["iso_tag"], "qav", "{draft}");
    assert_eq!(draft["language_name"], "Vaelor", "{draft}");
    assert_eq!(draft["target_lang"], "en", "{draft}");
    assert_eq!(draft["word_order"], "VSO", "{draft}");
    assert_eq!(draft["target_order"], "SVO", "{draft}");
    assert_eq!(draft["coverage_ratio"], 1.0, "{draft}");
    assert!(!draft["interlinear_gloss"].as_str().unwrap_or("").is_empty());
    let sd = draft["structural_draft"].as_str().unwrap_or("");
    assert!(!sd.is_empty() && !sd.contains("[UNKNOWN:"), "{draft}");
    assert!(
        !draft["translator_notes"]
            .as_array()
            .expect("notes")
            .is_empty()
    );
    assert!(
        draft["unknown_tokens"]
            .as_array()
            .expect("unknown_tokens")
            .is_empty()
    );

    // Unknown token check + readable text mode + help coverage
    let draft_unk = run_cli_json(&[
        "langpack",
        "draft",
        arts_dir
            .join("vaelor-pack.json")
            .to_str()
            .expect("vaelor pack"),
        "zutapenzi palmisa zxqplk",
        "--to",
        "en",
        "--json",
    ]);
    assert!(
        draft_unk["unknown_tokens"]
            .as_array()
            .expect("unk")
            .iter()
            .any(|t| t == "zxqplk"),
        "{draft_unk}"
    );
    assert!(
        draft_unk["structural_draft"]
            .as_str()
            .unwrap_or("")
            .contains("[UNKNOWN:zxqplk]"),
        "{draft_unk}"
    );

    let hr_stress = run_cli(&["discover", "stress-bench", "--seeds", "1"]);
    assert!(hr_stress.status.success());
    assert!(
        String::from_utf8_lossy(&hr_stress.stdout)
            .contains("Discover Vaelor (qav/qao) Stress Bench")
    );

    let hr_draft = run_cli(&[
        "langpack",
        "draft",
        arts_dir
            .join("vaelor-pack.json")
            .to_str()
            .expect("vaelor pack"),
        &heldout_first,
        "--to",
        "en",
    ]);
    assert!(hr_draft.status.success());
    assert!(String::from_utf8_lossy(&hr_draft.stdout).contains("LangPack Draft"));

    let help = run_cli(&["--help"]);
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).expect("utf8 help");
    for expected in [
        "translator langpack draft",
        "translator discover stress-bench",
        "translator decipher cognates",
    ] {
        assert!(help_text.contains(expected), "help missing '{expected}'");
    }

    let bad_stress_seeds = run_cli(&["discover", "stress-bench", "--seeds", "0", "--json"]);
    assert_eq!(bad_stress_seeds.status.code(), Some(2));
    let bad_decipher = run_cli(&["decipher", "cognates", neg_unk.to_str().expect("u")]);
    assert_eq!(bad_decipher.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
}
