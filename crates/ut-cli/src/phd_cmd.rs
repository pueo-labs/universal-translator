use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use ut_audio::{
    MotifCluster, ProsodyReport, Transcript, decode_audio_file, discover_acoustic_motifs,
    extract_prosody,
};
use ut_core::lang_detect::conformal_id::DEFAULT_CONFORMAL_ALPHA;
use ut_core::lang_detect::{
    CodeSwitchSpan, ConformalPrediction, conformal_predict_alpha, detect_romanization,
    segment_code_switches,
};
use ut_core::{
    Identification, SCHEMA_VERSION, SemanticFrame, TemporalComparison, UnderSpecAlert, UtError,
    UtResult, analyze_underspecification, compare_temporal_frames, detect_language,
    extract_semantic_frame, sanitize_terminal_text, validate_formality, validate_lang_code,
};
use ut_engine::langpack::{
    Alignment, Clusivity, Evidentiality, LangPackAudit, LanguagePack, MAX_LANGPACK_INPUT_BYTES,
    MtobContextPacket, ScaffoldToken, TypologyProfile, WordOrder, build_compositional_scaffold,
    extract_lexicon_from_igt, parse_leipzig_igt, retrieve_mtob_context, verify_against_langpack,
};
use ut_engine::live_captions::{SpeechSessionBenchReport, run_speech_session_benchmark};
use ut_engine::morphology_fst::segment_mdl;
use ut_engine::multimodal_discover::{
    DEFAULT_SOLARI_BENCH_SEEDS, DEFAULT_VAELOR_STRESS_SEEDS, MAX_SOLARI_BENCH_SEEDS,
    MAX_VAELOR_STRESS_SEEDS, build_cognate_induced_pack, discover_audio_wav, discover_text_file,
    discover_visual_image, run_solari_multimodal_bench, run_vaelor_stress_bench,
    write_bytes_atomically,
};
use ut_first_contact::{
    AbstentionReason, CcgCategory, CognateDecipherConfig, CognateDecipherReport,
    CompositionalConfig, CompositionalGrammar, CompositionalLearner, CompositionalObservation,
    CompositionalOntology, CompositionalOutcome, DEFAULT_HELDOUT_BUDGET, DEFAULT_HELDOUT_FOLDS,
    DEFAULT_HELDOUT_SEEDS, DEFAULT_ROBUST_SEEDS, GraphAnchor, HARD_MAX_VOCAB, HeldoutBenchConfig,
    KnownCognateEntry, MAX_HELDOUT_BUDGET, MAX_HELDOUT_FOLDS, MAX_HELDOUT_SEEDS, MAX_ROBUST_SEEDS,
    ModifierPosition, OtAlignmentConfig, Phase2BenchReport, Polarity as FcPolarity,
    PolarityPosition, Proposition, RepairContext, RsaConfig, RsaEngine, RsaLexicon, RsaMeaning,
    RsaTurnResult, RsaUtterance, ScriptEntropyProfile, SignGraph, SlotRole, WordOrderTypology,
    align_sign_graphs, analyze_script_profile, discover_cognates_and_sound_laws,
    run_heldout_benchmark, run_phase2_benchmark, run_robust_benchmark,
};
use ut_ooxml::{OoxmlPolicy, extract_segments_stream};
use ut_store::StagedOutput;

use crate::{
    commit_staged_or_cleanup, flag_value, has_flag, parse_collision, positional,
    read_bounded_utf8_file,
};

const MAX_FRAME_INPUT_BYTES: u64 = 1024 * 1024;
const MAX_CORPUS_BYTES: u64 = 4 * 1024 * 1024;
const MAX_AUDIO_FILE_BYTES: u64 = 128 * 1024 * 1024;
const DEFAULT_MTOB_MAX_CHARS: usize = 1_200;
const MAX_MTOB_CHARS_CAP: usize = 65_536;

/// Parse and validate `--alpha <f64>` for conformal language ID.
pub(crate) fn parse_detect_alpha(args: &[String]) -> UtResult<f64> {
    match flag_value(args, "--alpha") {
        None => Ok(DEFAULT_CONFORMAL_ALPHA),
        Some(raw) => {
            let alpha = raw.trim().parse::<f64>().map_err(|_| {
                UtError::Usage("Use a finite number strictly between 0 and 1 for --alpha.".into())
            })?;
            if !alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0 {
                return Err(UtError::Usage(
                    "Use --alpha strictly between 0 and 1 (e.g. 0.10).".into(),
                ));
            }
            Ok(alpha)
        }
    }
}

/// Extract the same bounded UTF-8 text sample used by `detect` for conformal/code-switch analysis.
pub(crate) fn extract_detect_sample_text(
    target: &str,
    report: &Identification,
    inline_or_handoff: Option<&str>,
) -> UtResult<String> {
    if let Some(text) = inline_or_handoff {
        return Ok(text.to_string());
    }
    let path = Path::new(target);
    if !path.exists() {
        return Ok(target.to_string());
    }
    if report.operation == "inspect_only" {
        return Ok(String::new());
    }
    let sym = fs::symlink_metadata(path).map_err(|_| UtError::UnsupportedInput {
        code: "FILE_NOT_FOUND".into(),
        message: format!("Input file does not exist: {}", path.display()),
    })?;
    if sym.file_type().is_symlink() || !sym.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OR_NON_REGULAR".into(),
            message: "Detect input must be a regular non-symlink file".into(),
        });
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "docx" | "pptx" | "xlsx") {
        let (_, segs, _) = extract_segments_stream(fs::File::open(path)?, &OoxmlPolicy::default())?;
        let mut out = String::new();
        for seg in segs {
            out.push_str(&seg.source_plain);
            out.push('\n');
            if out.len() >= 4096 {
                break;
            }
        }
        return Ok(out);
    }
    if target.to_ascii_lowercase().ends_with(".ut-transcript.json") {
        let raw = read_bounded_utf8_file(path, 8 * 1024 * 1024, "Transcript JSON")?;
        let tr: Transcript = serde_json::from_str(&raw)?;
        return Ok(tr
            .units
            .into_iter()
            .map(|u| u.text)
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        bytes.truncate(65_536);
    }
    if bytes.contains(&0) {
        return Ok(String::new());
    }
    let sample = match std::str::from_utf8(&bytes) {
        Ok(s) => s.to_string(),
        Err(err) if err.error_len().is_none() => std::str::from_utf8(&bytes[..err.valid_up_to()])
            .unwrap_or_default()
            .to_string(),
        Err(_) => String::new(),
    };
    Ok(sample)
}

/// Emit `detect` output enriched with additive conformal / code-switch / romanization fields.
pub(crate) fn emit_enriched_detect(
    report: &Identification,
    sample_text: &str,
    want_conformal: bool,
    want_code_switches: bool,
    alpha: f64,
    json_mode: bool,
) -> UtResult<()> {
    let romanization = detect_romanization(sample_text);
    let conformal: Option<ConformalPrediction> =
        want_conformal.then(|| conformal_predict_alpha(sample_text, alpha));
    let code_switches: Option<Vec<CodeSwitchSpan>> =
        want_code_switches.then(|| segment_code_switches(sample_text));

    if json_mode {
        let mut value = serde_json::to_value(report)?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("romanization".into(), serde_json::to_value(romanization)?);
            if let Some(cp) = &conformal {
                obj.insert("conformal_prediction".into(), serde_json::to_value(cp)?);
            }
            if let Some(cs) = &code_switches {
                obj.insert("code_switches".into(), serde_json::to_value(cs)?);
            }
        }
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        println!(
            "lang={} script={} status={:?} pair={}\n{} {}",
            report.detection.lang,
            report.detection.script,
            report.status,
            report.pair_support,
            report.evidence,
            sanitize_terminal_text(&report.action)
        );
        if let Some(rom) = romanization {
            println!("romanization={rom}");
        }
        if let Some(cp) = &conformal {
            println!(
                "conformal(alpha={:.3}): ood={} set={:?} gap={:.3} energy={:.3}",
                cp.alpha, cp.is_ood, cp.prediction_set, cp.nonconformity_gap, cp.open_set_energy
            );
        }
        if let Some(cs) = &code_switches {
            println!("code_switches({}):", cs.len());
            for span in cs {
                println!(
                    "  [{}..{}] {} conf={:.3} tokens={}",
                    span.start, span.end, span.lang, span.confidence, span.token_count
                );
            }
        }
    }
    Ok(())
}

// ============================================================================
// `translator frame analyze`
// ============================================================================

#[derive(Serialize)]
struct FrameAnalyzeOutput {
    schema_version: u32,
    from: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    frame: SemanticFrame,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_frame: Option<SemanticFrame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temporal_comparison: Option<TemporalComparison>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temporal_mismatch: Option<String>,
    underspec_alerts: Vec<UnderSpecAlert>,
}

/// Handle `translator frame ...`.
pub(crate) fn cmd_frame(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if sub != "analyze" {
        return Err(UtError::Usage(
            "frame supports: analyze (--src <text> | --file <path>) [--tgt <text> --from <lang> --to <lang>] [--clusivity] [--evidential] [--honorific] [--json]".into(),
        ));
    }
    cmd_frame_analyze(&args[1..], json_mode)
}

fn cmd_frame_analyze(args: &[String], json_mode: bool) -> UtResult<()> {
    let src_flag = flag_value(args, "--src");
    let file_flag = flag_value(args, "--file");
    let src_text = match (src_flag, file_flag) {
        (Some(_), Some(_)) => {
            return Err(UtError::Usage(
                "Use either --src <text> or --file <path>, not both.".into(),
            ));
        }
        (Some(s), None) => s,
        (None, Some(path)) => {
            read_bounded_utf8_file(Path::new(&path), MAX_FRAME_INPUT_BYTES, "Frame source file")?
        }
        (None, None) => {
            return Err(UtError::Usage(
                "frame analyze requires --src <text> or --file <path>.".into(),
            ));
        }
    };
    if src_text.trim().is_empty() || src_text.contains('\0') {
        return Err(UtError::Usage(
            "frame analyze source text must be non-empty valid text.".into(),
        ));
    }

    let tgt_opt = flag_value(args, "--tgt");
    if tgt_opt.as_ref().is_some_and(|t| t.contains('\0')) {
        return Err(UtError::Usage(
            "frame analyze --tgt cannot contain NUL bytes.".into(),
        ));
    }

    let raw_from = flag_value(args, "--from").unwrap_or_else(|| "en".into());
    validate_lang_code(&raw_from, true)?;
    let from_locale = if raw_from.eq_ignore_ascii_case("auto") {
        let det = detect_language(&src_text);
        if det.lang == "und" {
            "en".into()
        } else {
            det.lang
        }
    } else {
        raw_from
    };

    let to_opt = flag_value(args, "--to");
    if let Some(ref to_loc) = to_opt {
        validate_lang_code(to_loc, false)?;
    }

    let formality = flag_value(args, "--formality");
    if let Some(ref form) = formality {
        validate_formality(form)?;
    }

    let flag_clus = has_flag(args, "--clusivity");
    let flag_evid = has_flag(args, "--evidential");
    let flag_hon = has_flag(args, "--honorific");
    if (flag_clus || flag_evid || flag_hon) && to_opt.is_none() {
        return Err(UtError::Usage(
            "Specify --to <lang> when using --clusivity, --evidential, or --honorific.".into(),
        ));
    }
    let any_explicit_underspec = flag_clus || flag_evid || flag_hon;
    let (check_clus, check_evid, check_hon) = if any_explicit_underspec {
        (flag_clus, flag_evid, flag_hon)
    } else {
        (true, true, false)
    };

    let frame = extract_semantic_frame(&src_text, &from_locale, formality.as_deref());
    let cmp_target_locale = to_opt.as_deref().unwrap_or("en");
    let target_frame = tgt_opt
        .as_deref()
        .map(|t| extract_semantic_frame(t, cmp_target_locale, formality.as_deref()));
    let temporal_comparison = target_frame
        .as_ref()
        .map(|tf| frame.temporal_graph.compare(&tf.temporal_graph));
    let temporal_mismatch = tgt_opt
        .as_deref()
        .and_then(|t| compare_temporal_frames(&src_text, t, &from_locale, cmp_target_locale));
    let underspec_alerts = if let Some(ref to_loc) = to_opt {
        analyze_underspecification(
            &src_text,
            &from_locale,
            to_loc,
            formality.as_deref(),
            check_clus,
            check_evid,
            check_hon,
        )
    } else {
        Vec::new()
    };

    if json_mode {
        let out = FrameAnalyzeOutput {
            schema_version: SCHEMA_VERSION,
            from: from_locale,
            to: to_opt,
            frame,
            target_frame,
            temporal_comparison,
            temporal_mismatch,
            underspec_alerts,
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "SemanticFrame [{}]: polarity={:?} modality={:?} clusivity={:?} evidentiality={:?} honorific={:?} temporal_edges={} bounds={}",
            frame.locale,
            frame.polarity,
            frame.modality,
            frame.clusivity,
            frame.evidentiality,
            frame.honorific_register,
            frame.temporal_graph.edges.len(),
            frame.temporal_graph.bounds.len()
        );
        if let Some(cmp) = &temporal_comparison {
            println!("  temporal_comparison={cmp:?}");
        }
        if let Some(msg) = &temporal_mismatch {
            println!("  temporal_mismatch: {}", sanitize_terminal_text(msg));
        }
        for alert in &underspec_alerts {
            println!(
                "  [{}] {}",
                alert.code.as_str(),
                sanitize_terminal_text(&alert.message)
            );
        }
    }
    Ok(())
}

// ============================================================================
// `translator langpack`
// ============================================================================

#[derive(Serialize)]
struct LangpackIngestOutput {
    schema_version: u32,
    ok: bool,
    output_path: PathBuf,
    iso_tag: String,
    name: String,
    examples_count: usize,
    lexicon_entries: usize,
}

fn refuse_symlink_or_same_output(input: &Path, output: &Path) -> UtResult<()> {
    if output == input {
        return Err(UtError::SecurityRefusal {
            code: "SAME_PATH".into(),
            message: "Output path must be distinct from the input file.".into(),
        });
    }
    if fs::symlink_metadata(output).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OUTPUT".into(),
            message: "Refusing to write output through a symlink.".into(),
        });
    }
    if output.try_exists()? && fs::canonicalize(output)? == fs::canonicalize(input)? {
        return Err(UtError::SecurityRefusal {
            code: "SAME_PATH".into(),
            message: "Output path must be distinct from the input file.".into(),
        });
    }
    Ok(())
}

/// Handle `translator langpack ...`.
pub(crate) fn cmd_langpack(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "ingest-igt" => cmd_langpack_ingest_igt(&args[1..], json_mode),
        "retrieve" => cmd_langpack_retrieve(&args[1..], json_mode),
        "verify" => cmd_langpack_verify(&args[1..], json_mode),
        "draft" => cmd_langpack_draft(&args[1..], json_mode),
        other => Err(UtError::Usage(format!(
            "unknown langpack subcommand '{other}' (expected ingest-igt|retrieve|verify|draft)"
        ))),
    }
}

fn cmd_langpack_ingest_igt(args: &[String], json_mode: bool) -> UtResult<()> {
    let input_str = positional(args, 0).ok_or_else(|| {
        UtError::Usage(
            "langpack ingest-igt requires <file.txt> --iso <tag> --name <name> --out <pack.json>"
                .into(),
        )
    })?;
    let iso = flag_value(args, "--iso")
        .ok_or_else(|| UtError::Usage("langpack ingest-igt requires --iso <tag>".into()))?;
    validate_lang_code(&iso, false)?;
    let name = flag_value(args, "--name")
        .ok_or_else(|| UtError::Usage("langpack ingest-igt requires --name <name>".into()))?;
    if name.trim().is_empty() {
        return Err(UtError::Usage("langpack --name cannot be empty.".into()));
    }
    let out_str = flag_value(args, "--out")
        .ok_or_else(|| UtError::Usage("langpack ingest-igt requires --out <pack.json>".into()))?;
    let to_tag = match flag_value(args, "--to") {
        Some(t) => {
            validate_lang_code(&t, false)?;
            Some(t)
        }
        None => None,
    };
    let collision = parse_collision(args)?;
    let input_path = Path::new(&input_str);
    let out_path = PathBuf::from(&out_str);
    let raw = read_bounded_utf8_file(input_path, MAX_LANGPACK_INPUT_BYTES as u64, "IGT file")?;
    refuse_symlink_or_same_output(input_path, &out_path)?;
    let examples = parse_leipzig_igt(&raw)?;
    if examples.is_empty() {
        return Err(UtError::Usage(
            "IGT input contained no 4-line Leipzig IGT blocks.".into(),
        ));
    }

    let source_id: String = input_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.chars().take(128).collect::<String>())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "igt-ingest".into());
    let lexicon = extract_lexicon_from_igt(&examples, &source_id);

    let pack = LanguagePack {
        schema_version: 1,
        iso_tag: iso,
        target_iso_tag: to_tag,
        name,
        typology: TypologyProfile {
            word_order: WordOrder::Other("unspecified".into()),
            alignment: Alignment::NominativeAccusative,
            evidentiality: Evidentiality::None,
            clusivity: Clusivity::None,
            notes: vec![format!(
                "Ingested from Leipzig IGT ({} examples)",
                examples.len()
            )],
        },
        morphology_rules: Vec::new(),
        lexicon,
        parallel_examples: examples,
    };
    let encoded = pack.to_json_pretty()?;
    let staged = StagedOutput::write_bytes(&out_path, &ut_core::JobId::new(), &encoded)?;
    let committed = commit_staged_or_cleanup(&staged, &out_path, collision)?;

    if json_mode {
        let out = LangpackIngestOutput {
            schema_version: SCHEMA_VERSION,
            ok: true,
            output_path: committed,
            iso_tag: pack.iso_tag,
            name: pack.name,
            examples_count: pack.parallel_examples.len(),
            lexicon_entries: pack.lexicon.len(),
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "Ingested {} IGT example(s) and {} lexicon entry(s) for {} ({}) -> {}",
            pack.parallel_examples.len(),
            pack.lexicon.len(),
            sanitize_terminal_text(&pack.name),
            pack.iso_tag,
            committed.display()
        );
    }
    Ok(())
}

fn load_bounded_langpack(path: &str) -> UtResult<LanguagePack> {
    let raw = read_bounded_utf8_file(
        Path::new(path),
        MAX_LANGPACK_INPUT_BYTES as u64,
        "LanguagePack JSON",
    )?;
    LanguagePack::from_json_str(&raw)
}

fn cmd_langpack_retrieve(args: &[String], json_mode: bool) -> UtResult<()> {
    let pack_path = positional(args, 0).ok_or_else(|| {
        UtError::Usage("langpack retrieve requires <pack.json> --text <str>".into())
    })?;
    let text = flag_value(args, "--text")
        .ok_or_else(|| UtError::Usage("langpack retrieve requires --text <str>".into()))?;
    let max_chars = match flag_value(args, "--max-chars") {
        Some(raw) => {
            let n = raw.trim().parse::<usize>().map_err(|_| {
                UtError::Usage("Use a non-negative integer for --max-chars.".into())
            })?;
            if n > MAX_MTOB_CHARS_CAP {
                return Err(UtError::Usage(format!(
                    "--max-chars cannot exceed {MAX_MTOB_CHARS_CAP}."
                )));
            }
            n
        }
        None => DEFAULT_MTOB_MAX_CHARS,
    };

    let pack = load_bounded_langpack(&pack_path)?;
    let packet: MtobContextPacket = retrieve_mtob_context(&pack, &text, max_chars)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&packet)?);
    } else {
        println!(
            "MTOB Retrieve [{} / {}]: coverage={:.1}% chars={}/{} unknown={:?}",
            sanitize_terminal_text(&packet.language_name),
            packet.iso_tag,
            packet.coverage_ratio * 100.0,
            packet.total_chars,
            max_chars,
            packet.unknown_tokens
        );
        for note in &packet.translator_notes {
            println!("  {}", sanitize_terminal_text(note));
        }
    }
    Ok(())
}

fn cmd_langpack_verify(args: &[String], json_mode: bool) -> UtResult<()> {
    let pack_path = positional(args, 0).ok_or_else(|| {
        UtError::Usage("langpack verify requires <pack.json> --src <str> --tgt <str>".into())
    })?;
    let src = flag_value(args, "--src")
        .ok_or_else(|| UtError::Usage("langpack verify requires --src <str>".into()))?;
    let tgt = flag_value(args, "--tgt")
        .ok_or_else(|| UtError::Usage("langpack verify requires --tgt <str>".into()))?;

    let pack = load_bounded_langpack(&pack_path)?;
    let audit: LangPackAudit = verify_against_langpack(&pack, &src, &tgt)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&audit)?);
    } else {
        println!(
            "MTOB Verify [{:?}]: passed={} stem_cov={:.1}% gloss_cov={:.1}% paradigm_ok={} abstain_rec={}",
            audit.direction,
            audit.passed,
            audit.source_stem_coverage * 100.0,
            audit.glossed_lexicon_coverage * 100.0,
            audit.paradigm_consistent,
            audit.abstention_recommended
        );
        if !audit.unknown_stems.is_empty() {
            println!("  unknown_stems: {:?}", audit.unknown_stems);
        }
        if !audit.missing_glosses.is_empty() {
            println!("  missing_glosses: {:?}", audit.missing_glosses);
        }
        if !audit.paradigm_violations.is_empty() {
            println!("  paradigm_violations: {:?}", audit.paradigm_violations);
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct LangpackDraftOutput {
    schema_version: u32,
    iso_tag: String,
    language_name: String,
    target_lang: String,
    word_order: String,
    target_order: String,
    interlinear_gloss: String,
    structural_draft: String,
    coverage_ratio: f64,
    unknown_tokens: Vec<String>,
    translator_notes: Vec<String>,
    tokens: Vec<ScaffoldToken>,
}

fn cmd_langpack_draft(args: &[String], json_mode: bool) -> UtResult<()> {
    let pack_path = positional(args, 0).ok_or_else(|| {
        UtError::Usage("langpack draft requires <pack.json> <text> [--to <lang>] [--json]".into())
    })?;
    let text = positional(args, 1)
        .or_else(|| flag_value(args, "--text"))
        .ok_or_else(|| {
            UtError::Usage(
                "langpack draft requires <pack.json> <text> [--to <lang>] [--json]".into(),
            )
        })?;
    if positional(args, 2).is_some() {
        return Err(UtError::Usage(
            "langpack draft accepts <pack.json> <text> [--to <lang>] [--json]".into(),
        ));
    }
    if text.trim().is_empty() || text.contains('\0') {
        return Err(UtError::Usage(
            "langpack draft <text> must be non-empty valid UTF-8 text.".into(),
        ));
    }

    let pack = load_bounded_langpack(&pack_path)?;
    let target_lang = match flag_value(args, "--to") {
        Some(t) => {
            validate_lang_code(&t, false)?;
            t
        }
        None => pack
            .target_iso_tag
            .clone()
            .unwrap_or_else(|| "en".to_string()),
    };

    let packet = retrieve_mtob_context(&pack, &text, 4096)?;
    let scaffold = build_compositional_scaffold(&pack, &packet.token_analyses, &target_lang);

    let out = LangpackDraftOutput {
        schema_version: SCHEMA_VERSION,
        iso_tag: packet.iso_tag,
        language_name: packet.language_name,
        target_lang,
        word_order: scaffold.source_order,
        target_order: scaffold.target_order,
        interlinear_gloss: scaffold.interlinear_gloss,
        structural_draft: scaffold.structural_draft,
        coverage_ratio: packet.coverage_ratio,
        unknown_tokens: packet.unknown_tokens,
        translator_notes: packet.translator_notes,
        tokens: scaffold.tokens,
    };

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "LangPack Draft [{} / {} -> {} ({} -> {})]: cov={:.1}%",
            sanitize_terminal_text(&out.language_name),
            out.iso_tag,
            out.target_lang,
            out.word_order,
            out.target_order,
            out.coverage_ratio * 100.0
        );
        println!(
            "  IGT:   {}",
            sanitize_terminal_text(&out.interlinear_gloss)
        );
        println!("  Draft: {}", sanitize_terminal_text(&out.structural_draft));
        if !out.unknown_tokens.is_empty() {
            println!("  Unknown: {:?}", out.unknown_tokens);
        }
    }
    Ok(())
}

// ============================================================================
// `translator morphology segment`
// ============================================================================

/// Handle `translator morphology ...`.
pub(crate) fn cmd_morphology(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if sub != "segment" {
        return Err(UtError::Usage(
            "morphology supports: segment <file.txt> [--iters <n>] [--json]".into(),
        ));
    }
    cmd_morphology_segment(&args[1..], json_mode)
}

fn cmd_morphology_segment(args: &[String], json_mode: bool) -> UtResult<()> {
    let file = positional(args, 0).ok_or_else(|| {
        UtError::Usage("morphology segment requires <file.txt> [--iters <n>] [--json]".into())
    })?;
    let iters = match flag_value(args, "--iters") {
        Some(raw) => {
            let n = raw.trim().parse::<usize>().map_err(|_| {
                UtError::Usage("Use a positive integer for --iters (1..=64).".into())
            })?;
            if !(1..=64).contains(&n) {
                return Err(UtError::Usage(
                    "Use an integer from 1 to 64 with --iters.".into(),
                ));
            }
            n
        }
        None => 16,
    };

    let raw = read_bounded_utf8_file(Path::new(&file), MAX_CORPUS_BYTES, "Morphology corpus file")?;
    if raw.contains('\0') {
        return Err(UtError::Usage(
            "Morphology corpus file cannot contain NUL bytes.".into(),
        ));
    }
    let lines: Vec<&str> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Err(UtError::Usage("Morphology corpus file is empty.".into()));
    }

    let seg = segment_mdl(&lines, iters);
    if seg.words.is_empty() {
        return Err(UtError::Usage(
            "Morphology corpus file contained no valid word tokens.".into(),
        ));
    }

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&seg)?);
    } else {
        println!(
            "MDL Segmentation: {} words | {} morphs | baseline={:.1} bits -> segmented={:.1} bits (ratio={:.3}, iters={})",
            seg.words.len(),
            seg.lexicon.len(),
            seg.baseline_dl_bits,
            seg.segmented_dl_bits,
            seg.compression_ratio,
            seg.iterations_run
        );
        for aff in &seg.discovered_affixes {
            println!(
                "  affix {:?} '{}' (types={}, occs={})",
                aff.kind,
                sanitize_terminal_text(&aff.morph),
                aff.support_types,
                aff.total_occurrences
            );
        }
        for (word, entry) in &seg.words {
            println!(
                "  {} (x{}) -> {}",
                sanitize_terminal_text(word),
                entry.count,
                sanitize_terminal_text(&entry.morphemes.join(" + "))
            );
        }
    }
    Ok(())
}

// ============================================================================
// `translator first-contact ccg-bench | rsa-demo | decipher`
// ============================================================================

#[derive(Serialize)]
struct CcgWorldBenchResult {
    word_order: String,
    target_grammar: String,
    turns_used: usize,
    target_word_order_posterior: f64,
    first_eig_bits: f64,
    heldout_parse_ok: bool,
    heldout_compose_ok: bool,
}

#[derive(Serialize)]
struct CcgIsomorphismCheck {
    single_obs_abstained: bool,
    single_obs_eq_classes: usize,
    single_obs_reason: Option<AbstentionReason>,
    sov_isomorphism_detected: bool,
    sov_competing_interpretations: Vec<String>,
    ambiguous_interpret_abstained: bool,
}

#[derive(Serialize)]
struct CcgBenchOutput {
    schema_version: u32,
    structural_grammars_checked: usize,
    all_grammars_derive_s: bool,
    combinators_ok: bool,
    worlds: Vec<CcgWorldBenchResult>,
    isomorphism_check: CcgIsomorphismCheck,
    all_passed: bool,
}

struct SealedCcgWorld {
    grammar: CompositionalGrammar,
    agents: BTreeMap<String, String>,
    actions: BTreeMap<String, String>,
    themes: BTreeMap<String, String>,
    modifiers: BTreeMap<String, String>,
    neg_tok: String,
}

impl SealedCcgWorld {
    fn new(grammar: CompositionalGrammar, ontology: &CompositionalOntology, seed: u64) -> Self {
        let mut pool: Vec<String> = (1..=40).map(|i| format!("TOK_{i:02}")).collect();
        let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        for i in (1..pool.len()).rev() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            let j = ((s >> 32) as usize) % (i + 1);
            pool.swap(i, j);
        }
        let mut it = pool.into_iter();
        let mut take_map = |keys: &[String]| -> BTreeMap<String, String> {
            keys.iter()
                .map(|k| (k.clone(), it.next().unwrap_or_else(|| format!("FALL_{k}"))))
                .collect()
        };
        Self {
            grammar,
            agents: take_map(&ontology.agents),
            actions: take_map(&ontology.actions),
            themes: take_map(&ontology.themes),
            modifiers: take_map(&ontology.modifiers),
            neg_tok: it.next().unwrap_or_else(|| "NEG".into()),
        }
    }

    fn render(&self, prop: &Proposition) -> Vec<String> {
        self.grammar
            .slot_sequence(prop.modifier.is_some(), prop.polarity)
            .into_iter()
            .filter_map(|slot| match slot {
                SlotRole::Agent => self.agents.get(&prop.agent).cloned(),
                SlotRole::Action => self.actions.get(&prop.action).cloned(),
                SlotRole::Theme => self.themes.get(&prop.theme).cloned(),
                SlotRole::Modifier => prop
                    .modifier
                    .as_ref()
                    .and_then(|m| self.modifiers.get(m).cloned()),
                SlotRole::PolarityNeg => Some(self.neg_tok.clone()),
            })
            .collect()
    }
}

fn ccg_sample_ontology() -> CompositionalOntology {
    CompositionalOntology {
        agents: vec!["alice".into(), "bob".into(), "carol".into()],
        actions: vec!["give".into(), "take".into(), "push".into()],
        themes: vec!["cup".into(), "cube".into(), "key".into()],
        modifiers: vec!["red".into(), "big".into(), "cold".into()],
    }
}

/// Handle `translator first-contact ccg-bench [--json]`.
pub(crate) fn cmd_first_contact_ccg_bench(_args: &[String], json_mode: bool) -> UtResult<()> {
    let ont = ccg_sample_ontology();
    let x_over_y = CcgCategory::fwd(CcgCategory::S, CcgCategory::Np);
    let y_over_z = CcgCategory::fwd(CcgCategory::Np, CcgCategory::S);
    let y_back_z = CcgCategory::bwd(CcgCategory::Np, CcgCategory::S);
    let x_back_y = CcgCategory::bwd(CcgCategory::S, CcgCategory::Np);
    let combinators_ok = x_over_y.compose_forward(&y_over_z)
        == Some(CcgCategory::fwd(CcgCategory::S, CcgCategory::S))
        && x_back_y.compose_backward(&y_back_z)
            == Some(CcgCategory::bwd(CcgCategory::S, CcgCategory::S));

    let all_grammars = CompositionalGrammar::all_structural_grammars();
    let probe_pos = Proposition {
        agent: "alice".into(),
        action: "give".into(),
        theme: "cup".into(),
        modifier: Some("red".into()),
        polarity: FcPolarity::Affirmative,
    };
    let probe_neg = Proposition {
        polarity: FcPolarity::Negative,
        ..probe_pos.clone()
    };
    let mut all_grammars_derive_s = true;
    for &g in &all_grammars {
        let world = SealedCcgWorld::new(g, &ont, 77);
        for p in [&probe_pos, &probe_neg] {
            let toks = world.render(p);
            let ok = g
                .build_ccg_derivation(&toks, p)
                .is_some_and(|d| d.category == CcgCategory::S && d.span == (0, toks.len()));
            if !ok {
                all_grammars_derive_s = false;
            }
        }
    }

    let target_worlds = [
        CompositionalGrammar {
            word_order: WordOrderTypology::Svo,
            modifier_pos: ModifierPosition::PreTheme,
            polarity_pos: PolarityPosition::PreVerbal,
        },
        CompositionalGrammar {
            word_order: WordOrderTypology::Sov,
            modifier_pos: ModifierPosition::PostTheme,
            polarity_pos: PolarityPosition::ClauseInitial,
        },
        CompositionalGrammar {
            word_order: WordOrderTypology::Vso,
            modifier_pos: ModifierPosition::PostAction,
            polarity_pos: PolarityPosition::PostVerbal,
        },
        CompositionalGrammar {
            word_order: WordOrderTypology::Vos,
            modifier_pos: ModifierPosition::PreTheme,
            polarity_pos: PolarityPosition::ClauseFinal,
        },
    ];

    let held_out = Proposition {
        agent: "carol".into(),
        action: "push".into(),
        theme: "key".into(),
        modifier: Some("cold".into()),
        polarity: FcPolarity::Negative,
    };

    let mut world_results = Vec::with_capacity(target_worlds.len());
    for (idx, &grammar) in target_worlds.iter().enumerate() {
        let world = SealedCcgWorld::new(grammar, &ont, 100 + idx as u64);
        let mut learner = CompositionalLearner::new(ont.clone(), CompositionalConfig::default());
        let candidates: Vec<Proposition> = learner
            .enumerate_candidate_propositions()
            .into_iter()
            .filter(|p| *p != held_out)
            .collect();

        let mut first_eig_bits = 0.0;
        let turns = 14usize;
        for turn in 0..turns {
            let Some(proposal) = learner.propose_next_query(&candidates) else {
                break;
            };
            if turn == 0 {
                first_eig_bits = proposal.expected_information_gain;
            }
            let prop = proposal.proposition;
            let toks = world.render(&prop);
            learner.observe(CompositionalObservation {
                event_id: (turn + 1) as u64,
                tokens: toks,
                candidate_propositions: vec![prop],
                accepted: true,
                replaces_event_id: None,
            });
        }

        let belief = learner.belief_state();
        let target_wo_post = belief
            .word_order_posteriors
            .get(&grammar.word_order)
            .copied()
            .unwrap_or(0.0);
        let held_toks = world.render(&held_out);
        let heldout_parse_ok = matches!(
            learner.interpret(&held_toks),
            CompositionalOutcome::ConfidentParse {
                ref proposition,
                posterior,
                ref derivation,
            } if *proposition == held_out && posterior > 0.85 && derivation.category == CcgCategory::S
        );
        let heldout_compose_ok = matches!(
            learner.compose(&held_out),
            CompositionalOutcome::ConfidentCompose { ref tokens, .. } if *tokens == held_toks
        );

        world_results.push(CcgWorldBenchResult {
            word_order: grammar.word_order.label().to_string(),
            target_grammar: grammar.description(),
            turns_used: turns,
            target_word_order_posterior: target_wo_post,
            first_eig_bits,
            heldout_parse_ok,
            heldout_compose_ok,
        });
    }

    // Formal EquivalenceClass isomorphism check:
    // 1. Single-observation symmetry across competing word orders
    let mut single_learner = CompositionalLearner::new(ont.clone(), CompositionalConfig::default());
    single_learner.observe(CompositionalObservation {
        event_id: 1,
        tokens: vec!["T1".into(), "T2".into(), "T3".into(), "T4".into()],
        candidate_propositions: vec![probe_pos],
        accepted: true,
        replaces_event_id: None,
    });
    let single_belief = single_learner.belief_state();
    let single_obs_abstained = !single_belief.equivalence_classes.is_empty();
    let single_obs_reason = single_belief.equivalence_classes.first().map(|c| c.reason);
    let ambiguous_interpret_abstained = matches!(
        single_learner.interpret(&["T2".into(), "T1".into(), "T3".into(), "T4".into()]),
        CompositionalOutcome::Abstain { .. }
    );

    // 2. SOV PostTheme vs PreAction observational isomorphism ([S, O, M, V])
    let sov_post_theme = CompositionalGrammar {
        word_order: WordOrderTypology::Sov,
        modifier_pos: ModifierPosition::PostTheme,
        polarity_pos: PolarityPosition::ClauseInitial,
    };
    let sov_pre_action = CompositionalGrammar {
        word_order: WordOrderTypology::Sov,
        modifier_pos: ModifierPosition::PreAction,
        polarity_pos: PolarityPosition::ClauseInitial,
    };
    let sov_world = SealedCcgWorld::new(sov_post_theme, &ont, 999);
    let mut sov_learner = CompositionalLearner::new(ont, CompositionalConfig::default());
    for (eid, prop) in [
        Proposition {
            agent: "alice".into(),
            action: "give".into(),
            theme: "cup".into(),
            modifier: Some("red".into()),
            polarity: FcPolarity::Affirmative,
        },
        Proposition {
            agent: "bob".into(),
            action: "take".into(),
            theme: "cube".into(),
            modifier: Some("big".into()),
            polarity: FcPolarity::Negative,
        },
        Proposition {
            agent: "alice".into(),
            action: "take".into(),
            theme: "cup".into(),
            modifier: Some("big".into()),
            polarity: FcPolarity::Negative,
        },
    ]
    .into_iter()
    .enumerate()
    {
        sov_learner.observe(CompositionalObservation {
            event_id: eid as u64 + 1,
            tokens: sov_world.render(&prop),
            candidate_propositions: vec![prop],
            accepted: true,
            replaces_event_id: None,
        });
    }
    let sov_belief = sov_learner.belief_state();
    let sov_competing = sov_belief
        .equivalence_classes
        .first()
        .map(|eq| eq.competing_interpretations.clone())
        .unwrap_or_default();
    let sov_isomorphism_detected = sov_competing.contains(&sov_post_theme.description())
        && sov_competing.contains(&sov_pre_action.description());

    let all_worlds_ok = world_results.iter().all(|w| {
        w.target_word_order_posterior > 0.90 && w.heldout_parse_ok && w.heldout_compose_ok
    });
    let all_passed = combinators_ok
        && all_grammars_derive_s
        && all_worlds_ok
        && single_obs_abstained
        && ambiguous_interpret_abstained
        && sov_isomorphism_detected;

    let out = CcgBenchOutput {
        schema_version: SCHEMA_VERSION,
        structural_grammars_checked: all_grammars.len(),
        all_grammars_derive_s,
        combinators_ok,
        worlds: world_results,
        isomorphism_check: CcgIsomorphismCheck {
            single_obs_abstained,
            single_obs_eq_classes: single_belief.equivalence_classes.len(),
            single_obs_reason,
            sov_isomorphism_detected,
            sov_competing_interpretations: sov_competing,
            ambiguous_interpret_abstained,
        },
        all_passed,
    };

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "First Contact CCG Bench: passed={} ({} grammars -> S={}, combinators={})",
            out.all_passed,
            out.structural_grammars_checked,
            out.all_grammars_derive_s,
            out.combinators_ok
        );
        for w in &out.worlds {
            println!(
                "  world {}: post={:.3} eig0={:.2} bits parse_ok={} compose_ok={}",
                w.target_grammar,
                w.target_word_order_posterior,
                w.first_eig_bits,
                w.heldout_parse_ok,
                w.heldout_compose_ok
            );
        }
        println!(
            "  isomorphism: single_obs_abstained={} sov_iso={} competing={:?}",
            out.isomorphism_check.single_obs_abstained,
            out.isomorphism_check.sov_isomorphism_detected,
            out.isomorphism_check.sov_competing_interpretations
        );
    }
    Ok(())
}

#[derive(Serialize)]
struct RsaDemoOutput {
    schema_version: u32,
    scalar_implicature: RsaTurnResult,
    repair_turn1_ambiguous: RsaTurnResult,
    repair_turn2_resolved: RsaTurnResult,
    lexicon_mutated: bool,
}

fn rsa_meaning(id: &str, slots: &[(&str, &str)]) -> RsaMeaning {
    RsaMeaning {
        id: id.into(),
        description: id.into(),
        slots: slots
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
    }
}

/// Handle `translator first-contact rsa-demo [--json]`.
pub(crate) fn cmd_first_contact_rsa_demo(_args: &[String], json_mode: bool) -> UtResult<()> {
    // 1. Scalar implicature ("some" -> some_not_all)
    let scalar_meanings = vec![
        rsa_meaning("some_not_all", &[("qty", "partial")]),
        rsa_meaning("all", &[("qty", "total")]),
    ];
    let scalar_utts = vec![
        RsaUtterance::neutral("some", vec!["some".into()], 0.0),
        RsaUtterance::neutral("all", vec!["all".into()], 0.0),
    ];
    let mut scalar_lex = RsaLexicon::new();
    scalar_lex.insert("some", "some_not_all", 1.0);
    scalar_lex.insert("some", "all", 1.0);
    scalar_lex.insert("all", "all", 1.0);
    let scalar_engine = RsaEngine::new(
        scalar_meanings,
        scalar_utts.clone(),
        scalar_lex,
        RsaConfig::default(),
    );
    let scalar_implicature = scalar_engine.infer_pragmatic(&scalar_utts[0], None);

    // 2. Contrastive pragmatic repair without mutating the lexicon
    let repair_meanings = vec![
        rsa_meaning("give_stone", &[("action", "give"), ("object", "stone")]),
        rsa_meaning("give_cup", &[("action", "give"), ("object", "cup")]),
    ];
    let utt_neutral = RsaUtterance::neutral("ka", vec!["ka".into()], 0.0);
    let utt_emph = RsaUtterance::emphasized("ka", vec!["ka".into()], 0.0, 2.4, Some(0));
    let mut repair_lex = RsaLexicon::new();
    repair_lex.insert("ka", "give_stone", 1.0);
    repair_lex.insert("ka", "give_cup", 1.0);
    let initial_entries = repair_lex.entry_count();
    let mut repair_engine = RsaEngine::new(
        repair_meanings,
        vec![utt_neutral.clone()],
        repair_lex,
        RsaConfig::default(),
    );

    let repair_turn1_ambiguous = repair_engine.update_pragmatic_belief(&utt_neutral, None);
    let repair_ctx = RepairContext {
        previous_utterance_id: "ka".into(),
        attempted_meaning_id: "give_stone".into(),
        task_failed: true,
        focused_slot: Some("object".into()),
    };
    let repair_turn2_resolved = repair_engine.update_pragmatic_belief(&utt_emph, Some(&repair_ctx));
    let lexicon_mutated = repair_engine.lexicon().entry_count() != initial_entries
        || scalar_implicature.lexicon_entries_before != scalar_implicature.lexicon_entries_after;

    let out = RsaDemoOutput {
        schema_version: SCHEMA_VERSION,
        scalar_implicature,
        repair_turn1_ambiguous,
        repair_turn2_resolved,
        lexicon_mutated,
    };

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "First Contact RSA Demo (lexicon_mutated={}):",
            out.lexicon_mutated
        );
        println!(
            "  scalar 'some': L0(some_not_all)={:.3} -> RSA outcome={:?}",
            out.scalar_implicature
                .literal_listener
                .get("some_not_all")
                .copied()
                .unwrap_or(0.0),
            out.scalar_implicature.outcome
        );
        println!(
            "  repair turn 1 ('ka' neutral): outcome={:?}",
            out.repair_turn1_ambiguous.outcome
        );
        println!(
            "  repair turn 2 ('ka' <focus>): detected={} target={:?} outcome={:?}",
            out.repair_turn2_resolved.repair_detected,
            out.repair_turn2_resolved.contrastive_target_id,
            out.repair_turn2_resolved.outcome
        );
    }
    Ok(())
}

#[derive(Serialize)]
struct AlignmentSummary {
    anchor_count: usize,
    global_abstained: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    abstention_reason: Option<AbstentionReason>,
    normalized_structural_stress: f64,
    anchor_mismatch_stress: f64,
    mean_top1_confidence: f64,
    mean_top1_margin: f64,
    committed_non_anchor_count: usize,
    heldout_accuracy: f64,
    equivalence_class_count: usize,
}

#[derive(Serialize)]
struct OtShuffleControlSummary {
    vocab_size: usize,
    valid_alignment: AlignmentSummary,
    shuffled_anchor_control: AlignmentSummary,
}

#[derive(Serialize)]
struct DecipherOutput {
    schema_version: u32,
    profile: ScriptEntropyProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    shuffled_corpus_profile: Option<ScriptEntropyProfile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ot_shuffle_control: Option<OtShuffleControlSummary>,
}

fn summarize_alignment(
    report: &ut_first_contact::GraphAlignmentReport,
    anchor_count: usize,
    true_map: &BTreeMap<String, String>,
) -> AlignmentSummary {
    let heldout: Vec<_> = report.mappings.iter().filter(|m| !m.is_anchor).collect();
    let committed_non_anchor_count = heldout.iter().filter(|m| m.best_target.is_some()).count();
    let heldout_correct = heldout
        .iter()
        .filter(|m| m.best_target.as_ref() == true_map.get(&m.source_label))
        .count();
    let heldout_accuracy = if heldout.is_empty() {
        0.0
    } else {
        heldout_correct as f64 / heldout.len() as f64
    };
    AlignmentSummary {
        anchor_count,
        global_abstained: report.global_abstained,
        abstention_reason: report.abstention_reason,
        normalized_structural_stress: report.normalized_structural_stress,
        anchor_mismatch_stress: report.anchor_mismatch_stress,
        mean_top1_confidence: report.mean_top1_confidence,
        mean_top1_margin: report.mean_top1_margin,
        committed_non_anchor_count,
        heldout_accuracy,
        equivalence_class_count: report.equivalence_classes.len(),
    }
}

fn run_shuffled_corpus_profile(sequences: &[Vec<String>]) -> ScriptEntropyProfile {
    let mut flat: Vec<String> = sequences.iter().flat_map(|s| s.iter().cloned()).collect();
    let mut rng = 0x517C_C1B7_2722_0A95u64 ^ (flat.len() as u64);
    for i in (1..flat.len()).rev() {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        let j = ((rng >> 32) as usize) % (i + 1);
        flat.swap(i, j);
    }
    let mut pos = 0usize;
    let mut shuf_seqs = Vec::with_capacity(sequences.len());
    for seq in sequences {
        shuf_seqs.push(flat[pos..pos + seq.len()].to_vec());
        pos += seq.len();
    }
    let shuf_refs: Vec<&[String]> = shuf_seqs.iter().map(Vec::as_slice).collect();
    analyze_script_profile(&shuf_refs)
}

fn run_ot_shuffle_control(sequences: &[Vec<String>]) -> UtResult<Option<OtShuffleControlSummary>> {
    let seq_refs: Vec<&[String]> = sequences.iter().map(Vec::as_slice).collect();
    let cand_graph = SignGraph::from_corpus(&seq_refs, 2)?;
    let n = cand_graph.labels.len();
    if n < 4 {
        return Ok(None);
    }

    let opaque_map: BTreeMap<String, String> = cand_graph
        .labels
        .iter()
        .enumerate()
        .map(|(i, lbl)| (lbl.clone(), format!("OPAQUE_{i:02}")))
        .collect();
    let true_map: BTreeMap<String, String> = opaque_map
        .iter()
        .map(|(orig, opq)| (opq.clone(), orig.clone()))
        .collect();

    let unk_sequences: Vec<Vec<String>> = sequences
        .iter()
        .map(|seq| {
            seq.iter()
                .map(|tok| opaque_map.get(tok).cloned().unwrap_or_else(|| tok.clone()))
                .collect()
        })
        .collect();
    let unk_refs: Vec<&[String]> = unk_sequences.iter().map(Vec::as_slice).collect();
    let unk_graph = SignGraph::from_corpus(&unk_refs, 2)?;

    let k = (n / 3).clamp(2, 4);
    let anchor_indices: Vec<usize> = (0..k).map(|i| (i * n) / k).collect();
    let valid_anchors: Vec<GraphAnchor> = anchor_indices
        .iter()
        .map(|&idx| GraphAnchor {
            source_label: format!("OPAQUE_{idx:02}"),
            target_label: cand_graph.labels[idx].clone(),
            confidence: 1.0,
        })
        .collect();

    // Pick a non-identity cyclic shift across the full vocabulary maximizing structural mismatch.
    let mut best_shift = 1usize;
    let mut best_mismatch = -1.0f64;
    for shift in 1..n {
        let mut mismatch = 0.0f64;
        for &ia in &anchor_indices {
            let ja = (ia + shift) % n;
            for &ib in &anchor_indices {
                let jb = (ib + shift) % n;
                let ds = cand_graph.transition_matrix[ia][ib];
                let dt = cand_graph.transition_matrix[ja][jb];
                mismatch += (ds - dt).abs();
            }
        }
        if mismatch > best_mismatch {
            best_mismatch = mismatch;
            best_shift = shift;
        }
    }
    let shuffled_anchors: Vec<GraphAnchor> = anchor_indices
        .iter()
        .map(|&idx| GraphAnchor {
            source_label: format!("OPAQUE_{idx:02}"),
            target_label: cand_graph.labels[(idx + best_shift) % n].clone(),
            confidence: 1.0,
        })
        .collect();

    let cfg = OtAlignmentConfig::default();
    let valid_rep = align_sign_graphs(&unk_graph, &cand_graph, &valid_anchors, &cfg)?;
    let shuf_rep = align_sign_graphs(&unk_graph, &cand_graph, &shuffled_anchors, &cfg)?;

    Ok(Some(OtShuffleControlSummary {
        vocab_size: n,
        valid_alignment: summarize_alignment(&valid_rep, valid_anchors.len(), &true_map),
        shuffled_anchor_control: summarize_alignment(&shuf_rep, shuffled_anchors.len(), &true_map),
    }))
}

/// Handle `translator first-contact decipher <corpus.txt> [--shuffle-control] [--json]`.
pub(crate) fn cmd_first_contact_decipher(args: &[String], json_mode: bool) -> UtResult<()> {
    let file = positional(args, 0).ok_or_else(|| {
        UtError::Usage(
            "first-contact decipher requires <corpus.txt> [--shuffle-control] [--json]".into(),
        )
    })?;
    let raw = read_bounded_utf8_file(Path::new(&file), MAX_CORPUS_BYTES, "Decipher corpus file")?;
    if raw.contains('\0') {
        return Err(UtError::Usage(
            "Decipher corpus file cannot contain NUL bytes.".into(),
        ));
    }

    let sequences: Vec<Vec<String>> = raw
        .lines()
        .map(|line| line.split_whitespace().map(ToOwned::to_owned).collect())
        .filter(|seq: &Vec<String>| !seq.is_empty())
        .collect();
    if sequences.is_empty() {
        return Err(UtError::Usage(
            "Decipher corpus file contained no sign tokens.".into(),
        ));
    }

    let seq_refs: Vec<&[String]> = sequences.iter().map(Vec::as_slice).collect();
    let profile = analyze_script_profile(&seq_refs);

    let shuffle_control = has_flag(args, "--shuffle-control");
    let shuffled_corpus_profile = shuffle_control.then(|| run_shuffled_corpus_profile(&sequences));
    let ot_shuffle_control = if shuffle_control && profile.vocab_size >= 4 {
        run_ot_shuffle_control(&sequences)?
    } else {
        None
    };

    let out = DecipherOutput {
        schema_version: SCHEMA_VERSION,
        profile,
        shuffled_corpus_profile,
        ot_shuffle_control,
    };

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "Decipher Profile: regime={:?} tokens={} seqs={} vocab={} H1={:.3} H2|1={:.3} excess_MI={:.3} ZM_alpha={:.3} R2={:.3}",
            out.profile.regime,
            out.profile.total_tokens,
            out.profile.sequence_count,
            out.profile.vocab_size,
            out.profile.unigram_entropy_bits,
            out.profile.conditional_bigram_entropy_bits,
            out.profile.excess_bigram_mi_bits,
            out.profile.zipf_mandelbrot_alpha,
            out.profile.zipf_mandelbrot_r2,
        );
        if let Some(shuf) = &out.shuffled_corpus_profile {
            println!(
                "  shuffled_corpus: regime={:?} excess_MI={:.3}",
                shuf.regime, shuf.excess_bigram_mi_bits
            );
        }
        if let Some(ot) = &out.ot_shuffle_control {
            println!(
                "  ot_valid: abstained={} stress={:.3} heldout_acc={:.1}% | ot_shuffled: abstained={} anchor_stress={:.3} committed={}",
                ot.valid_alignment.global_abstained,
                ot.valid_alignment.normalized_structural_stress,
                ot.valid_alignment.heldout_accuracy * 100.0,
                ot.shuffled_anchor_control.global_abstained,
                ot.shuffled_anchor_control.anchor_mismatch_stress,
                ot.shuffled_anchor_control.committed_non_anchor_count,
            );
        }
    }
    Ok(())
}

// ============================================================================
// `translator audio prosody | motifs`
// ============================================================================

#[derive(Serialize)]
struct AudioProsodyOutput {
    schema_version: u32,
    decoder_used: String,
    #[serde(flatten)]
    report: ProsodyReport,
}

#[derive(Serialize)]
struct AudioMotifsOutput {
    schema_version: u32,
    decoder_used: String,
    sample_rate: u32,
    duration_ms: u64,
    cluster_count: usize,
    clusters: Vec<MotifCluster>,
}

fn check_regular_audio_file(path: &Path, max_bytes: u64, label: &str) -> UtResult<PathBuf> {
    let sym = fs::symlink_metadata(path).map_err(|_| UtError::UnsupportedInput {
        code: "FILE_NOT_FOUND".into(),
        message: format!("{label} does not exist: {}", path.display()),
    })?;
    if sym.file_type().is_symlink() || !sym.is_file() {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OR_NON_REGULAR".into(),
            message: format!("{label} must be a regular non-symlink file"),
        });
    }
    if sym.len() > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("{label} exceeded {max_bytes}-byte safety limit"),
        });
    }
    fs::canonicalize(path).map_err(UtError::from)
}

/// Handle `translator audio ...`.
pub(crate) fn cmd_audio(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "prosody" | "motifs" => {
            let sub_args = &args[1..];
            let file = positional(sub_args, 0).ok_or_else(|| {
                UtError::Usage(format!(
                    "audio {sub} requires <file.wav> [--allow-ffmpeg] [--json]"
                ))
            })?;
            let canonical =
                check_regular_audio_file(Path::new(&file), MAX_AUDIO_FILE_BYTES, "Audio file")?;
            let decoded = decode_audio_file(&canonical, has_flag(sub_args, "--allow-ffmpeg"))?;
            if decoded.samples_mono_f32.is_empty() {
                return Err(UtError::UnsupportedInput {
                    code: "EMPTY_AUDIO".into(),
                    message: "Audio file contains no audio samples.".into(),
                });
            }

            if sub == "prosody" {
                let report = extract_prosody(&decoded.samples_mono_f32, decoded.sample_rate);
                if json_mode {
                    let out = AudioProsodyOutput {
                        schema_version: SCHEMA_VERSION,
                        decoder_used: decoded.decoder_used,
                        report,
                    };
                    println!("{}", serde_json::to_string_pretty(&out)?);
                } else {
                    println!(
                        "Audio Prosody [{}]: {} ms @ {} Hz | syllables={} focus={} pauses={} rising_q={} excursion={:+.2} st",
                        decoded.decoder_used,
                        report.duration_ms,
                        report.sample_rate,
                        report.syllable_nuclei.len(),
                        report.focus_peaks.len(),
                        report.pauses.len(),
                        report.is_rising_question,
                        report.final_pitch_excursion_semitones,
                    );
                    if !report.inline_markup.is_empty() {
                        println!(
                            "  markup: {}",
                            sanitize_terminal_text(&report.inline_markup)
                        );
                    }
                }
            } else {
                let clusters =
                    discover_acoustic_motifs(&decoded.samples_mono_f32, decoded.sample_rate);
                let cluster_count = clusters.len();
                if json_mode {
                    let out = AudioMotifsOutput {
                        schema_version: SCHEMA_VERSION,
                        decoder_used: decoded.decoder_used,
                        sample_rate: decoded.sample_rate,
                        duration_ms: decoded.duration_ms,
                        cluster_count,
                        clusters,
                    };
                    println!("{}", serde_json::to_string_pretty(&out)?);
                } else {
                    println!(
                        "Audio Motifs [{}]: {} ms @ {} Hz | {} cluster(s)",
                        decoded.decoder_used,
                        decoded.duration_ms,
                        decoded.sample_rate,
                        cluster_count
                    );
                    for c in &clusters {
                        println!(
                            "  {} ({} instances, mean_dur={} ms, intra_dist={:.3}, conf={:.3})",
                            sanitize_terminal_text(&c.cluster_id),
                            c.instances.len(),
                            c.mean_duration_ms,
                            c.mean_intra_distance,
                            c.confidence
                        );
                    }
                }
            }
            Ok(())
        }
        "session-bench" => {
            let sub_args = &args[1..];
            if positional(sub_args, 0).is_some() {
                return Err(UtError::Usage(
                    "audio session-bench takes no positional arguments; use `translator audio session-bench [--json]`."
                        .into(),
                ));
            }
            let report: SpeechSessionBenchReport = run_speech_session_benchmark()?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Audio Session Bench: all_passed={} | en->de='{}' | de->en='{}' | suppressed_echo={} barge_in={} post_stop_spoken={}/{}/{}",
                    report.all_passed,
                    sanitize_terminal_text(&report.en_to_de.translated_text),
                    sanitize_terminal_text(&report.de_to_en.translated_text),
                    report.suppressed_echo_count,
                    report.barge_in_count,
                    report.stop_on_cancel_post_stop_spoken,
                    report.stop_on_device_loss_post_stop_spoken,
                    report.stop_on_close_post_stop_spoken,
                );
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown audio subcommand '{other}' (expected prosody|motifs|session-bench)"
        ))),
    }
}

#[derive(Serialize)]
struct Phase2BenchOutput {
    schema_version: u32,
    #[serde(flatten)]
    report: Phase2BenchReport,
}

/// Handle `translator first-contact phase2-bench [--json]`.
pub(crate) fn cmd_first_contact_phase2_bench(_args: &[String], json_mode: bool) -> UtResult<()> {
    let report = run_phase2_benchmark();
    if json_mode {
        let out = Phase2BenchOutput {
            schema_version: SCHEMA_VERSION,
            report,
        };
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{}", report.summary());
    }
    Ok(())
}

#[cfg(test)]
mod phase2_tests {
    use super::*;

    #[test]
    fn phase2_bench_command_runs_cleanly_in_json_and_text_modes() {
        cmd_first_contact_phase2_bench(&[], true).expect("phase2-bench --json");
        cmd_first_contact_phase2_bench(&[], false).expect("phase2-bench text");
        let report = run_phase2_benchmark();
        assert!(report.all_passed);
        assert!(report.glyph_and_tone_invariance.passed);
        assert!(report.seventh_rule_h_other_abstention.passed);
        assert!(report.skip_non_evidence.passed);
        assert!(report.save_reopen_and_retraction.passed);
        assert!(report.two_partner_control.passed);
    }
}

fn parse_bounded_robust_seeds(raw: &str) -> UtResult<usize> {
    let parsed = raw.trim().parse::<usize>().map_err(|_| {
        UtError::Usage(format!(
            "Use an integer between 1 and {MAX_ROBUST_SEEDS} for --seeds (got '{raw}')."
        ))
    })?;
    if parsed == 0 || parsed > MAX_ROBUST_SEEDS {
        return Err(UtError::Usage(format!(
            "Use --seeds between 1 and {MAX_ROBUST_SEEDS} (got {parsed})."
        )));
    }
    Ok(parsed)
}

fn parse_robust_bench_seeds(args: &[String]) -> UtResult<usize> {
    let mut seeds: Option<usize> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--json" {
            i += 1;
            continue;
        }
        if arg == "--seeds" {
            let Some(val) = args.get(i + 1) else {
                return Err(UtError::Usage(format!(
                    "first-contact robust-bench requires a value after --seeds (1..={MAX_ROBUST_SEEDS})."
                )));
            };
            seeds = Some(parse_bounded_robust_seeds(val)?);
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--seeds=") {
            seeds = Some(parse_bounded_robust_seeds(val)?);
            i += 1;
            continue;
        }
        return Err(UtError::Usage(format!(
            "unknown first-contact robust-bench option '{arg}' (expected [--seeds 1..={MAX_ROBUST_SEEDS}] [--json])"
        )));
    }
    Ok(seeds.unwrap_or(DEFAULT_ROBUST_SEEDS))
}

/// Handle `translator first-contact robust-bench [--seeds <n>] [--json]`.
pub fn cmd_first_contact_robust_bench(args: &[String], json_mode: bool) -> UtResult<()> {
    let seeds = parse_robust_bench_seeds(args)?;
    let report = run_robust_benchmark(seeds)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", report.summary());
    }
    Ok(())
}

fn parse_bounded_usize(raw: &str, flag: &str, min: usize, max: usize) -> UtResult<usize> {
    let parsed = raw.trim().parse::<usize>().map_err(|_| {
        UtError::Usage(format!(
            "Use an integer between {min} and {max} for {flag} (got '{raw}')."
        ))
    })?;
    if parsed < min || parsed > max {
        return Err(UtError::Usage(format!(
            "Use {flag} between {min} and {max} (got {parsed})."
        )));
    }
    Ok(parsed)
}

fn parse_heldout_bench_config(args: &[String]) -> UtResult<HeldoutBenchConfig> {
    let mut cfg = HeldoutBenchConfig {
        seeds: DEFAULT_HELDOUT_SEEDS,
        interaction_budget: DEFAULT_HELDOUT_BUDGET,
        folds: DEFAULT_HELDOUT_FOLDS,
    };
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--json" {
            i += 1;
            continue;
        }
        if arg == "--seeds" {
            let Some(val) = args.get(i + 1) else {
                return Err(UtError::Usage(format!(
                    "first-contact heldout-bench requires a value after --seeds (1..={MAX_HELDOUT_SEEDS})."
                )));
            };
            cfg.seeds = parse_bounded_usize(val, "--seeds", 1, MAX_HELDOUT_SEEDS)?;
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--seeds=") {
            cfg.seeds = parse_bounded_usize(val, "--seeds", 1, MAX_HELDOUT_SEEDS)?;
            i += 1;
            continue;
        }
        if arg == "--budget" {
            let Some(val) = args.get(i + 1) else {
                return Err(UtError::Usage(format!(
                    "first-contact heldout-bench requires a value after --budget (1..={MAX_HELDOUT_BUDGET})."
                )));
            };
            cfg.interaction_budget = parse_bounded_usize(val, "--budget", 1, MAX_HELDOUT_BUDGET)?;
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--budget=") {
            cfg.interaction_budget = parse_bounded_usize(val, "--budget", 1, MAX_HELDOUT_BUDGET)?;
            i += 1;
            continue;
        }
        if arg == "--folds" {
            let Some(val) = args.get(i + 1) else {
                return Err(UtError::Usage(format!(
                    "first-contact heldout-bench requires a value after --folds (2..={MAX_HELDOUT_FOLDS})."
                )));
            };
            cfg.folds = parse_bounded_usize(val, "--folds", 2, MAX_HELDOUT_FOLDS)?;
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--folds=") {
            cfg.folds = parse_bounded_usize(val, "--folds", 2, MAX_HELDOUT_FOLDS)?;
            i += 1;
            continue;
        }
        return Err(UtError::Usage(format!(
            "unknown first-contact heldout-bench option '{arg}' (expected [--seeds 1..={MAX_HELDOUT_SEEDS}] [--budget 1..={MAX_HELDOUT_BUDGET}] [--folds 2..={MAX_HELDOUT_FOLDS}] [--json])"
        )));
    }
    cfg.validate()?;
    Ok(cfg)
}

/// Handle `translator first-contact heldout-bench [--seeds <n>] [--budget <n>] [--folds <n>] [--json]`.
pub fn cmd_first_contact_heldout_bench(args: &[String], json_mode: bool) -> UtResult<()> {
    let cfg = parse_heldout_bench_config(args)?;
    let report = run_heldout_benchmark(cfg)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", report.summary());
    }
    Ok(())
}

#[cfg(test)]
mod robust_tests {
    use super::*;

    #[test]
    fn robust_bench_command_parses_bounds_and_runs_json_and_text_modes() {
        cmd_first_contact_robust_bench(&["--seeds".into(), "4".into()], true)
            .expect("robust-bench --seeds 4 --json");
        cmd_first_contact_robust_bench(&["--seeds=4".into()], false)
            .expect("robust-bench --seeds=4 text");
        assert!(cmd_first_contact_robust_bench(&["--seeds".into(), "0".into()], true).is_err());
        assert!(
            cmd_first_contact_robust_bench(
                &["--seeds".into(), (MAX_ROBUST_SEEDS + 1).to_string()],
                true,
            )
            .is_err()
        );
        assert!(cmd_first_contact_robust_bench(&["--seeds".into()], true).is_err());
        assert!(cmd_first_contact_robust_bench(&["--bad-flag".into()], true).is_err());
    }

    #[test]
    fn heldout_bench_command_parses_bounds_and_runs_json_and_text_modes() {
        cmd_first_contact_heldout_bench(
            &[
                "--seeds".into(),
                "8".into(),
                "--budget".into(),
                "6".into(),
                "--folds".into(),
                "4".into(),
            ],
            true,
        )
        .expect("heldout-bench json");
        cmd_first_contact_heldout_bench(
            &["--seeds=8".into(), "--budget=6".into(), "--folds=4".into()],
            false,
        )
        .expect("heldout-bench text");
        assert!(cmd_first_contact_heldout_bench(&["--seeds".into(), "0".into()], true).is_err());
        assert!(cmd_first_contact_heldout_bench(&["--budget".into(), "0".into()], true).is_err());
        assert!(cmd_first_contact_heldout_bench(&["--folds".into(), "1".into()], true).is_err());
        assert!(cmd_first_contact_heldout_bench(&["--seeds".into()], true).is_err());
        assert!(cmd_first_contact_heldout_bench(&["--budget".into()], true).is_err());
        assert!(cmd_first_contact_heldout_bench(&["--folds".into()], true).is_err());
        assert!(cmd_first_contact_heldout_bench(&["--bad".into()], true).is_err());
    }
}

// ============================================================================
// `translator discover text | audio | visual | bench`
// ============================================================================

fn parse_single_discover_file(args: &[String], usage_msg: &str) -> UtResult<PathBuf> {
    let mut file: Option<String> = None;
    for arg in args {
        if arg == "--json" {
            continue;
        }
        if arg.starts_with("--") {
            return Err(UtError::Usage(format!(
                "unknown discover option '{arg}' ({usage_msg})"
            )));
        }
        if file.is_some() {
            return Err(UtError::Usage(format!(
                "unexpected extra positional argument '{arg}' ({usage_msg})"
            )));
        }
        file = Some(arg.clone());
    }
    file.map(PathBuf::from)
        .ok_or_else(|| UtError::Usage(usage_msg.to_string()))
}

fn parse_bounded_bench_seeds(raw: &str, max_seeds: usize, label: &str) -> UtResult<usize> {
    let parsed = raw.trim().parse::<usize>().map_err(|_| {
        UtError::Usage(format!(
            "Use an integer between 1 and {max_seeds} for --seeds in {label} (got '{raw}')."
        ))
    })?;
    if parsed == 0 || parsed > max_seeds {
        return Err(UtError::Usage(format!(
            "Use --seeds between 1 and {max_seeds} in {label} (got {parsed})."
        )));
    }
    Ok(parsed)
}

struct DiscoverBenchOpts {
    seeds: usize,
    export_pack: Option<PathBuf>,
    export_artifacts: Option<PathBuf>,
}

fn parse_discover_bench_opts(
    args: &[String],
    default_seeds: usize,
    max_seeds: usize,
    allow_export_pack: bool,
    sub_name: &str,
) -> UtResult<DiscoverBenchOpts> {
    let mut seeds = default_seeds;
    let mut export_pack: Option<PathBuf> = None;
    let mut export_artifacts: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--json" {
            i += 1;
            continue;
        }
        if arg == "--seeds" {
            let Some(val) = args.get(i + 1) else {
                return Err(UtError::Usage(format!(
                    "discover {sub_name} requires a value after --seeds (1..={max_seeds})."
                )));
            };
            seeds = parse_bounded_bench_seeds(val, max_seeds, sub_name)?;
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--seeds=") {
            seeds = parse_bounded_bench_seeds(val, max_seeds, sub_name)?;
            i += 1;
            continue;
        }
        if allow_export_pack && arg == "--export-pack" {
            let Some(val) = args.get(i + 1) else {
                return Err(UtError::Usage(
                    "discover bench requires a file path after --export-pack.".into(),
                ));
            };
            export_pack = Some(PathBuf::from(val));
            i += 2;
            continue;
        }
        if allow_export_pack && let Some(val) = arg.strip_prefix("--export-pack=") {
            export_pack = Some(PathBuf::from(val));
            i += 1;
            continue;
        }
        if arg == "--export-artifacts" {
            let Some(val) = args.get(i + 1) else {
                return Err(UtError::Usage(format!(
                    "discover {sub_name} requires a directory path after --export-artifacts."
                )));
            };
            export_artifacts = Some(PathBuf::from(val));
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--export-artifacts=") {
            export_artifacts = Some(PathBuf::from(val));
            i += 1;
            continue;
        }
        return Err(UtError::Usage(format!(
            "unknown discover {sub_name} option '{arg}'"
        )));
    }
    Ok(DiscoverBenchOpts {
        seeds,
        export_pack,
        export_artifacts,
    })
}

/// Handle `translator discover text|audio|visual|bench|stress-bench ...`.
pub(crate) fn cmd_discover(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "text" => {
            let path = parse_single_discover_file(
                &args[1..],
                "discover text requires <file.txt> [--json]",
            )?;
            let report = discover_text_file(&path)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Discover Text: script={} tokens={} vocab={} H1={:.3} H2|1={:.3} zipf={:.3} regime={:?} mdl_ratio={:.3} type={} abstained={}",
                    sanitize_terminal_text(&report.dominant_script),
                    report.token_count,
                    report.vocab_size,
                    report.unigram_entropy_bits,
                    report.conditional_bigram_entropy_bits,
                    report.zipf_slope,
                    report.script_regime,
                    report.mdl_compression_ratio,
                    sanitize_terminal_text(&report.typological_sketch.morphological_type),
                    report.abstained
                );
                if !report.discovered_affixes.is_empty() {
                    let aff_list: Vec<String> = report
                        .discovered_affixes
                        .iter()
                        .take(12)
                        .map(|a| format!("{:?}:{}", a.kind, sanitize_terminal_text(&a.morph)))
                        .collect();
                    println!("  affixes: {}", aff_list.join(", "));
                }
                for d in &report.diagnostics {
                    println!("  diagnostic: {}", sanitize_terminal_text(d));
                }
            }
            Ok(())
        }
        "audio" => {
            let path = parse_single_discover_file(
                &args[1..],
                "discover audio requires <file.wav> [--json]",
            )?;
            let report = discover_audio_wav(&path)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Discover Audio [{}]: {} ms @ {} Hz | speech_like={} abstained={} clusters={} tones={} tonal={} voiced={:.1}% silhouette={:.3} spans={} words={}",
                    sanitize_terminal_text(&report.decoder_used),
                    report.duration_ms,
                    report.sample_rate,
                    report.is_speech_like,
                    report.abstained,
                    report.cluster_count,
                    report.tone_inventory_size,
                    report.is_tonal_candidate,
                    report.voiced_ratio * 100.0,
                    report.mean_silhouette,
                    report.spans.len(),
                    report.discovered_words.len()
                );
                if !report.pseudo_transcript.is_empty() {
                    println!(
                        "  pseudo_transcript: {}",
                        sanitize_terminal_text(&report.pseudo_transcript)
                    );
                }
                if let Some(reason) = &report.abstention_reason {
                    println!("  abstention_reason: {}", sanitize_terminal_text(reason));
                }
            }
            Ok(())
        }
        "visual" => {
            let path = parse_single_discover_file(
                &args[1..],
                "discover visual requires <file.png|pgm|json> [--json]",
            )?;
            let report = discover_visual_image(&path)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Discover Visual [{} {}x{}]: dir={:?} skew={:+.2}deg bin={} class={:?} lines={} words={} glyphs={} clusters={} H1={:.3} H2|1={:.3} zipf={:.3} abstained={}",
                    report.format,
                    report.width,
                    report.height,
                    report.reading_direction,
                    report.estimated_skew_deg,
                    sanitize_terminal_text(&report.binarization_mode),
                    report.script_class,
                    report.line_count,
                    report.word_count,
                    report.glyph_count,
                    report.unique_cluster_count,
                    report.unigram_entropy_bits,
                    report.conditional_bigram_entropy_bits,
                    report.zipf_slope,
                    report.abstained
                );
                if let Some(reason) = &report.abstention_reason {
                    println!("  abstention_reason: {}", sanitize_terminal_text(reason));
                }
            }
            Ok(())
        }
        "bench" => {
            let opts = parse_discover_bench_opts(
                &args[1..],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )?;
            let report = run_solari_multimodal_bench(
                opts.seeds,
                opts.export_pack.as_deref(),
                opts.export_artifacts.as_deref(),
            )?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Discover Solari ({}) Bench [seeds={}]: all_passed={} | vis_purity={:.3} word_f1={:.3} aud_unit={:.3} aud_lex={:.3} mdl_f1={:.3} cm_prec={:.3} neg_wrong={} pack_ok={} heldout={}/{}",
                    report.iso_tag,
                    report.seeds_run,
                    report.all_passed,
                    report.visual_cluster_purity,
                    report.visual_word_boundary_f1,
                    report.audio_unit_purity,
                    report.audio_lexicon_purity,
                    report.text_mdl_affix_f1,
                    report.cross_modal_alignment_precision,
                    report.negative_control_wrong_links,
                    report.induced_pack_valid,
                    report.heldout_verified_passed,
                    report.heldout_sentences
                );
            }
            Ok(())
        }
        "stress-bench" => {
            let opts = parse_discover_bench_opts(
                &args[1..],
                DEFAULT_VAELOR_STRESS_SEEDS,
                MAX_VAELOR_STRESS_SEEDS,
                false,
                "stress-bench",
            )?;
            let report = run_vaelor_stress_bench(opts.seeds, opts.export_artifacts.as_deref())?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "Discover Vaelor ({}/{}) Stress Bench [seeds={}]: all_passed={} | vis_rtl={} skew_min={:.2}deg vis_purity={:.3} word_f1={:.3} tonal={} tones>={} aud_unit={:.3} aud_lex={:.3} cog_laws={} cog_acc={:.3} heldout_cog={:.3} mdl_f1={:.3} neg_wrong={} svo_draft={}/{} heldout={}/{}",
                    report.iso_tag,
                    report.cognate_iso_tag,
                    report.seeds_run,
                    report.all_passed,
                    report.visual_rtl_all_detected,
                    report.visual_abs_skew_deg_min,
                    report.visual_cluster_purity,
                    report.visual_word_boundary_f1,
                    report.audio_tonal_all_detected,
                    report.audio_min_tone_inventory_size,
                    report.audio_unit_purity,
                    report.audio_lexicon_purity,
                    report.cognate_all_shifts_recovered,
                    report.cognate_accuracy,
                    report.cognate_heldout_accuracy,
                    report.text_mdl_affix_f1,
                    report.negative_control_wrong_links,
                    report.heldout_scaffold_svo_ok,
                    report.heldout_sentences,
                    report.heldout_verified_passed,
                    report.heldout_sentences
                );
            }
            Ok(())
        }
        other => Err(UtError::Usage(format!(
            "unknown discover subcommand '{other}' (expected text|audio|visual|bench|stress-bench)"
        ))),
    }
}

#[derive(Serialize)]
struct DecipherCognatesOutput {
    schema_version: u32,
    unknown_count: usize,
    known_count: usize,
    #[serde(flatten)]
    report: CognateDecipherReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    exported_pack_path: Option<String>,
}

fn parse_decipher_cognate_tokens(raw: &str) -> UtResult<Vec<String>> {
    if raw.contains('\0') {
        return Err(UtError::Usage(
            "Unknown words file cannot contain NUL bytes.".into(),
        ));
    }
    let mut tokens = Vec::new();
    for tok in raw.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | ';' | ':' | '!' | '?' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | '/'
            )
        });
        if cleaned.is_empty() {
            continue;
        }
        tokens.push(cleaned.to_string());
        if tokens.len() > HARD_MAX_VOCAB {
            return Err(UtError::Usage(format!(
                "Unknown words input exceeds HARD_MAX_VOCAB ({HARD_MAX_VOCAB}) token limit."
            )));
        }
    }
    if tokens.is_empty() {
        return Err(UtError::Usage(
            "Unknown words file contained no valid word tokens.".into(),
        ));
    }
    Ok(tokens)
}

/// Handle `translator decipher cognates <unknown_words.txt> --known <known_lexicon.json> [--export-pack <pack.json>] [--json]`.
pub(crate) fn cmd_decipher(args: &[String], json_mode: bool) -> UtResult<()> {
    let sub = args.first().map(String::as_str).unwrap_or("");
    if sub != "cognates" {
        return Err(UtError::Usage(format!(
            "unknown decipher subcommand '{sub}' (expected cognates)"
        )));
    }
    let sub_args = &args[1..];
    let unknown_str = positional(sub_args, 0).ok_or_else(|| {
        UtError::Usage(
            "decipher cognates requires <unknown_words.txt> --known <known_lexicon.json> [--export-pack <pack.json>] [--json]".into(),
        )
    })?;
    if positional(sub_args, 1).is_some() {
        return Err(UtError::Usage(
            "decipher cognates accepts a single <unknown_words.txt> positional argument.".into(),
        ));
    }
    let known_str = flag_value(sub_args, "--known").ok_or_else(|| {
        UtError::Usage("decipher cognates requires --known <known_lexicon.json>".into())
    })?;
    let export_pack = flag_value(sub_args, "--export-pack").map(PathBuf::from);

    // Reject unknown flags cleanly while allowing --known, --export-pack, --json.
    let mut i = 0;
    while i < sub_args.len() {
        let a = &sub_args[i];
        if a == "--" {
            break;
        }
        if a == "--json" {
            i += 1;
            continue;
        }
        if matches!(a.as_str(), "--known" | "--export-pack") {
            i += 2;
            continue;
        }
        if a.starts_with("--known=") || a.starts_with("--export-pack=") {
            i += 1;
            continue;
        }
        if a.starts_with("--") {
            return Err(UtError::Usage(format!(
                "unknown decipher cognates flag '{a}'"
            )));
        }
        i += 1;
    }

    let unknown_path = Path::new(&unknown_str);
    let known_path = Path::new(&known_str);
    let unknown_raw = read_bounded_utf8_file(unknown_path, MAX_CORPUS_BYTES, "Unknown words file")?;
    let known_raw = read_bounded_utf8_file(
        known_path,
        MAX_LANGPACK_INPUT_BYTES as u64,
        "Known lexicon JSON",
    )?;
    if known_raw.contains('\0') {
        return Err(UtError::Usage(
            "Known lexicon JSON cannot contain NUL bytes.".into(),
        ));
    }

    let unknown_words = parse_decipher_cognate_tokens(&unknown_raw)?;
    let known_entries: Vec<KnownCognateEntry> = serde_json::from_str(&known_raw)?;
    if known_entries.len() > HARD_MAX_VOCAB {
        return Err(UtError::Usage(format!(
            "Known lexicon exceeds HARD_MAX_VOCAB ({HARD_MAX_VOCAB}) entry limit."
        )));
    }

    if let Some(ref pack_out) = export_pack {
        refuse_symlink_or_same_output(unknown_path, pack_out)?;
        refuse_symlink_or_same_output(known_path, pack_out)?;
    }

    let report = discover_cognates_and_sound_laws(
        &unknown_words,
        &known_entries,
        &CognateDecipherConfig::default(),
    )?;

    let exported_pack_path = if let Some(pack_out) = export_pack {
        let pack = build_cognate_induced_pack(&report.cognates, &report.sound_laws);
        let encoded = pack.to_json_pretty()?;
        let committed = write_bytes_atomically(&pack_out, &encoded)?;
        Some(committed.display().to_string())
    } else {
        None
    };

    let out = DecipherCognatesOutput {
        schema_version: SCHEMA_VERSION,
        unknown_count: unknown_words.len(),
        known_count: known_entries.len(),
        report,
        exported_pack_path,
    };

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!(
            "Decipher Cognates [unknown={} known={}]: abstained={} laws={} cognates={} precision={:.3} null_p95={:.3}",
            out.unknown_count,
            out.known_count,
            out.report.abstained,
            out.report.sound_laws.len(),
            out.report.cognates.len(),
            out.report.precision_estimate,
            out.report.null_p95_similarity
        );
        if let Some(ref reason) = out.report.abstention_reason {
            println!("  abstention_reason: {}", sanitize_terminal_text(reason));
        }
        for law in out.report.sound_laws.iter().take(12) {
            println!(
                "  law {} -> {} ({}, support={}, pmi={:.2}, post={:.2})",
                sanitize_terminal_text(&law.unknown_seg),
                sanitize_terminal_text(&law.known_seg),
                law.context,
                law.support_count,
                law.pmi_score,
                law.posterior_prob
            );
        }
        if let Some(ref p) = out.exported_pack_path {
            println!("  exported_pack: {p}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod discover_tests {
    use super::*;

    #[test]
    fn discover_bench_option_parsing_enforces_seed_bounds_and_flags() {
        let def = parse_discover_bench_opts(
            &[],
            DEFAULT_SOLARI_BENCH_SEEDS,
            MAX_SOLARI_BENCH_SEEDS,
            true,
            "bench",
        )
        .expect("default opts");
        assert_eq!(def.seeds, DEFAULT_SOLARI_BENCH_SEEDS);
        assert!(def.export_pack.is_none());
        assert!(def.export_artifacts.is_none());

        let parsed = parse_discover_bench_opts(
            &[
                "--seeds".into(),
                "2".into(),
                "--export-pack".into(),
                "pack.json".into(),
                "--export-artifacts=arts".into(),
                "--json".into(),
            ],
            DEFAULT_SOLARI_BENCH_SEEDS,
            MAX_SOLARI_BENCH_SEEDS,
            true,
            "bench",
        )
        .expect("full opts");
        assert_eq!(parsed.seeds, 2);
        assert_eq!(parsed.export_pack, Some(PathBuf::from("pack.json")));
        assert_eq!(parsed.export_artifacts, Some(PathBuf::from("arts")));

        assert!(
            parse_discover_bench_opts(
                &["--seeds".into(), "0".into()],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )
            .is_err()
        );
        assert!(
            parse_discover_bench_opts(
                &["--seeds".into(), (MAX_SOLARI_BENCH_SEEDS + 1).to_string()],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )
            .is_err()
        );
        assert!(
            parse_discover_bench_opts(
                &["--seeds".into()],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )
            .is_err()
        );
        assert!(
            parse_discover_bench_opts(
                &["--export-pack".into()],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )
            .is_err()
        );
        assert!(
            parse_discover_bench_opts(
                &["--export-artifacts".into()],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )
            .is_err()
        );
        assert!(
            parse_discover_bench_opts(
                &["--bad-flag".into()],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )
            .is_err()
        );
        assert!(
            parse_discover_bench_opts(
                &["stray-arg".into()],
                DEFAULT_SOLARI_BENCH_SEEDS,
                MAX_SOLARI_BENCH_SEEDS,
                true,
                "bench",
            )
            .is_err()
        );

        let stress_def = parse_discover_bench_opts(
            &[],
            DEFAULT_VAELOR_STRESS_SEEDS,
            MAX_VAELOR_STRESS_SEEDS,
            false,
            "stress-bench",
        )
        .expect("default stress opts");
        assert_eq!(stress_def.seeds, DEFAULT_VAELOR_STRESS_SEEDS);
        assert!(
            parse_discover_bench_opts(
                &["--export-pack".into(), "p.json".into()],
                DEFAULT_VAELOR_STRESS_SEEDS,
                MAX_VAELOR_STRESS_SEEDS,
                false,
                "stress-bench",
            )
            .is_err()
        );

        assert!(cmd_discover(&["bogus".into()], true).is_err());
        assert!(cmd_decipher(&["bogus".into()], true).is_err());
        assert!(parse_decipher_cognate_tokens("   \n\t ").is_err());
        let too_many = (0..=HARD_MAX_VOCAB)
            .map(|k| format!("w{k}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(parse_decipher_cognate_tokens(&too_many).is_err());
    }
}
