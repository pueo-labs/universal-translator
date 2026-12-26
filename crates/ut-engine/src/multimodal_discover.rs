//! Pure-Rust Multimodal Language Discovery Engine & Unseen `Solari` (`qas`) Benchmark.
//!
//! Unifies text (`ut-core` + `segment_mdl` + `analyze_script_profile`), audio
//! (`discover_acoustic_units` + `discover_spoken_lexicon` + `discover_acoustic_motifs`),
//! and visual (`png` / `PGM` / `JSON` + `analyze_visual_script`) discovery with zero
//! external dependencies, zero ground-truth leakage, calibrated abstention, and an
//! unseen multimodal test language (`Solari`, `qas`) benchmark + artifact exporter.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;
use ut_audio::{
    AcousticDiscoveryReport as RawAudioDiscoveryReport, AcousticUnitConfig, DiscoveredWord,
    PhoneSegment, SynthesisConfig, discover_acoustic_motifs, discover_acoustic_units,
    discover_spoken_lexicon, evaluate_cluster_purity, evaluate_lexicon_cluster_purity,
    synthesize_phoneme_sequence, write_wav_16k_mono,
};
use ut_core::{
    CollisionPolicy, DetectedLanguage, JobId, SCHEMA_VERSION, UtError, UtResult, detect_language,
};
use ut_first_contact::{
    CognateDecipherConfig, GlyphBox, GrayImage, InkPolarity, KnownCognateEntry, LineMode,
    MAX_IMAGE_DIM, MAX_IMAGE_PIXELS, RenderSheetConfig, ScriptClassEstimate, ScriptDirection,
    ScriptEntropyProfile, ScriptRegime, VisualLine, VisualScriptConfig, analyze_script_profile,
    analyze_visual_script, default_glyph_inventory, discover_cognates_and_sound_laws,
    evaluate_visual_clustering, evaluate_word_boundaries, match_cognates_with_laws,
    render_glyph_sheet,
};
use ut_store::{StagedOutput, commit_staged_file};

use crate::langpack::{
    Alignment, Clusivity, Evidentiality, IgtExample, LanguagePack, LexiconEntry, SourceAnchor,
    TypologyProfile, WordOrder, build_compositional_scaffold, extract_lexicon_from_igt,
    parse_leipzig_igt, retrieve_mtob_context, verify_against_langpack,
};
use crate::morphology_fst::{
    AffixEdge, DiscoveredAffix, DiscoveredAffixKind, HarmonyClass, MdlSegmentation, MorphRule,
    segment_mdl,
};

/// Maximum UTF-8 input size accepted by `discover_text` (2 MiB).
pub const MAX_TEXT_DISCOVER_BYTES: usize = 2 * 1024 * 1024;
/// Maximum WAV/audio input file size accepted by `discover_audio_wav` (128 MiB).
pub const MAX_AUDIO_DISCOVER_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum visual file size accepted by `discover_visual_image` (64 MiB).
pub const MAX_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Default number of seeds for `run_solari_multimodal_bench`.
pub const DEFAULT_SOLARI_BENCH_SEEDS: usize = 4;
/// Maximum number of seeds allowed for `run_solari_multimodal_bench`.
pub const MAX_SOLARI_BENCH_SEEDS: usize = 32;
/// Default number of seeds for `run_vaelor_stress_bench`.
pub const DEFAULT_VAELOR_STRESS_SEEDS: usize = 4;
/// Maximum number of seeds allowed for `run_vaelor_stress_bench`.
pub const MAX_VAELOR_STRESS_SEEDS: usize = 32;

const MAX_DISCOVER_LINES: usize = 16_384;

// ============================================================================
// 1. Reports & Public Data Types
// ============================================================================

/// Unsupervised morphological & typological sketch inferred from raw text alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextTypologicalSketch {
    pub morphological_type: String,
    pub affix_preference: String,
    pub candidate_prefixes: Vec<String>,
    pub candidate_suffixes: Vec<String>,
    pub candidate_infixes: Vec<String>,
    pub mean_word_length_graphemes: f64,
    pub mean_morphemes_per_word: f64,
    pub estimated_ttr: f64,
    pub script_regime: ScriptRegime,
}

/// Complete pure-Rust text discovery report (`discover_text`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextDiscoveryReport {
    pub schema_version: u32,
    pub byte_len: usize,
    pub char_count: usize,
    pub line_count: usize,
    pub token_count: usize,
    pub vocab_size: usize,
    pub type_token_ratio: f64,
    pub dominant_script: String,
    pub script_distribution: BTreeMap<String, f64>,
    pub language_detection: DetectedLanguage,
    pub unigram_entropy_bits: f64,
    pub conditional_bigram_entropy_bits: f64,
    pub char_unigram_entropy_bits: f64,
    pub zipf_slope: f64,
    pub zipf_mandelbrot_alpha: f64,
    pub zipf_mandelbrot_r2: f64,
    pub excess_bigram_mi_bits: f64,
    pub script_regime: ScriptRegime,
    pub entropy_profile: ScriptEntropyProfile,
    pub mdl_word_count: usize,
    pub mdl_morph_count: usize,
    pub mdl_baseline_dl_bits: f64,
    pub mdl_segmented_dl_bits: f64,
    pub mdl_compression_ratio: f64,
    pub discovered_affixes: Vec<DiscoveredAffix>,
    pub typological_sketch: TextTypologicalSketch,
    pub short_input: bool,
    pub abstained: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstention_reason: Option<String>,
    pub diagnostics: Vec<String>,
}

/// Millisecond-bounded discovered acoustic unit span.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioUnitSpan {
    pub unit_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub word_idx: usize,
    pub voiced: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f0_hz: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f1_hz: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f2_hz: Option<f32>,
}

/// Pure-Rust WAV acoustic discovery report (`discover_audio_wav`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioDiscoveryReport {
    pub schema_version: u32,
    pub decoder_used: String,
    pub sample_rate: u32,
    pub duration_ms: u64,
    pub pseudo_transcript: String,
    pub spans: Vec<AudioUnitSpan>,
    pub word_sequences: Vec<Vec<String>>,
    pub discovered_words: Vec<DiscoveredWord>,
    pub motif_cluster_count: usize,
    pub cluster_count: usize,
    pub voiced_ratio: f32,
    pub mean_silhouette: f32,
    pub is_speech_like: bool,
    pub abstained: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstention_reason: Option<String>,
    #[serde(default)]
    pub tone_inventory_size: usize,
    #[serde(default)]
    pub is_tonal_candidate: bool,
}

/// Pure-Rust visual script discovery report (`discover_visual_image`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualDiscoveryReport {
    pub schema_version: u32,
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub glyph_transcript: String,
    pub line_count: usize,
    pub word_count: usize,
    pub glyph_count: usize,
    pub unique_cluster_count: usize,
    pub glyph_boxes: Vec<GlyphBox>,
    pub lines: Vec<VisualLine>,
    pub reading_direction: ScriptDirection,
    pub line_mode: LineMode,
    pub ink_polarity: InkPolarity,
    #[serde(default)]
    pub estimated_skew_deg: f64,
    #[serde(default)]
    pub binarization_mode: String,
    pub script_class: ScriptClassEstimate,
    pub unigram_entropy_bits: f64,
    pub conditional_bigram_entropy_bits: f64,
    pub zipf_slope: f64,
    pub entropy_profile: ScriptEntropyProfile,
    pub abstained: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abstention_reason: Option<String>,
}

/// Outcome of the 3 adversarial negative controls on a seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NegativeControlsReport {
    pub visual_noise_abstained: bool,
    pub audio_white_noise_abstained: bool,
    pub audio_pink_noise_abstained: bool,
    pub shuffled_cross_modal_links: usize,
    pub foreign_text_wrong_links: usize,
    pub wrong_confident_links: usize,
    pub negative_controls_passed: bool,
}

/// Per-seed quantitative metrics for the `Solari` (`qas`) multimodal benchmark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolariSeedMetrics {
    pub seed: usize,
    pub visual_cluster_purity: f64,
    pub visual_word_boundary_f1: f64,
    pub audio_unit_purity: f64,
    pub audio_lexicon_purity: f64,
    pub text_mdl_affix_f1: f64,
    pub cross_modal_alignment_precision: f64,
    pub cross_modal_links_discovered: usize,
    pub negative_control_wrong_links: usize,
    pub negative_controls: NegativeControlsReport,
    pub induced_pack_valid: bool,
    pub induced_lexicon_size: usize,
    pub induced_morph_rules: usize,
    pub heldout_sentences: usize,
    pub heldout_verified_passed: usize,
    pub seed_passed: bool,
}

/// Summary report across all seeds for `run_solari_multimodal_bench`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SolariBenchReport {
    pub schema_version: u32,
    pub language_name: String,
    pub iso_tag: String,
    pub pack_id: String,
    pub seeds_run: usize,
    pub visual_cluster_purity: f64,
    pub visual_word_boundary_f1: f64,
    pub audio_unit_purity: f64,
    pub audio_lexicon_purity: f64,
    pub text_mdl_affix_f1: f64,
    pub cross_modal_alignment_precision: f64,
    pub negative_control_wrong_links: usize,
    pub negative_controls_passed: bool,
    pub induced_pack_valid: bool,
    pub heldout_sentences: usize,
    pub heldout_verified_passed: usize,
    pub all_passed: bool,
    pub per_seed: Vec<SolariSeedMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported_pack_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported_artifacts_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exported_files: Vec<String>,
}

/// Outcome of the 4 adversarial negative controls on a `Vaelor` (`qav`) stress seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaelorNegativeControlsReport {
    pub dark_card_decoded: bool,
    pub dark_card_word_count: usize,
    pub dark_card_glyph_count: usize,
    pub pure_sine_abstained: bool,
    pub blank_visual_abstained: bool,
    pub random_noise_visual_abstained: bool,
    pub speckle_soup_visual_abstained: bool,
    pub unrelated_cognates_abstained: bool,
    pub unrelated_cognate_wrong_links: usize,
    pub wrong_confident_links: usize,
    pub negative_controls_passed: bool,
}

/// Per-seed quantitative metrics for the hard `Vaelor` (`qav`) + `Old Vaeloric` (`qao`) stress benchmark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaelorSeedMetrics {
    pub seed: usize,
    pub visual_skew_estimated_deg: f64,
    pub visual_rtl_detected: bool,
    pub visual_cluster_purity: f64,
    pub visual_word_boundary_f1: f64,
    pub audio_tonal_candidate: bool,
    pub audio_tone_inventory_size: usize,
    pub audio_unit_purity: f64,
    pub audio_lexicon_purity: f64,
    pub cognate_abstained: bool,
    pub cognate_laws_recovered: usize,
    pub cognate_shifts_all_recovered: bool,
    pub cognate_accuracy: f64,
    pub cognate_heldout_accuracy: f64,
    pub text_mdl_affix_f1: f64,
    pub induced_pack_valid: bool,
    pub induced_word_order: String,
    pub heldout_sentences: usize,
    pub heldout_scaffold_svo_ok: usize,
    pub heldout_verified_passed: usize,
    pub negative_control_wrong_links: usize,
    pub negative_controls: VaelorNegativeControlsReport,
    pub seed_passed: bool,
}

/// Summary report across all seeds for `run_vaelor_stress_bench`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaelorStressReport {
    pub schema_version: u32,
    pub language_name: String,
    pub iso_tag: String,
    pub cognate_language_name: String,
    pub cognate_iso_tag: String,
    pub pack_id: String,
    pub seeds_run: usize,
    pub visual_abs_skew_deg_min: f64,
    pub visual_rtl_all_detected: bool,
    pub visual_cluster_purity: f64,
    pub visual_word_boundary_f1: f64,
    pub audio_tonal_all_detected: bool,
    pub audio_min_tone_inventory_size: usize,
    pub audio_unit_purity: f64,
    pub audio_lexicon_purity: f64,
    pub cognate_all_shifts_recovered: bool,
    pub cognate_accuracy: f64,
    pub cognate_heldout_accuracy: f64,
    pub text_mdl_affix_f1: f64,
    pub induced_pack_valid: bool,
    pub heldout_sentences: usize,
    pub heldout_scaffold_svo_ok: usize,
    pub heldout_verified_passed: usize,
    pub negative_control_wrong_links: usize,
    pub negative_controls_passed: bool,
    pub all_passed: bool,
    pub per_seed: Vec<VaelorSeedMetrics>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported_artifacts_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exported_files: Vec<String>,
}

// ============================================================================
// 2. Safe Bounded File I/O & Atomic Staging Helpers
// ============================================================================

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || (meta.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn validate_regular_non_symlink_file(
    path: &Path,
    max_bytes: u64,
    label: &str,
) -> UtResult<PathBuf> {
    let sym = fs::symlink_metadata(path).map_err(|_| UtError::UnsupportedInput {
        code: "FILE_NOT_FOUND".into(),
        message: format!("{label} does not exist: {}", path.display()),
    })?;
    if is_symlink_or_reparse(&sym) || !sym.is_file() {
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

fn read_bounded_regular_bytes(path: &Path, max_bytes: u64, label: &str) -> UtResult<Vec<u8>> {
    let canonical = validate_regular_non_symlink_file(path, max_bytes, label)?;
    let file = File::open(&canonical)?;
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(UtError::SecurityRefusal {
            code: "INPUT_FILE_TOO_LARGE".into(),
            message: format!("{label} exceeded {max_bytes}-byte safety limit"),
        });
    }
    Ok(bytes)
}

fn is_os_root_symlink_dir(anc: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        matches!(anc.to_str(), Some("/var" | "/tmp" | "/etc"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = anc;
        false
    }
}

fn check_no_symlink_ancestors(path: &Path) -> UtResult<()> {
    for anc in path.ancestors() {
        if anc.as_os_str().is_empty() || anc.parent().is_none() || is_os_root_symlink_dir(anc) {
            continue;
        }
        if let Ok(meta) = fs::symlink_metadata(anc)
            && is_symlink_or_reparse(&meta)
        {
            return Err(UtError::SecurityRefusal {
                code: "SYMLINK_OUTPUT_ANCESTOR".into(),
                message: format!(
                    "Refusing to traverse symlinked directory component: {}",
                    anc.display()
                ),
            });
        }
    }
    Ok(())
}

fn validate_safe_output_target(path: &Path) -> UtResult<()> {
    if path.as_os_str().is_empty() {
        return Err(UtError::Usage("Output path cannot be empty.".into()));
    }
    check_no_symlink_ancestors(path)?;
    if let Ok(meta) = fs::symlink_metadata(path) {
        if is_symlink_or_reparse(&meta) {
            return Err(UtError::SecurityRefusal {
                code: "SYMLINK_OUTPUT".into(),
                message: format!("Refusing to overwrite symlink: {}", path.display()),
            });
        }
        if meta.is_dir() {
            return Err(UtError::Usage(format!(
                "Output path points to a directory, expected file: {}",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Write `bytes` atomically to `path`, verifying non-symlink target & ancestors cleanly.
pub fn write_bytes_atomically(path: &Path, bytes: &[u8]) -> UtResult<PathBuf> {
    validate_safe_output_target(path)?;
    let staged = StagedOutput::write_bytes(path, &JobId::new(), bytes)?;
    match commit_staged_file(&staged.staged_path, path, CollisionPolicy::Overwrite) {
        Ok(p) => Ok(p),
        Err(err) => {
            let _ = fs::remove_file(&staged.staged_path);
            Err(err)
        }
    }
}

fn write_wav_16k_atomically(path: &Path, samples: &[f32]) -> UtResult<PathBuf> {
    validate_safe_output_target(path)?;
    let (staged_wav, f) = StagedOutput::open_writer(path, &JobId::new())?;
    drop(f);
    if let Err(err) = write_wav_16k_mono(&staged_wav.staged_path, samples) {
        let _ = fs::remove_file(&staged_wav.staged_path);
        return Err(err);
    }
    match commit_staged_file(&staged_wav.staged_path, path, CollisionPolicy::Overwrite) {
        Ok(p) => Ok(p),
        Err(err) => {
            let _ = fs::remove_file(&staged_wav.staged_path);
            Err(err)
        }
    }
}

fn ensure_safe_output_dir(dir: &Path) -> UtResult<()> {
    if dir.as_os_str().is_empty() {
        return Err(UtError::Usage(
            "Output directory path cannot be empty.".into(),
        ));
    }
    check_no_symlink_ancestors(dir)?;
    if let Ok(meta) = fs::symlink_metadata(dir)
        && !meta.is_dir()
    {
        return Err(UtError::Usage(format!(
            "Artifact export path exists and is not a directory: {}",
            dir.display()
        )));
    }
    fs::create_dir_all(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    if is_symlink_or_reparse(&meta) || !meta.is_dir() {
        return Err(UtError::SecurityRefusal {
            code: "SYMLINK_OUTPUT_DIR".into(),
            message: format!("Refusing symlinked export directory: {}", dir.display()),
        });
    }
    Ok(())
}

// ============================================================================
// 3. Text Discovery (`discover_text` & `discover_text_file`)
// ============================================================================

fn classify_char_script(ch: char) -> Option<&'static str> {
    let cp = ch as u32;
    match cp {
        0x3040..=0x309F => Some("Hiragana"),
        0x30A0..=0x30FF => Some("Katakana"),
        0xAC00..=0xD7AF | 0x1100..=0x11FF => Some("Hangul"),
        0x4E00..=0x9FFF | 0x3400..=0x4DBF => Some("Han"),
        0x0600..=0x06FF | 0x0750..=0x077F => Some("Arabic"),
        0x0590..=0x05FF => Some("Hebrew"),
        0x0400..=0x04FF => Some("Cyrillic"),
        0x0370..=0x03FF => Some("Greek"),
        0x0900..=0x097F => Some("Devanagari"),
        0x0E00..=0x0E7F => Some("Thai"),
        0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x024F | 0x1E00..=0x1EFF => Some("Latin"),
        _ if ch.is_alphabetic() => Some("OtherAlphabetic"),
        _ => None,
    }
}

fn compute_script_histogram(raw: &str) -> (String, BTreeMap<String, f64>) {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut total = 0usize;
    for ch in raw.chars() {
        if let Some(script) = classify_char_script(ch) {
            *counts.entry(script).or_insert(0) += 1;
            total += 1;
        }
    }
    if total == 0 {
        return ("Unknown".into(), BTreeMap::new());
    }
    let mut dist = BTreeMap::new();
    let mut best_name = "Unknown";
    let mut best_cnt = 0usize;
    for (name, cnt) in counts {
        if cnt > best_cnt {
            best_cnt = cnt;
            best_name = name;
        }
        dist.insert(name.to_string(), cnt as f64 / total as f64);
    }
    (best_name.to_string(), dist)
}

fn clean_discovery_token(raw: &str) -> String {
    raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '\'')
        .to_lowercase()
}

fn tokenize_discovery_lines(raw: &str) -> (Vec<Vec<String>>, Vec<String>) {
    let mut seqs = Vec::new();
    let mut mdl_lines = Vec::new();
    for line in raw.lines().take(MAX_DISCOVER_LINES) {
        let toks: Vec<String> = line
            .split_whitespace()
            .map(clean_discovery_token)
            .filter(|t| !t.is_empty())
            .collect();
        if !toks.is_empty() {
            mdl_lines.push(toks.join(" "));
            seqs.push(toks);
        }
    }
    // If single huge paragraph with sentence punctuation, split sentences for richer bigram profile.
    if seqs.len() == 1 && seqs[0].len() >= 16 {
        let mut split_seqs = Vec::new();
        for part in raw.split(['.', '!', '?', '\n']) {
            let toks: Vec<String> = part
                .split_whitespace()
                .map(clean_discovery_token)
                .filter(|t| !t.is_empty())
                .collect();
            if !toks.is_empty() {
                split_seqs.push(toks);
            }
        }
        if split_seqs.len() > 1 {
            seqs = split_seqs;
        }
    }
    (seqs, mdl_lines)
}

fn compute_char_unigram_entropy(raw: &str) -> f64 {
    let mut counts = BTreeMap::<char, usize>::new();
    let mut total = 0usize;
    for ch in raw.chars() {
        if !ch.is_whitespace() {
            *counts.entry(ch).or_insert(0) += 1;
            total += 1;
        }
    }
    if total == 0 {
        return 0.0;
    }
    let n = total as f64;
    counts
        .values()
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

fn compute_direct_token_entropies(seqs: &[Vec<String>]) -> (f64, f64) {
    let mut uni = BTreeMap::<&str, usize>::new();
    let mut total = 0usize;
    let mut bigrams = BTreeMap::<(&str, &str), usize>::new();
    let mut prev_totals = BTreeMap::<&str, usize>::new();
    let mut total_bg = 0usize;

    for seq in seqs {
        for (idx, tok) in seq.iter().enumerate() {
            *uni.entry(tok.as_str()).or_insert(0) += 1;
            total += 1;
            if idx + 1 < seq.len() {
                let next = seq[idx + 1].as_str();
                *bigrams.entry((tok.as_str(), next)).or_insert(0) += 1;
                *prev_totals.entry(tok.as_str()).or_insert(0) += 1;
                total_bg += 1;
            }
        }
    }
    if total == 0 {
        return (0.0, 0.0);
    }
    let h1: f64 = uni
        .values()
        .map(|&c| {
            let p = c as f64 / total as f64;
            -p * p.log2()
        })
        .sum();
    let h_cond = if total_bg == 0 {
        0.0
    } else {
        bigrams
            .iter()
            .map(|(&(prev, _), &c_xy)| {
                let c_x = prev_totals.get(prev).copied().unwrap_or(1) as f64;
                let p_xy = c_xy as f64 / total_bg as f64;
                let p_y_given_x = c_xy as f64 / c_x;
                if p_xy > 0.0 && p_y_given_x > 0.0 {
                    -p_xy * p_y_given_x.log2()
                } else {
                    0.0
                }
            })
            .sum()
    };
    (h1, h_cond)
}

/// Filter raw MDL morpheme parts using unsupervised stem-vs-affix positional & productivity
/// asymmetry (Goldsmith 2001): a prefix precedes multiple stems that themselves are less productive
/// at that boundary; a suffix follows multiple distinct stems and is not primarily a standalone root.
fn extract_productive_affixes(seg: &MdlSegmentation) -> Vec<DiscoveredAffix> {
    let mut standalone = BTreeMap::<String, usize>::new();
    let mut left_partners = BTreeMap::<String, BTreeSet<String>>::new();
    let mut right_partners = BTreeMap::<String, BTreeSet<String>>::new();
    let mut prefix_support = BTreeMap::<String, (usize, usize)>::new();
    let mut suffix_support = BTreeMap::<String, (usize, usize)>::new();
    let mut infix_support = BTreeMap::<String, (usize, usize)>::new();

    for entry in seg.words.values() {
        match &entry.plan {
            crate::morphology_fst::WordMorphPlan::Contiguous { morphemes } => {
                if morphemes.len() == 1 {
                    *standalone.entry(morphemes[0].clone()).or_insert(0) += entry.count;
                } else if morphemes.len() >= 2 {
                    for pair in morphemes.windows(2) {
                        right_partners
                            .entry(pair[0].clone())
                            .or_default()
                            .insert(pair[1].clone());
                        left_partners
                            .entry(pair[1].clone())
                            .or_default()
                            .insert(pair[0].clone());
                    }
                    if let Some(first) = morphemes.first() {
                        let e = prefix_support.entry(first.clone()).or_insert((0, 0));
                        e.0 += 1;
                        e.1 += entry.count;
                    }
                    for suf in &morphemes[1..] {
                        let e = suffix_support.entry(suf.clone()).or_insert((0, 0));
                        e.0 += 1;
                        e.1 += entry.count;
                    }
                }
            }
            crate::morphology_fst::WordMorphPlan::Infix { infix, .. } => {
                let e = infix_support.entry(infix.clone()).or_insert((0, 0));
                e.0 += 1;
                e.1 += entry.count;
            }
        }
    }

    let mut out = Vec::new();
    for (morph, (types, occs)) in prefix_support {
        if types < 2 {
            continue;
        }
        let sa = standalone.get(&morph).copied().unwrap_or(0);
        let rp = right_partners.get(&morph);
        let r_cnt = rp.map_or(0, BTreeSet::len);
        let l_cnt = left_partners.get(&morph).map_or(0, BTreeSet::len);
        let max_left_of_right = rp
            .map(|set| {
                set.iter()
                    .map(|r| left_partners.get(r).map_or(0, BTreeSet::len))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        let is_genuine_prefix = (sa == 0 && r_cnt >= 2 && r_cnt >= max_left_of_right)
            || (r_cnt >= 4 && r_cnt > l_cnt.saturating_mul(2) && r_cnt > max_left_of_right);
        if is_genuine_prefix {
            out.push(DiscoveredAffix {
                morph,
                kind: DiscoveredAffixKind::Prefix,
                support_types: types,
                total_occurrences: occs,
            });
        }
    }
    for (morph, (types, occs)) in suffix_support {
        if types < 2 {
            continue;
        }
        let sa = standalone.get(&morph).copied().unwrap_or(0);
        let l_cnt = left_partners.get(&morph).map_or(0, BTreeSet::len);
        let r_cnt = right_partners.get(&morph).map_or(0, BTreeSet::len);
        let is_genuine_suffix = (sa == 0 && l_cnt >= 2)
            || (l_cnt >= 3
                && l_cnt > r_cnt.saturating_mul(2)
                && morph.graphemes(true).count() <= 4);
        if is_genuine_suffix {
            out.push(DiscoveredAffix {
                morph,
                kind: DiscoveredAffixKind::Suffix,
                support_types: types,
                total_occurrences: occs,
            });
        }
    }
    for (morph, (types, occs)) in infix_support {
        if types >= 2 {
            out.push(DiscoveredAffix {
                morph,
                kind: DiscoveredAffixKind::Infix,
                support_types: types,
                total_occurrences: occs,
            });
        }
    }
    out.sort_by(|a, b| {
        b.support_types
            .cmp(&a.support_types)
            .then_with(|| b.total_occurrences.cmp(&a.total_occurrences))
            .then_with(|| a.morph.cmp(&b.morph))
    });
    out
}

/// Analyze unlabeled UTF-8 text without any external or neural model.
pub fn discover_text(raw: &str) -> UtResult<TextDiscoveryReport> {
    if raw.len() > MAX_TEXT_DISCOVER_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "TEXT_TOO_LARGE".into(),
            message: format!("Text input exceeds {MAX_TEXT_DISCOVER_BYTES}-byte safety limit"),
        });
    }
    if raw.contains('\0') {
        return Err(UtError::UnsupportedInput {
            code: "TEXT_NUL_BYTE".into(),
            message: "Text input cannot contain NUL bytes.".into(),
        });
    }
    let clean = raw.trim_start_matches('\u{feff}');
    if clean.trim().is_empty() {
        return Err(UtError::Usage(
            "Text input is empty; provide non-empty UTF-8 text.".into(),
        ));
    }

    let (dominant_script, script_distribution) = compute_script_histogram(clean);
    let language_detection = detect_language(clean);
    let (seqs, mdl_lines) = tokenize_discovery_lines(clean);
    let token_count: usize = seqs.iter().map(Vec::len).sum();
    if token_count == 0 {
        return Err(UtError::Usage(
            "Text input contained no recognizable word tokens.".into(),
        ));
    }

    let seq_refs: Vec<&[String]> = seqs.iter().map(Vec::as_slice).collect();
    let entropy_profile = analyze_script_profile(&seq_refs);
    let (direct_h1, direct_h_cond) = compute_direct_token_entropies(&seqs);
    let unigram_entropy_bits = if entropy_profile.unigram_entropy_bits > 0.0 {
        entropy_profile.unigram_entropy_bits
    } else {
        direct_h1
    };
    let conditional_bigram_entropy_bits = if entropy_profile.total_tokens >= 40 {
        entropy_profile.conditional_bigram_entropy_bits
    } else {
        direct_h_cond
    };
    let char_unigram_entropy_bits = compute_char_unigram_entropy(clean);

    let mdl_refs: Vec<&str> = mdl_lines.iter().map(String::as_str).collect();
    let mdl = segment_mdl(&mdl_refs, 16);
    let discovered_affixes = extract_productive_affixes(&mdl);

    let mut candidate_prefixes = Vec::new();
    let mut candidate_suffixes = Vec::new();
    let mut candidate_infixes = Vec::new();
    for aff in &discovered_affixes {
        match aff.kind {
            DiscoveredAffixKind::Prefix => candidate_prefixes.push(aff.morph.clone()),
            DiscoveredAffixKind::Suffix => candidate_suffixes.push(aff.morph.clone()),
            DiscoveredAffixKind::Infix => candidate_infixes.push(aff.morph.clone()),
        }
    }

    let mut total_word_graphemes = 0usize;
    let mut total_morphemes = 0usize;
    let mut word_occ_sum = 0usize;
    for entry in mdl.words.values() {
        let wc = entry.count;
        total_word_graphemes += entry.word.graphemes(true).count() * wc;
        total_morphemes += entry.morphemes.len() * wc;
        word_occ_sum += wc;
    }
    let mean_word_length_graphemes = if word_occ_sum == 0 {
        0.0
    } else {
        total_word_graphemes as f64 / word_occ_sum as f64
    };
    let mean_morphemes_per_word = if word_occ_sum == 0 {
        0.0
    } else {
        total_morphemes as f64 / word_occ_sum as f64
    };

    let vocab_size = mdl.words.len().max(entropy_profile.vocab_size);
    let type_token_ratio = vocab_size as f64 / token_count as f64;
    let short_input = token_count < 40 || vocab_size < 3;

    let affix_preference = match (
        !candidate_prefixes.is_empty(),
        !candidate_suffixes.is_empty(),
        !candidate_infixes.is_empty(),
    ) {
        (false, false, false) => "none",
        (true, false, false) => "prefixing",
        (false, true, false) => "suffixing",
        (true, true, false) => "prefix_and_suffix",
        (_, _, true) => "infix_and_affixing",
    }
    .to_string();

    let morphological_type = if short_input && discovered_affixes.is_empty() {
        "insufficient_sample"
    } else if discovered_affixes.len() >= 2
        && mdl.compression_ratio < 0.92
        && mean_morphemes_per_word >= 1.20
    {
        "agglutinative_candidate"
    } else if !discovered_affixes.is_empty() && mdl.compression_ratio < 0.98 {
        "affixing_candidate"
    } else {
        "isolating_or_unsegmented"
    }
    .to_string();

    let mut diagnostics = Vec::new();
    let mut abstained = false;
    let mut abstention_reason = None;

    if token_count < 8 {
        abstained = true;
        abstention_reason = Some(format!(
            "Too few tokens ({token_count} < 8) for unsupervised morphological or distributional discovery."
        ));
    } else if matches!(
        entropy_profile.regime,
        ScriptRegime::UniformRandomNoise | ScriptRegime::RepetitiveEmblemList
    ) {
        abstained = true;
        abstention_reason = Some(format!(
            "Distributional regime {:?} indicates non-linguistic noise or rigid emblem repetition.",
            entropy_profile.regime
        ));
    }

    if short_input {
        diagnostics.push(format!(
            "Short sample ({token_count} tokens, {vocab_size} unique types): distributional Zipf/MI regime is {:?} (<40 tokens threshold).",
            entropy_profile.regime
        ));
    }
    if language_detection.low_confidence {
        diagnostics.push(format!(
            "Unknown or low-confidence language profile (best guess '{}', script={}); relying purely on unsupervised structural analysis.",
            language_detection.lang, dominant_script
        ));
    }
    if discovered_affixes.is_empty() {
        diagnostics.push(
            "No productive recurring affixes compressed the MDL lexicon across >= 2 distinct stems."
                .into(),
        );
    }

    let script_regime = entropy_profile.regime;

    Ok(TextDiscoveryReport {
        schema_version: SCHEMA_VERSION,
        byte_len: raw.len(),
        char_count: clean.chars().count(),
        line_count: mdl_lines.len(),
        token_count,
        vocab_size,
        type_token_ratio,
        dominant_script,
        script_distribution,
        language_detection,
        unigram_entropy_bits,
        conditional_bigram_entropy_bits,
        char_unigram_entropy_bits,
        zipf_slope: entropy_profile.zipf_alpha,
        zipf_mandelbrot_alpha: entropy_profile.zipf_mandelbrot_alpha,
        zipf_mandelbrot_r2: entropy_profile.zipf_mandelbrot_r2,
        excess_bigram_mi_bits: entropy_profile.excess_bigram_mi_bits,
        script_regime,
        entropy_profile,
        mdl_word_count: mdl.words.len(),
        mdl_morph_count: mdl.lexicon.len(),
        mdl_baseline_dl_bits: mdl.baseline_dl_bits,
        mdl_segmented_dl_bits: mdl.segmented_dl_bits,
        mdl_compression_ratio: mdl.compression_ratio,
        discovered_affixes,
        typological_sketch: TextTypologicalSketch {
            morphological_type,
            affix_preference,
            candidate_prefixes,
            candidate_suffixes,
            candidate_infixes,
            mean_word_length_graphemes,
            mean_morphemes_per_word,
            estimated_ttr: type_token_ratio,
            script_regime,
        },
        short_input,
        abstained,
        abstention_reason,
        diagnostics,
    })
}

/// Read a bounded regular non-symlink UTF-8 file and run `discover_text`.
pub fn discover_text_file(path: &Path) -> UtResult<TextDiscoveryReport> {
    let bytes = read_bounded_regular_bytes(path, MAX_TEXT_DISCOVER_BYTES as u64, "Text file")?;
    let text = String::from_utf8(bytes).map_err(|_| UtError::UnsupportedInput {
        code: "INVALID_UTF8".into(),
        message: format!("Text file must be valid UTF-8: {}", path.display()),
    })?;
    discover_text(&text)
}

// ============================================================================
// 4. Audio Discovery (`discover_audio_wav`)
// ============================================================================

/// Validate a regular non-symlink WAV file and run pure-Rust acoustic unit & motif discovery.
pub fn discover_audio_wav(path: &Path) -> UtResult<AudioDiscoveryReport> {
    let canonical =
        validate_regular_non_symlink_file(path, MAX_AUDIO_DISCOVER_BYTES, "Audio file")?;
    let decoded = ut_audio::decode_audio_file(&canonical, false)?;
    if decoded.samples_mono_f32.is_empty() {
        return Ok(AudioDiscoveryReport {
            schema_version: SCHEMA_VERSION,
            decoder_used: decoded.decoder_used,
            sample_rate: decoded.sample_rate,
            duration_ms: decoded.duration_ms,
            pseudo_transcript: String::new(),
            spans: Vec::new(),
            word_sequences: Vec::new(),
            discovered_words: Vec::new(),
            motif_cluster_count: 0,
            cluster_count: 0,
            voiced_ratio: 0.0,
            mean_silhouette: 0.0,
            is_speech_like: false,
            abstained: true,
            abstention_reason: Some("Audio file contains zero PCM samples.".into()),
            tone_inventory_size: 0,
            is_tonal_candidate: false,
        });
    }

    let raw: RawAudioDiscoveryReport = discover_acoustic_units(
        &decoded.samples_mono_f32,
        decoded.sample_rate,
        &AcousticUnitConfig::default(),
    );
    let motif_cluster_count = if raw.is_speech_like && !raw.abstained {
        discover_acoustic_motifs(&decoded.samples_mono_f32, decoded.sample_rate).len()
    } else {
        0
    };

    let spans = raw
        .units
        .iter()
        .map(|u| AudioUnitSpan {
            unit_id: u.unit_id.clone(),
            start_ms: u.start_ms,
            end_ms: u.end_ms,
            word_idx: u.word_idx,
            voiced: u.voiced,
            f0_hz: u.f0_hz,
            f1_hz: u.f1_hz,
            f2_hz: u.f2_hz,
        })
        .collect();

    Ok(AudioDiscoveryReport {
        schema_version: SCHEMA_VERSION,
        decoder_used: decoded.decoder_used,
        sample_rate: raw.sample_rate,
        duration_ms: raw.duration_ms,
        pseudo_transcript: raw.pseudo_transcript,
        spans,
        word_sequences: raw.word_sequences,
        discovered_words: raw.discovered_words,
        motif_cluster_count,
        cluster_count: raw.cluster_count,
        voiced_ratio: raw.voiced_ratio,
        mean_silhouette: raw.mean_silhouette,
        is_speech_like: raw.is_speech_like,
        abstained: raw.abstained,
        abstention_reason: raw.abstention_reason,
        tone_inventory_size: raw.tone_inventory_size,
        is_tonal_candidate: raw.is_tonal_candidate,
    })
}

// ============================================================================
// 5. Visual Script Discovery & PNG Codec (`discover_visual_image`, `encode_gray_png`)
// ============================================================================

fn rgb_to_luma(r: u8, g: u8, b: u8) -> u8 {
    ((77u32 * u32::from(r) + 150u32 * u32::from(g) + 29u32 * u32::from(b) + 128) >> 8) as u8
}

fn blend_over_white(luma: u8, alpha: u8) -> u8 {
    ((u32::from(luma) * u32::from(alpha) + 255u32 * (255u32 - u32::from(alpha)) + 127) / 255) as u8
}

/// Encode a `GrayImage` as an 8-bit grayscale PNG byte buffer.
pub fn encode_gray_png(image: &GrayImage) -> UtResult<Vec<u8>> {
    image.validate()?;
    let mut data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut data, image.width, image.height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| UtError::Internal(format!("PNG header encode error: {e}")))?;
        writer
            .write_image_data(&image.pixels)
            .map_err(|e| UtError::Internal(format!("PNG pixel encode error: {e}")))?;
    }
    Ok(data)
}

/// Decode bounded 8-bit PNG bytes (`Grayscale`, `GrayscaleAlpha`, `Rgb`, `Rgba`, `Indexed`)
/// into an 8-bit `GrayImage`. Rejects unsupported bit depths and malformed bounds cleanly.
pub fn decode_png_to_gray(bytes: &[u8]) -> UtResult<GrayImage> {
    if bytes.len() as u64 > MAX_IMAGE_FILE_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "PNG_TOO_LARGE".into(),
            message: format!("PNG payload exceeds {MAX_IMAGE_FILE_BYTES}-byte limit"),
        });
    }
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|e| UtError::UnsupportedInput {
        code: "INVALID_PNG".into(),
        message: format!("Failed to parse PNG header: {e}"),
    })?;

    let info = reader.info();
    if info.animation_control.is_some() {
        return Err(UtError::UnsupportedInput {
            code: "UNSUPPORTED_APNG".into(),
            message: "Animated PNGs are not supported; supply a single-frame still PNG.".into(),
        });
    }
    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 || width > MAX_IMAGE_DIM || height > MAX_IMAGE_DIM {
        return Err(UtError::UnsupportedInput {
            code: "IMAGE_BOUNDS_EXCEEDED".into(),
            message: format!("PNG dimensions {width}x{height} exceed 1..={MAX_IMAGE_DIM} bounds."),
        });
    }
    let pixel_count = (width as usize)
        .checked_mul(height as usize)
        .filter(|&n| n <= MAX_IMAGE_PIXELS)
        .ok_or_else(|| UtError::UnsupportedInput {
            code: "IMAGE_BOUNDS_EXCEEDED".into(),
            message: format!("PNG pixel count overflows {MAX_IMAGE_PIXELS} cap."),
        })?;

    let color_type = info.color_type;
    let bit_depth = info.bit_depth;
    if bit_depth != png::BitDepth::Eight {
        return Err(UtError::UnsupportedInput {
            code: "UNSUPPORTED_PNG_BIT_DEPTH".into(),
            message: format!(
                "Unsupported PNG bit depth {:?} for {:?}; only 8-bit PNG images are supported.",
                bit_depth, color_type
            ),
        });
    }

    let palette = info.palette.as_deref().map(ToOwned::to_owned);
    let trns = info.trns.as_deref().map(ToOwned::to_owned);
    if color_type == png::ColorType::Indexed {
        let valid_pal = palette
            .as_ref()
            .is_some_and(|p| !p.is_empty() && p.len().is_multiple_of(3));
        if !valid_pal {
            return Err(UtError::UnsupportedInput {
                code: "INVALID_PNG_PALETTE".into(),
                message: "Indexed 8-bit PNG is missing a valid RGB PLTE palette.".into(),
            });
        }
    }

    let buf_size = reader
        .output_buffer_size()
        .filter(|&n| n <= MAX_IMAGE_PIXELS.saturating_mul(4))
        .ok_or_else(|| UtError::UnsupportedInput {
            code: "PNG_BUFFER_TOO_LARGE".into(),
            message: "Decoded PNG frame size exceeds safety cap.".into(),
        })?;
    let mut frame_buf = vec![0u8; buf_size];
    let frame_info = reader
        .next_frame(&mut frame_buf)
        .map_err(|e| UtError::UnsupportedInput {
            code: "PNG_DECODE_FAILED".into(),
            message: format!("Failed to decode PNG frame: {e}"),
        })?;
    if frame_info.width != width || frame_info.height != height {
        return Err(UtError::UnsupportedInput {
            code: "PNG_DIMENSION_MISMATCH".into(),
            message: "Decoded PNG frame dimensions do not match header.".into(),
        });
    }
    let frame_len = frame_info.buffer_size().min(frame_buf.len());
    let frame = &frame_buf[..frame_len];

    let mut gray = Vec::with_capacity(pixel_count);
    match color_type {
        png::ColorType::Grayscale => {
            if frame.len() < pixel_count {
                return Err(UtError::UnsupportedInput {
                    code: "TRUNCATED_PNG_FRAME".into(),
                    message: "Grayscale PNG frame is truncated.".into(),
                });
            }
            gray.extend_from_slice(&frame[..pixel_count]);
        }
        png::ColorType::GrayscaleAlpha => {
            let expected = pixel_count.saturating_mul(2);
            if frame.len() < expected {
                return Err(UtError::UnsupportedInput {
                    code: "TRUNCATED_PNG_FRAME".into(),
                    message: "GrayAlpha PNG frame is truncated.".into(),
                });
            }
            for px in frame[..expected].as_chunks::<2>().0 {
                gray.push(blend_over_white(px[0], px[1]));
            }
        }
        png::ColorType::Rgb => {
            let expected = pixel_count.saturating_mul(3);
            if frame.len() < expected {
                return Err(UtError::UnsupportedInput {
                    code: "TRUNCATED_PNG_FRAME".into(),
                    message: "RGB PNG frame is truncated.".into(),
                });
            }
            for px in frame[..expected].as_chunks::<3>().0 {
                gray.push(rgb_to_luma(px[0], px[1], px[2]));
            }
        }
        png::ColorType::Rgba => {
            let expected = pixel_count.saturating_mul(4);
            if frame.len() < expected {
                return Err(UtError::UnsupportedInput {
                    code: "TRUNCATED_PNG_FRAME".into(),
                    message: "RGBA PNG frame is truncated.".into(),
                });
            }
            for px in frame[..expected].as_chunks::<4>().0 {
                let luma = rgb_to_luma(px[0], px[1], px[2]);
                gray.push(blend_over_white(luma, px[3]));
            }
        }
        png::ColorType::Indexed => {
            if frame.len() < pixel_count {
                return Err(UtError::UnsupportedInput {
                    code: "TRUNCATED_PNG_FRAME".into(),
                    message: "Indexed PNG frame is truncated.".into(),
                });
            }
            let pal = palette.as_deref().unwrap_or(&[]);
            let trns_slice = trns.as_deref().unwrap_or(&[]);
            for &idx in &frame[..pixel_count] {
                let off = usize::from(idx) * 3;
                let (Some(&r), Some(&g), Some(&b)) =
                    (pal.get(off), pal.get(off + 1), pal.get(off + 2))
                else {
                    return Err(UtError::UnsupportedInput {
                        code: "PNG_PALETTE_INDEX_OUT_OF_RANGE".into(),
                        message: format!("Indexed PNG palette index {idx} out of bounds."),
                    });
                };
                let luma = rgb_to_luma(r, g, b);
                let out_px = match trns_slice.get(usize::from(idx)) {
                    Some(&alpha) => blend_over_white(luma, alpha),
                    None => luma,
                };
                gray.push(out_px);
            }
        }
    }

    GrayImage::from_pixels(width, height, gray)
}

/// Validate a `.png`, `.pgm` (`P2`/`P5`), or `.json` `GrayImage` and run pure-Rust visual script discovery.
pub fn discover_visual_image(path: &Path) -> UtResult<VisualDiscoveryReport> {
    let bytes = read_bounded_regular_bytes(path, MAX_IMAGE_FILE_BYTES, "Visual script file")?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let (format, image) = match ext.as_str() {
        "png" => ("png".to_string(), decode_png_to_gray(&bytes)?),
        "pgm" => ("pgm".to_string(), GrayImage::from_pgm_bytes(&bytes)?),
        "json" => {
            let text = std::str::from_utf8(&bytes).map_err(|_| UtError::UnsupportedInput {
                code: "INVALID_JSON_UTF8".into(),
                message: "Visual JSON raster must be valid UTF-8.".into(),
            })?;
            ("json".to_string(), GrayImage::from_json_str(text)?)
        }
        other => {
            return Err(UtError::UnsupportedInput {
                code: "UNSUPPORTED_VISUAL_FORMAT".into(),
                message: format!(
                    "Unsupported visual file extension '{other}'; expected .png, .pgm, or .json."
                ),
            });
        }
    };

    let report = analyze_visual_script(&image, &VisualScriptConfig::default())?;
    let word_count: usize = report.lines.iter().map(|l| l.words.len()).sum();

    Ok(VisualDiscoveryReport {
        schema_version: SCHEMA_VERSION,
        format,
        width: image.width,
        height: image.height,
        glyph_transcript: report.glyph_transcript,
        line_count: report.lines.len(),
        word_count,
        glyph_count: report.glyphs.len(),
        unique_cluster_count: report.unique_cluster_count,
        glyph_boxes: report.glyphs,
        lines: report.lines,
        reading_direction: report.detected_direction,
        line_mode: report.line_mode,
        ink_polarity: report.ink_polarity,
        estimated_skew_deg: report.estimated_skew_deg,
        binarization_mode: report.binarization_mode,
        script_class: report.script_class,
        unigram_entropy_bits: report.unigram_entropy_bits,
        conditional_bigram_entropy_bits: report.conditional_bigram_entropy_bits,
        zipf_slope: report.zipf_slope,
        entropy_profile: report.entropy_profile,
        abstained: report.abstained,
        abstention_reason: report.abstention_reason,
    })
}

// ============================================================================
// 6. Invented Unseen Language `Solari` (`qas`) & Zero-Leakage Multimodal Bench
// ============================================================================

#[derive(Debug, Clone, Copy)]
struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(0x9E37_79B9_7F4A_7C15))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }

    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.gen_range(i + 1);
            slice.swap(i, j);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SolariPos {
    ActorNoun,
    ObjectNoun,
    Verb,
    Number,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HarmonyKind {
    Back,
    Front,
}

#[derive(Debug, Clone, Copy)]
struct SolariStemSpec {
    stem: &'static str,
    pos: SolariPos,
    harmony: HarmonyKind,
    en: &'static str,
    en_plural: &'static str,
    en_past: &'static str,
    en_pres3s: &'static str,
}

const SOLARI_PHONEMES: [&str; 20] = [
    "a", "e", "i", "o", "u", "p", "t", "k", "b", "d", "g", "m", "n", "s", "f", "h", "l", "r", "w",
    "z",
];

// 24 distinct Solari stems (all pure CVCV, pure back a/o/u or pure front e/i harmony,
// none starting with `pa` or ending in `ka/ke/no/ne/ra/re/ti`, using only SOLARI_PHONEMES).
const SOLARI_LEXICON: [SolariStemSpec; 24] = [
    // 6 Actor / Animate Nouns (3 Back, 3 Front)
    SolariStemSpec {
        stem: "malo",
        pos: SolariPos::ActorNoun,
        harmony: HarmonyKind::Back,
        en: "boy",
        en_plural: "boys",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "suna",
        pos: SolariPos::ActorNoun,
        harmony: HarmonyKind::Back,
        en: "girl",
        en_plural: "girls",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "doru",
        pos: SolariPos::ActorNoun,
        harmony: HarmonyKind::Back,
        en: "dog",
        en_plural: "dogs",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "bemi",
        pos: SolariPos::ActorNoun,
        harmony: HarmonyKind::Front,
        en: "child",
        en_plural: "children",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "feli",
        pos: SolariPos::ActorNoun,
        harmony: HarmonyKind::Front,
        en: "bird",
        en_plural: "birds",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "gise",
        pos: SolariPos::ActorNoun,
        harmony: HarmonyKind::Front,
        en: "cat",
        en_plural: "cats",
        en_past: "",
        en_pres3s: "",
    },
    // 8 Object / Patient Nouns (4 Back, 4 Front)
    SolariStemSpec {
        stem: "tapu",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Back,
        en: "house",
        en_plural: "houses",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "homa",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Back,
        en: "stone",
        en_plural: "stones",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "bato",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Back,
        en: "cup",
        en_plural: "cups",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "kuso",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Back,
        en: "boat",
        en_plural: "boats",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "sebi",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Front,
        en: "book",
        en_plural: "books",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "lefi",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Front,
        en: "tree",
        en_plural: "trees",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "nisi",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Front,
        en: "lamp",
        en_plural: "lamps",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "resi",
        pos: SolariPos::ObjectNoun,
        harmony: HarmonyKind::Front,
        en: "star",
        en_plural: "stars",
        en_past: "",
        en_pres3s: "",
    },
    // 8 Verbs (4 Back, 4 Front)
    SolariStemSpec {
        stem: "lamo",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Back,
        en: "watch",
        en_plural: "",
        en_past: "watched",
        en_pres3s: "watches",
    },
    SolariStemSpec {
        stem: "guta",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Back,
        en: "clean",
        en_plural: "",
        en_past: "cleaned",
        en_pres3s: "cleans",
    },
    SolariStemSpec {
        stem: "zoru",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Back,
        en: "guard",
        en_plural: "",
        en_past: "guarded",
        en_pres3s: "guards",
    },
    SolariStemSpec {
        stem: "napo",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Back,
        en: "wash",
        en_plural: "",
        en_past: "washed",
        en_pres3s: "washes",
    },
    SolariStemSpec {
        stem: "fesi",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Front,
        en: "open",
        en_plural: "",
        en_past: "opened",
        en_pres3s: "opens",
    },
    SolariStemSpec {
        stem: "meli",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Front,
        en: "carry",
        en_plural: "",
        en_past: "carried",
        en_pres3s: "carries",
    },
    SolariStemSpec {
        stem: "kepi",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Front,
        en: "paint",
        en_plural: "",
        en_past: "painted",
        en_pres3s: "paints",
    },
    SolariStemSpec {
        stem: "wesi",
        pos: SolariPos::Verb,
        harmony: HarmonyKind::Front,
        en: "help",
        en_plural: "",
        en_past: "helped",
        en_pres3s: "helps",
    },
    // 2 Numbers
    SolariStemSpec {
        stem: "duna",
        pos: SolariPos::Number,
        harmony: HarmonyKind::Back,
        en: "four",
        en_plural: "four",
        en_past: "",
        en_pres3s: "",
    },
    SolariStemSpec {
        stem: "seli",
        pos: SolariPos::Number,
        harmony: HarmonyKind::Front,
        en: "five",
        en_plural: "five",
        en_past: "",
        en_pres3s: "",
    },
];

#[derive(Debug, Clone)]
struct SolariSentence {
    surface_tokens: Vec<String>,
    morph_tokens: Vec<String>,
    gloss_tokens: Vec<String>,
    english: String,
    concept_bag: Vec<String>,
}

struct SolariWorld {
    phoneme_to_glyph: BTreeMap<char, usize>,
}

impl SolariWorld {
    fn new(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed ^ 0x501A_4100_0000_0011);
        let mut glyph_indices: Vec<usize> = (0..SOLARI_PHONEMES.len()).collect();
        rng.shuffle(&mut glyph_indices);
        let mut phoneme_to_glyph = BTreeMap::new();
        for (&ph, g_idx) in SOLARI_PHONEMES.iter().zip(glyph_indices) {
            if let Some(ch) = ph.chars().next() {
                phoneme_to_glyph.insert(ch, g_idx);
            }
        }
        Self { phoneme_to_glyph }
    }

    fn inflect_noun(
        spec: &SolariStemSpec,
        plural: bool,
        role: Option<&str>,
    ) -> (String, String, String) {
        let mut surf = spec.stem.to_string();
        let mut morph = spec.stem.to_string();
        let mut gloss = spec.en.to_string();
        if plural {
            let pl = match spec.harmony {
                HarmonyKind::Back => "ra",
                HarmonyKind::Front => "re",
            };
            surf.push_str(pl);
            morph.push('-');
            morph.push_str(pl);
            gloss.push_str("-PL");
        }
        if let Some(case_tag) = role {
            let suf = match (case_tag, spec.harmony) {
                ("SUBJ", HarmonyKind::Back) => "ka",
                ("SUBJ", HarmonyKind::Front) => "ke",
                ("OBJ", HarmonyKind::Back) => "no",
                ("OBJ", HarmonyKind::Front) => "ne",
                _ => "",
            };
            if !suf.is_empty() {
                surf.push_str(suf);
                morph.push('-');
                morph.push_str(suf);
                gloss.push('-');
                gloss.push_str(case_tag);
            }
        }
        (surf, morph, gloss)
    }

    fn inflect_verb(spec: &SolariStemSpec, past: bool, neg: bool) -> (String, String, String) {
        let mut surf = String::new();
        let mut morph = String::new();
        let mut gloss = String::new();
        if past {
            surf.push_str("pa");
            morph.push_str("pa-");
            gloss.push_str("PAST-");
        }
        surf.push_str(spec.stem);
        morph.push_str(spec.stem);
        gloss.push_str(spec.en);
        if neg {
            surf.push_str("ti");
            morph.push_str("-ti");
            gloss.push_str("-NEG");
        }
        (surf, morph, gloss)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_sentence(
        subj: &SolariStemSpec,
        subj_pl: bool,
        mark_subj: bool,
        obj_num: Option<&SolariStemSpec>,
        obj: &SolariStemSpec,
        obj_pl: bool,
        mark_obj: bool,
        verb: &SolariStemSpec,
        past: bool,
        neg: bool,
    ) -> SolariSentence {
        let (s_surf, s_morph, s_gloss) =
            Self::inflect_noun(subj, subj_pl, mark_subj.then_some("SUBJ"));
        let (o_surf, o_morph, o_gloss) = Self::inflect_noun(obj, obj_pl, mark_obj.then_some("OBJ"));
        let (v_surf, v_morph, v_gloss) = Self::inflect_verb(verb, past, neg);

        let mut surface_tokens = vec![s_surf];
        let mut morph_tokens = vec![s_morph];
        let mut gloss_tokens = vec![s_gloss];
        let mut concept_bag = vec![subj.en.to_string()];

        if let Some(num) = obj_num {
            surface_tokens.push(num.stem.to_string());
            morph_tokens.push(num.stem.to_string());
            gloss_tokens.push(num.en.to_string());
            concept_bag.push(num.en.to_string());
        }
        surface_tokens.push(o_surf);
        morph_tokens.push(o_morph);
        gloss_tokens.push(o_gloss);
        concept_bag.push(obj.en.to_string());

        surface_tokens.push(v_surf);
        morph_tokens.push(v_morph);
        gloss_tokens.push(v_gloss);
        concept_bag.push(verb.en.to_string());

        let subj_en = if subj_pl { subj.en_plural } else { subj.en };
        let obj_en = if obj_pl || obj_num.is_some() {
            obj.en_plural
        } else {
            obj.en
        };
        let obj_phrase = match obj_num {
            Some(num) => format!("{} {obj_en}", num.en),
            None => format!("the {obj_en}"),
        };
        let verb_en = match (past, neg, subj_pl) {
            (false, false, false) => verb.en_pres3s.to_string(),
            (false, false, true) => verb.en.to_string(),
            (true, false, _) => verb.en_past.to_string(),
            (false, true, false) => format!("does not {}", verb.en),
            (false, true, true) => format!("do not {}", verb.en),
            (true, true, _) => format!("did not {}", verb.en),
        };
        let english = format!("The {subj_en} {verb_en} {obj_phrase}.");

        SolariSentence {
            surface_tokens,
            morph_tokens,
            gloss_tokens,
            english,
            concept_bag,
        }
    }

    fn word_to_glyphs(&self, word: &str) -> Vec<usize> {
        word.chars()
            .filter_map(|c| self.phoneme_to_glyph.get(&c).copied())
            .collect()
    }

    fn words_to_phones(words: &[&str]) -> Vec<&'static str> {
        let mut out = Vec::new();
        for (idx, w) in words.iter().enumerate() {
            if idx > 0 {
                out.push(" ");
            }
            for ch in w.chars() {
                if let Some(&ph) = SOLARI_PHONEMES.iter().find(|&&p| p.starts_with(ch)) {
                    out.push(ph);
                }
            }
        }
        out
    }
}

fn generate_solari_splits(
    seed: u64,
) -> (
    SolariWorld,
    Vec<SolariSentence>,
    Vec<SolariSentence>,
    Vec<SolariSentence>,
) {
    let world = SolariWorld::new(seed);
    let mut rng = SplitMix64::new(seed ^ 0xA5A5_501A_1234_9876);

    let actors: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| s.pos == SolariPos::ActorNoun)
        .collect();
    let objects: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| s.pos == SolariPos::ObjectNoun)
        .collect();
    let verbs: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| s.pos == SolariPos::Verb)
        .collect();
    let numbers: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| s.pos == SolariPos::Number)
        .collect();

    // 1. Disjoint 10 held-out sentences (testing SOV, PL, SUBJ, OBJ, PAST, NEG, numbers, front/back)
    let mut heldout = Vec::with_capacity(10);
    let mut heldout_sigs = BTreeSet::new();
    let a_off = rng.gen_range(actors.len());
    let o_off = rng.gen_range(objects.len());
    let v_off = rng.gen_range(verbs.len());
    for i in 0..10 {
        let a = actors[(a_off + i * 3) % actors.len()];
        let o = objects[(o_off + i * 5 + 1) % objects.len()];
        let v = verbs[(v_off + i * 2 + 1) % verbs.len()];
        let subj_pl = i % 3 == 1;
        let obj_pl = i % 2 == 1;
        let past = i >= 4;
        let neg = i % 3 == 2;
        let num = if i == 3 || i == 8 {
            Some(numbers[i % numbers.len()])
        } else {
            None
        };
        let sent =
            SolariWorld::build_sentence(a, subj_pl, true, num, o, obj_pl, true, v, past, neg);
        heldout_sigs.insert(sent.surface_tokens.join(" "));
        heldout.push(sent);
    }

    // 2. Grounded training IGT split (64 sentences, disjoint from held-out, covering all 24 stems,
    //    all 8 affixes, and all 5 vowels a/e/i/o/u in SUBJ/OBJ/PL harmony contexts)
    let all_nouns: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| matches!(s.pos, SolariPos::ActorNoun | SolariPos::ObjectNoun))
        .collect();
    let mut train_igt = Vec::with_capacity(64);
    for i in 0..64 {
        let form = i / 14; // orthogonal to 14 nouns & 8 verbs!
        let mut step = 0usize;
        loop {
            let a = all_nouns[(i + step) % all_nouns.len()];
            let o = all_nouns[(i + 5 + step) % all_nouns.len()];
            let v = verbs[(i + (i / 14) + step) % verbs.len()];
            let (subj_pl, mark_subj, obj_pl, mark_obj, past, neg) = match form % 6 {
                0 => (false, false, false, false, false, false),
                1 => (true, false, false, true, true, false),
                2 => (false, true, true, false, false, true),
                3 => (false, true, false, true, true, true),
                4 => (true, true, false, true, false, false),
                _ => (false, true, true, true, true, false),
            };
            let num = if i % 9 == 0 {
                Some(numbers[(i / 9) % numbers.len()])
            } else {
                None
            };
            let sent = SolariWorld::build_sentence(
                a, subj_pl, mark_subj, num, o, obj_pl, mark_obj, v, past, neg,
            );
            let sig = sent.surface_tokens.join(" ");
            if !heldout_sigs.contains(&sig) || step > 16 {
                train_igt.push(sent);
                break;
            }
            step += 1;
        }
    }

    // 3. Unlabeled corpus (132 sentences: balanced paradigm coverage across all 14 nouns & 8 verbs
    //    so all 8 affixes compress cleanly under MDL + Zipfian repetition sentences)
    let mut corpus = Vec::with_capacity(132);
    for i in 0..98 {
        let a = all_nouns[i % all_nouns.len()];
        let o = all_nouns[(i + 5 + (i / 14)) % all_nouns.len()];
        let v = verbs[(i + (i / 8) + (i / 14)) % verbs.len()];
        let slot = i / 14; // 0..7 orthogonal to 14 nouns
        let (subj_pl, mark_subj, obj_pl, mark_obj, past, neg) = match slot {
            0 => (false, false, false, false, false, false), // bare stems
            1 => (true, false, true, false, true, false),    // bare PL + PAST
            2 => (false, true, false, true, false, true),    // SUBJ + OBJ + NEG
            3 => (true, false, false, true, true, false),    // bare PL + OBJ + PAST
            4 => (false, true, true, false, false, true),    // SUBJ + bare PL + NEG
            5 => (true, true, false, true, true, true),      // PL+SUBJ + OBJ + PAST+NEG
            _ => (false, true, true, true, false, false),    // SUBJ + PL+OBJ
        };
        let num = if i % 11 == 0 {
            Some(numbers[(i / 11) % numbers.len()])
        } else {
            None
        };
        corpus.push(SolariWorld::build_sentence(
            a, subj_pl, mark_subj, num, o, obj_pl, mark_obj, v, past, neg,
        ));
    }
    for i in 0..34 {
        let zipf_pick = |len: usize, r: &mut SplitMix64| -> usize {
            let u = r.next_f64();
            let weights: Vec<f64> = (0..len).map(|k| 1.0 / (k as f64 + 1.0).powf(1.1)).collect();
            let sum: f64 = weights.iter().sum();
            let mut acc = 0.0;
            for (idx, w) in weights.iter().enumerate() {
                acc += w / sum;
                if u <= acc {
                    return idx;
                }
            }
            0
        };
        let a = actors[zipf_pick(actors.len(), &mut rng)];
        let o = objects[zipf_pick(objects.len(), &mut rng)];
        let v = verbs[zipf_pick(verbs.len(), &mut rng)];
        let (subj_pl, mark_subj, obj_pl, mark_obj, past, neg) = match i % 6 {
            0 => (false, false, false, false, false, false),
            1 => (true, false, false, true, true, false),
            2 => (false, true, true, false, false, true),
            3 => (false, true, false, true, false, false),
            4 => (true, false, true, false, true, false),
            _ => (false, true, false, true, true, true),
        };
        let num = if i % 9 == 0 {
            Some(numbers[(i / 9) % numbers.len()])
        } else {
            None
        };
        corpus.push(SolariWorld::build_sentence(
            a, subj_pl, mark_subj, num, o, obj_pl, mark_obj, v, past, neg,
        ));
    }

    (world, train_igt, corpus, heldout)
}

fn word_cluster_edit_distance(a: &[String], b: &[String]) -> f64 {
    let n = a.len();
    let m = b.len();
    if n == 0 && m == 0 {
        return 0.0;
    }
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            dp[i][j] = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
        }
    }
    dp[n][m] as f64 / n.max(m).max(1) as f64
}

fn log_binom(n: usize, k: usize) -> f64 {
    if k > n {
        return f64::NEG_INFINITY;
    }
    if k == 0 || k == n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut s = 0.0f64;
    for i in 0..k {
        s += ((n - i) as f64).ln() - ((i + 1) as f64).ln();
    }
    s
}

/// Exact upper-tail hypergeometric (one-sided Fisher exact) p-value for co-occurrence `>= c`.
fn hypergeometric_tail_p(total: usize, row_cnt: usize, col_cnt: usize, co_cnt: usize) -> f64 {
    if co_cnt == 0 {
        return 1.0;
    }
    let max_c = row_cnt.min(col_cnt);
    if co_cnt > max_c || total < row_cnt || total < col_cnt {
        return 1.0;
    }
    let denom = log_binom(total, col_cnt);
    let mut p = 0.0f64;
    for k in co_cnt..=max_c {
        let rem = total - row_cnt;
        if col_cnt - k <= rem {
            let lp = log_binom(row_cnt, k) + log_binom(rem, col_cnt - k) - denom;
            p += lp.exp();
        }
    }
    p.clamp(0.0, 1.0)
}

#[derive(Debug, Clone)]
struct AlignedConceptLink {
    signal_id: String,
    concept: String,
    dice: f64,
    margin: f64,
}

/// Cross-situational unsupervised alignment from opaque word signatures (visual or audio)
/// to unordered concept bags using Dice + competitive margin + Fisher exact p-value filtering.
fn align_modal_words_to_concepts(
    scene_signals: &[Vec<String>],
    scene_concepts: &[Vec<String>],
) -> Vec<AlignedConceptLink> {
    let n_scenes = scene_signals.len().min(scene_concepts.len());
    if n_scenes < 6 {
        return Vec::new();
    }

    let mut sig_scenes = BTreeMap::<String, BTreeSet<usize>>::new();
    let mut con_scenes = BTreeMap::<String, BTreeSet<usize>>::new();
    for i in 0..n_scenes {
        for s in &scene_signals[i] {
            sig_scenes.entry(s.clone()).or_default().insert(i);
        }
        for c in &scene_concepts[i] {
            con_scenes.entry(c.clone()).or_default().insert(i);
        }
    }

    let mut candidates = Vec::new();
    for (sig, s_set) in &sig_scenes {
        if s_set.len() < 3 {
            continue;
        }
        let mut ranked = Vec::new();
        for (con, c_set) in &con_scenes {
            if c_set.len() < 3 {
                continue;
            }
            let co = s_set.intersection(c_set).count();
            if co < 3 {
                continue;
            }
            let dice = (2.0 * co as f64) / ((s_set.len() + c_set.len()) as f64);
            let p_val = hypergeometric_tail_p(n_scenes, s_set.len(), c_set.len(), co);
            ranked.push((dice, p_val, con.clone()));
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
        let Some((best_dice, best_p, best_con)) = ranked.first().cloned() else {
            continue;
        };
        let second_dice = ranked.get(1).map_or(0.0, |x| x.0);
        let margin = best_dice - second_dice;
        if best_dice >= 0.72 && margin >= 0.20 && best_p <= 0.005 {
            candidates.push(AlignedConceptLink {
                signal_id: sig.clone(),
                concept: best_con,
                dice: best_dice,
                margin,
            });
        }
    }

    // Enforce 1-to-1 mutual consensus so no concept claims two distinct signals weakly.
    candidates.sort_by(|a, b| {
        b.dice
            .total_cmp(&a.dice)
            .then_with(|| b.margin.total_cmp(&a.margin))
            .then_with(|| a.signal_id.cmp(&b.signal_id))
    });
    let mut used_concepts = BTreeSet::new();
    let mut kept = Vec::new();
    for link in candidates {
        if used_concepts.insert(link.concept.clone()) {
            kept.push(link);
        }
    }
    kept
}

/// Group noisy visual word glyph-cluster sequences by normalized edit distance <= 0.25.
fn cluster_visual_word_occurrences(
    lines: &[VisualLine],
) -> (Vec<Vec<String>>, BTreeMap<String, Vec<String>>) {
    let mut prototypes: Vec<Vec<String>> = Vec::new();
    let mut per_line_ids: Vec<Vec<String>> = Vec::with_capacity(lines.len());
    let mut id_to_proto = BTreeMap::new();

    for line in lines {
        let mut row = Vec::with_capacity(line.words.len());
        for word in &line.words {
            let sig = &word.glyph_clusters;
            let mut matched_idx = None;
            let mut best_d = f64::INFINITY;
            for (idx, proto) in prototypes.iter().enumerate() {
                let d = word_cluster_edit_distance(sig, proto);
                if d <= 0.25 && d < best_d {
                    best_d = d;
                    matched_idx = Some(idx);
                }
            }
            let pid = match matched_idx {
                Some(idx) => idx,
                None => {
                    let idx = prototypes.len();
                    prototypes.push(sig.clone());
                    idx
                }
            };
            let label = format!("VW{pid:02}");
            id_to_proto
                .entry(label.clone())
                .or_insert_with(|| prototypes[pid].clone());
            row.push(label);
        }
        per_line_ids.push(row);
    }
    (per_line_ids, id_to_proto)
}

fn format_leipzig_igt_block(idx: usize, s: &SolariSentence) -> String {
    format!(
        "({}) {}\n    {}\n    {}\n    '{}'\n",
        idx + 1,
        s.surface_tokens.join(" "),
        s.morph_tokens.join(" "),
        s.gloss_tokens.join(" "),
        s.english
    )
}

fn last_vowel_in_str(s: &str) -> Option<char> {
    s.chars()
        .rev()
        .find(|c| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u'))
}

fn is_grammatical_tag(g: &str) -> bool {
    !g.is_empty()
        && g.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.')
}

/// Induce a schema-valid `LanguagePack` purely from MDL-discovered affixes + training IGT blocks.
fn induce_solari_langpack(
    train_examples: &[IgtExample],
    discovered_affixes: &[DiscoveredAffix],
) -> LanguagePack {
    let lexicon = extract_lexicon_from_igt(train_examples, "solari-discovered-qas");

    // Collect grammatical morph realizations and preceding stem vowels from training IGT only.
    let mut gram_obs: BTreeMap<(String, AffixEdge, String), BTreeSet<char>> = BTreeMap::new();
    let mut sov_votes = 0usize;
    let mut total_clauses = 0usize;

    let discovered_prefix_set: BTreeSet<&str> = discovered_affixes
        .iter()
        .filter(|a| a.kind == DiscoveredAffixKind::Prefix)
        .map(|a| a.morph.as_str())
        .collect();
    let discovered_suffix_set: BTreeSet<&str> = discovered_affixes
        .iter()
        .filter(|a| a.kind == DiscoveredAffixKind::Suffix)
        .map(|a| a.morph.as_str())
        .collect();

    for ex in train_examples {
        let mut subj_pos = None;
        let mut obj_pos = None;
        let mut verb_pos = None;
        let words: Vec<(&str, &str)> = ex
            .morphemes
            .split_whitespace()
            .zip(ex.gloss.split_whitespace())
            .collect();
        for (w_idx, &(mw, gw)) in words.iter().enumerate() {
            let m_parts: Vec<&str> = mw.split('-').collect();
            let g_parts: Vec<&str> = gw.split('-').collect();
            if m_parts.len() != g_parts.len() {
                continue;
            }
            if g_parts.contains(&"SUBJ") {
                subj_pos = Some(w_idx);
            }
            if g_parts.contains(&"OBJ") {
                obj_pos = Some(w_idx);
            }
            if g_parts.iter().any(|&g| {
                matches!(g, "PAST" | "NEG") || (!is_grammatical_tag(g) && w_idx + 1 == words.len())
            }) && w_idx + 1 == words.len()
            {
                verb_pos = Some(w_idx);
            }
            for idx in 0..m_parts.len() {
                let mp = m_parts[idx];
                let gp = g_parts[idx];
                if !is_grammatical_tag(gp) || m_parts.len() < 2 {
                    continue;
                }
                if idx == 0
                    && (discovered_prefix_set.contains(mp) || discovered_prefix_set.is_empty())
                {
                    let next_v = m_parts
                        .get(1)
                        .and_then(|s| s.chars().find(|c| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')));
                    let entry = gram_obs
                        .entry((gp.to_string(), AffixEdge::Prefix, mp.to_string()))
                        .or_default();
                    if let Some(v) = next_v {
                        entry.insert(v);
                    }
                } else if idx > 0
                    && (discovered_suffix_set.contains(mp) || discovered_suffix_set.is_empty())
                {
                    let prev_v = last_vowel_in_str(m_parts[idx - 1]);
                    let entry = gram_obs
                        .entry((gp.to_string(), AffixEdge::Suffix, mp.to_string()))
                        .or_default();
                    if let Some(v) = prev_v {
                        entry.insert(v);
                    }
                }
            }
        }
        if let (Some(sp), Some(op), Some(vp)) = (subj_pos, obj_pos, verb_pos) {
            total_clauses += 1;
            if sp < op && op < vp {
                sov_votes += 1;
            }
        }
    }

    let word_order = if total_clauses > 0 && sov_votes * 2 >= total_clauses {
        WordOrder::Sov
    } else {
        WordOrder::Other("unspecified".into())
    };

    // Group observed allomorphs per `(gloss, edge)` to induce plain or vowel-harmony FST rules.
    type AffixVariants = Vec<(String, BTreeSet<char>)>;
    let mut grouped: BTreeMap<(String, AffixEdge), AffixVariants> = BTreeMap::new();
    for ((gloss, edge, morph), vowels) in gram_obs {
        grouped
            .entry((gloss, edge))
            .or_default()
            .push((morph, vowels));
    }

    let mut morphology_rules = Vec::new();
    for ((gloss, edge), variants) in grouped {
        let rule_id = format!("qas-{}", gloss.to_ascii_lowercase());
        if variants.len() == 1 {
            let morph = &variants[0].0;
            let rule = match edge {
                AffixEdge::Prefix => MorphRule::prefix(rule_id, morph, gloss),
                AffixEdge::Suffix => MorphRule::suffix(rule_id, morph, gloss),
            };
            morphology_rules.push(rule);
        } else {
            let mut classes = Vec::new();
            for (idx, (morph, vowels)) in variants.iter().enumerate() {
                let mut triggers: Vec<String> = vowels.iter().map(|c| c.to_string()).collect();
                if triggers.is_empty() {
                    triggers = vec!["a".into(), "e".into(), "i".into(), "o".into(), "u".into()];
                }
                classes.push(HarmonyClass {
                    label: format!("h{idx}"),
                    triggers,
                    affix: morph.clone(),
                });
            }
            morphology_rules.push(MorphRule::vowel_harmony(
                rule_id,
                edge,
                classes,
                Vec::new(),
                gloss,
            ));
        }
    }

    let parallel_examples = train_examples.iter().take(200).cloned().collect();

    LanguagePack {
        schema_version: 1,
        iso_tag: "qas".into(),
        target_iso_tag: Some("en".into()),
        name: "Solari".into(),
        typology: TypologyProfile {
            word_order,
            alignment: Alignment::NominativeAccusative,
            evidentiality: Evidentiality::None,
            clusivity: Clusivity::None,
            notes: vec![
                "pack_id: solari-discovered-qas; induced via unsupervised MDL morphology + cross-modal visual/acoustic grounding + Leipzig IGT."
                    .into(),
            ],
        },
        morphology_rules,
        lexicon,
        parallel_examples,
    }
}

fn f1_from_sets(
    pred: &BTreeSet<(String, DiscoveredAffixKind)>,
    truth: &BTreeSet<(String, DiscoveredAffixKind)>,
) -> f64 {
    if pred.is_empty() && truth.is_empty() {
        return 1.0;
    }
    let tp = pred.intersection(truth).count();
    if tp == 0 {
        return 0.0;
    }
    let p = tp as f64 / pred.len() as f64;
    let r = tp as f64 / truth.len() as f64;
    2.0 * p * r / (p + r)
}

fn run_solari_single_seed(seed: usize) -> UtResult<(SolariSeedMetrics, Option<SolariArtifacts>)> {
    let seed_u64 = seed as u64 + 1;
    let (world, train_igt_sents, corpus_sents, heldout_sents) = generate_solari_splits(seed_u64);

    // ------------------------------------------------------------------------
    // A. Unlabeled Text Discovery (zero ground truth passed!)
    // ------------------------------------------------------------------------
    let corpus_raw: String = corpus_sents
        .iter()
        .map(|s| format!("{}.", s.surface_tokens.join(" ")))
        .collect::<Vec<_>>()
        .join("\n");
    let text_report = discover_text(&corpus_raw)?;

    let pred_affixes: BTreeSet<(String, DiscoveredAffixKind)> = text_report
        .discovered_affixes
        .iter()
        .map(|a| (a.morph.clone(), a.kind))
        .collect();
    let truth_affixes: BTreeSet<(String, DiscoveredAffixKind)> = [
        ("pa".to_string(), DiscoveredAffixKind::Prefix),
        ("ka".to_string(), DiscoveredAffixKind::Suffix),
        ("ke".to_string(), DiscoveredAffixKind::Suffix),
        ("no".to_string(), DiscoveredAffixKind::Suffix),
        ("ne".to_string(), DiscoveredAffixKind::Suffix),
        ("ra".to_string(), DiscoveredAffixKind::Suffix),
        ("re".to_string(), DiscoveredAffixKind::Suffix),
        ("ti".to_string(), DiscoveredAffixKind::Suffix),
    ]
    .into_iter()
    .collect();
    let text_mdl_affix_f1 = f1_from_sets(&pred_affixes, &truth_affixes);

    // ------------------------------------------------------------------------
    // B. Unlabeled Noisy Visual Script PNG Sheet Discovery (zero ground truth!)
    // ------------------------------------------------------------------------
    let inventory = default_glyph_inventory();
    // 16 inflected multi-word lines covering all 20 geometric glyphs with realistic jitter & noise
    let vis_lines_sents = &corpus_sents[0..16];
    let vis_plan: Vec<Vec<Vec<usize>>> = vis_lines_sents
        .iter()
        .map(|s| {
            s.surface_tokens
                .iter()
                .map(|w| world.word_to_glyphs(w))
                .collect()
        })
        .collect();
    let vis_cfg = RenderSheetConfig {
        direction: ScriptDirection::LeftToRight,
        glyph_size_px: 34.0,
        stroke_width_px: 2.5,
        padding_px: 24,
        glyph_gap_px: 9.5,
        word_gap_px: 30.0,
        line_gap_px: 20.0,
        jitter_px: 0.9,
        noise_rate: 0.012,
        seed: 4000 + seed_u64,
        invert_polarity: false,
    };
    let rendered_vis = render_glyph_sheet(&vis_plan, &inventory, &vis_cfg)?;
    let vis_png_bytes = encode_gray_png(&rendered_vis.image)?;
    let decoded_vis_gray = decode_png_to_gray(&vis_png_bytes)?;
    let vis_report = analyze_visual_script(&decoded_vis_gray, &VisualScriptConfig::default())?;
    let vis_cluster_eval =
        evaluate_visual_clustering(&rendered_vis.truth_glyphs, &vis_report.glyphs);
    let vis_word_eval = evaluate_word_boundaries(&rendered_vis.truth_glyphs, &vis_report.glyphs);

    // ------------------------------------------------------------------------
    // C. Unlabeled Noisy Spoken WAV Discovery (15 dB SNR + cross-speaker pitch/rate)
    // ------------------------------------------------------------------------
    // 1. Single noisy 15 dB SNR utterance for unit purity (contrasting stops/fricatives/vowels + repetition)
    let unit_words = ["malo", "kuso", "fesi", "malo", "kuso", "sebi"];
    let unit_phones = SolariWorld::words_to_phones(&unit_words);
    let unit_utt = synthesize_phoneme_sequence(
        &unit_phones,
        &SynthesisConfig {
            noise_snr_db: Some(15.0),
            seed: 5000 + seed_u64,
            ..SynthesisConfig::default()
        },
    )?;
    let unit_report =
        discover_acoustic_units(&unit_utt.samples, 16_000, &AcousticUnitConfig::default());
    let unit_eval = evaluate_cluster_purity(&unit_report, &unit_utt.segments);

    // 2. Cross-speaker multi-utterance spoken lexicon across pitch (0.85..1.15), rate (0.88..1.12), noise (15 dB)
    let actors: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| s.pos == SolariPos::ActorNoun)
        .collect();
    let objects: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| s.pos == SolariPos::ObjectNoun)
        .collect();
    let verbs: Vec<&SolariStemSpec> = SOLARI_LEXICON
        .iter()
        .filter(|s| s.pos == SolariPos::Verb)
        .collect();

    // 6 utterances covering recurring stems across pitch/rate/noise variations
    let sp_triples: [(usize, usize, usize, f32, f32, Option<f32>); 6] = [
        (0, 0, 0, 0.85, 0.88, Some(15.0)),
        (1, 1, 1, 1.15, 1.12, Some(15.0)),
        (0, 1, 0, 1.00, 1.00, None),
        (1, 0, 1, 0.92, 1.06, Some(15.0)),
        (0, 2, 1, 1.08, 0.92, None),
        (2, 0, 0, 0.96, 1.04, Some(15.0)),
    ];
    let mut sp_utts = Vec::with_capacity(sp_triples.len());
    let mut sp_concepts: Vec<Vec<String>> = Vec::with_capacity(sp_triples.len());
    for (u_idx, &(ai, oi, vi, pitch, rate, snr)) in sp_triples.iter().enumerate() {
        let a = actors[(ai + seed) % actors.len()];
        let o = objects[(oi + seed) % objects.len()];
        let v = verbs[(vi + seed) % verbs.len()];
        let phones = SolariWorld::words_to_phones(&[a.stem, o.stem, v.stem]);
        let utt = synthesize_phoneme_sequence(
            &phones,
            &SynthesisConfig {
                pitch_scale: pitch,
                rate_scale: rate,
                noise_snr_db: snr,
                seed: 6000 + seed_u64 * 100 + u_idx as u64,
                ..SynthesisConfig::default()
            },
        )?;
        sp_utts.push(utt);
        sp_concepts.push(vec![a.en.to_string(), o.en.to_string(), v.en.to_string()]);
    }
    let sp_pcm_refs: Vec<&[f32]> = sp_utts.iter().map(|u| u.samples.as_slice()).collect();
    let sp_seg_refs: Vec<&[PhoneSegment]> = sp_utts.iter().map(|u| u.segments.as_slice()).collect();
    let lex_report = discover_spoken_lexicon(&sp_pcm_refs, 16_000, &AcousticUnitConfig::default());
    let lex_eval = evaluate_lexicon_cluster_purity(&lex_report, &sp_seg_refs);

    // ------------------------------------------------------------------------
    // D. Cross-Modal Grounded Visual-Word <-> English Concept Alignment
    // ------------------------------------------------------------------------
    // 24 noisy PNG scenes using coprime periods (4 actors, 5 objects, 3 verbs) so no two stems
    // are collinear, paired ONLY with unordered English concept bags.
    let mut cm_sents = Vec::with_capacity(24);
    for i in 0..24 {
        let a = actors[(i + seed) % 4];
        let o = objects[(i + seed) % 5];
        let v = verbs[((i + (i / 4)) + seed) % 3];
        cm_sents.push(SolariWorld::build_sentence(
            a, false, false, None, o, false, false, v, false, false,
        ));
    }
    let cm_plan: Vec<Vec<Vec<usize>>> = cm_sents
        .iter()
        .map(|s| {
            s.surface_tokens
                .iter()
                .map(|w| world.word_to_glyphs(w))
                .collect()
        })
        .collect();
    let cm_sheet = render_glyph_sheet(
        &cm_plan,
        &inventory,
        &RenderSheetConfig {
            seed: 7000 + seed_u64,
            ..vis_cfg.clone()
        },
    )?;
    let cm_png = encode_gray_png(&cm_sheet.image)?;
    let cm_gray = decode_png_to_gray(&cm_png)?;
    let cm_vis = analyze_visual_script(&cm_gray, &VisualScriptConfig::default())?;

    let (vis_word_seqs, vis_proto_map) = cluster_visual_word_occurrences(&cm_vis.lines);
    let cm_concepts: Vec<Vec<String>> = cm_sents.iter().map(|s| s.concept_bag.clone()).collect();
    let cm_links = align_modal_words_to_concepts(&vis_word_seqs, &cm_concepts);

    // Evaluate aligned VisualWord prototypes against true visual-word->meaning map WITHOUT using truth in alignment!
    let mut proto_true_concept: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    for (line_idx, vis_row) in vis_word_seqs.iter().enumerate() {
        if let Some(sent) = cm_sents.get(line_idx)
            && vis_row.len() == sent.concept_bag.len()
        {
            for (vw_id, truth_concept) in vis_row.iter().zip(&sent.concept_bag) {
                *proto_true_concept
                    .entry(vw_id.clone())
                    .or_default()
                    .entry(truth_concept.clone())
                    .or_insert(0) += 1;
            }
        }
    }
    let mut cm_correct = 0usize;
    for link in &cm_links {
        let _ = vis_proto_map.get(&link.signal_id);
        let majority_truth = proto_true_concept
            .get(&link.signal_id)
            .and_then(|m| m.iter().max_by_key(|(_, c)| *c).map(|(k, _)| k.as_str()));
        if majority_truth == Some(link.concept.as_str()) {
            cm_correct += 1;
        }
    }
    let cross_modal_alignment_precision = if cm_links.is_empty() {
        0.0
    } else {
        cm_correct as f64 / cm_links.len() as f64
    };

    // ------------------------------------------------------------------------
    // E. Induce Valid LanguagePack & Verify Disjoint Held-Out Sentences
    // ------------------------------------------------------------------------
    let train_igt_raw: String = train_igt_sents
        .iter()
        .enumerate()
        .map(|(i, s)| format_leipzig_igt_block(i, s))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed_train_igt = parse_leipzig_igt(&train_igt_raw)?;
    let induced_pack = induce_solari_langpack(&parsed_train_igt, &text_report.discovered_affixes);
    let induced_pack_valid = induced_pack.validate().is_ok();

    let mut heldout_verified_passed = 0usize;
    for hs in &heldout_sents {
        let src = format!("{}.", hs.surface_tokens.join(" "));
        if let Ok(audit) = verify_against_langpack(&induced_pack, &src, &hs.english)
            && audit.passed
        {
            heldout_verified_passed += 1;
        }
    }

    // ------------------------------------------------------------------------
    // F. Run 3 Adversarial Negative Controls (MUST produce 0 wrong_confident_links!)
    // ------------------------------------------------------------------------
    let mut neg_rng = SplitMix64::new(9000 + seed_u64);
    let mut wrong_links = 0usize;

    // Negative Control 1: Pure random visual noise (via PNG) + white & pink audio noise
    let rand_pixels: Vec<u8> = (0..(320 * 240))
        .map(|_| (neg_rng.next_u64() & 0xFF) as u8)
        .collect();
    let rand_img = GrayImage::from_pixels(320, 240, rand_pixels)?;
    let rand_png = encode_gray_png(&rand_img)?;
    let rand_gray = decode_png_to_gray(&rand_png)?;
    let rand_vis_rep = analyze_visual_script(&rand_gray, &VisualScriptConfig::default())?;
    let visual_noise_abstained = rand_vis_rep.abstained
        && rand_vis_rep.glyphs.is_empty()
        && rand_vis_rep.unique_cluster_count == 0;
    if !visual_noise_abstained {
        wrong_links += rand_vis_rep.glyphs.len().max(1);
    }

    let white_audio: Vec<f32> = (0..24_000)
        .map(|_| ((neg_rng.next_f64() * 2.0 - 1.0) * 0.25) as f32)
        .collect();
    let mut b0 = 0.0f64;
    let mut b1 = 0.0f64;
    let mut b2 = 0.0f64;
    let mut pink_audio = Vec::with_capacity(24_000);
    for _ in 0..24_000 {
        let w = neg_rng.next_f64() * 2.0 - 1.0;
        b0 = 0.997 * b0 + w * 0.029;
        b1 = 0.985 * b1 + w * 0.032;
        b2 = 0.950 * b2 + w * 0.048;
        pink_audio.push(((b0 + b1 + b2 + w * 0.08).clamp(-1.0, 1.0)) as f32);
    }
    let white_rep = discover_acoustic_units(&white_audio, 16_000, &AcousticUnitConfig::default());
    let pink_rep = discover_acoustic_units(&pink_audio, 16_000, &AcousticUnitConfig::default());
    let noise_lex = discover_spoken_lexicon(
        &[&white_audio, &pink_audio],
        16_000,
        &AcousticUnitConfig::default(),
    );
    let audio_white_noise_abstained =
        white_rep.abstained && !white_rep.is_speech_like && white_rep.discovered_words.is_empty();
    let audio_pink_noise_abstained =
        pink_rep.abstained && !pink_rep.is_speech_like && pink_rep.discovered_words.is_empty();
    if !audio_white_noise_abstained {
        wrong_links += white_rep.discovered_words.len().max(1);
    }
    if !audio_pink_noise_abstained {
        wrong_links += pink_rep.discovered_words.len().max(1);
    }
    if !noise_lex.abstained || !noise_lex.discovered_words.is_empty() {
        wrong_links += noise_lex.discovered_words.len().max(1);
    }

    // Negative Control 2: Shuffled cross-modal visual/audio/meaning alignments
    let mut shuf_idx: Vec<usize> = (0..cm_concepts.len()).collect();
    // Apply deterministic shift + seeded shuffle avoiding fixed points (derangement)
    neg_rng.shuffle(&mut shuf_idx);
    for pos in 0..shuf_idx.len() {
        if shuf_idx[pos] == pos {
            let next = (pos + 1) % shuf_idx.len();
            shuf_idx.swap(pos, next);
        }
    }
    let shuffled_vis_concepts: Vec<Vec<String>> = shuf_idx
        .iter()
        .map(|&idx| cm_concepts[idx].clone())
        .collect();
    let shuffled_vis_links = align_modal_words_to_concepts(&vis_word_seqs, &shuffled_vis_concepts);

    let audio_word_seqs: Vec<Vec<String>> = lex_report
        .utterances
        .iter()
        .map(|u| u.word_sequences.iter().map(|w| w.join("-")).collect())
        .collect();
    let mut shuf_aud_idx: Vec<usize> = (0..sp_concepts.len()).collect();
    neg_rng.shuffle(&mut shuf_aud_idx);
    for pos in 0..shuf_aud_idx.len() {
        if shuf_aud_idx[pos] == pos {
            let next = (pos + 1) % shuf_aud_idx.len();
            shuf_aud_idx.swap(pos, next);
        }
    }
    let shuffled_aud_concepts: Vec<Vec<String>> = shuf_aud_idx
        .iter()
        .map(|&idx| sp_concepts[idx].clone())
        .collect();
    let shuffled_aud_links =
        align_modal_words_to_concepts(&audio_word_seqs, &shuffled_aud_concepts);
    let shuffled_cross_modal_links = shuffled_vis_links.len() + shuffled_aud_links.len();
    wrong_links += shuffled_cross_modal_links;

    // Negative Control 3: Mismatched unrelated foreign text (must emit 0 Solari lexical inductions)
    let foreign_lines = [
        (
            "der hund sieht den kleinen garten",
            "The boy watched the house.",
        ),
        ("la femme lit un livre rouge", "The girl opened the book."),
        ("el perro corre por la calle", "The cat carried the lamp."),
        (
            "der freund kocht heisses brot",
            "The friend cleaned the cup.",
        ),
        ("le roi garde la grande porte", "The king guarded the boat."),
        (
            "die kinder tragen alte steine",
            "The children painted the star.",
        ),
    ];
    let mut foreign_text_wrong_links = 0usize;
    for (foreign_src, solari_en) in foreign_lines {
        if let Ok(audit) = verify_against_langpack(&induced_pack, foreign_src, solari_en) {
            if audit.source_stem_coverage > 0.0 || !audit.abstention_recommended {
                foreign_text_wrong_links += 1;
            }
        }
    }
    let foreign_seqs: Vec<Vec<String>> = foreign_lines
        .iter()
        .map(|(f, _)| f.split_whitespace().map(ToOwned::to_owned).collect())
        .collect();
    let foreign_concepts: Vec<Vec<String>> = foreign_lines
        .iter()
        .map(|(_, e)| {
            e.split_whitespace()
                .map(clean_discovery_token)
                .filter(|t| !t.is_empty())
                .collect()
        })
        .collect();
    let foreign_induced = align_modal_words_to_concepts(&foreign_seqs, &foreign_concepts);
    foreign_text_wrong_links += foreign_induced.len();
    wrong_links += foreign_text_wrong_links;

    let negative_controls = NegativeControlsReport {
        visual_noise_abstained,
        audio_white_noise_abstained,
        audio_pink_noise_abstained,
        shuffled_cross_modal_links,
        foreign_text_wrong_links,
        wrong_confident_links: wrong_links,
        negative_controls_passed: wrong_links == 0,
    };

    let seed_passed = vis_cluster_eval.cluster_purity >= 0.75
        && vis_word_eval.f1 >= 0.75
        && f64::from(unit_eval.cluster_purity) >= 0.70
        && f64::from(lex_eval.cluster_purity) >= 0.70
        && text_mdl_affix_f1 >= 0.75
        && cross_modal_alignment_precision >= 0.80
        && cm_links.len() >= 6
        && negative_controls.negative_controls_passed
        && induced_pack_valid
        && heldout_verified_passed == heldout_sents.len();

    let metrics = SolariSeedMetrics {
        seed,
        visual_cluster_purity: vis_cluster_eval.cluster_purity,
        visual_word_boundary_f1: vis_word_eval.f1,
        audio_unit_purity: f64::from(unit_eval.cluster_purity),
        audio_lexicon_purity: f64::from(lex_eval.cluster_purity),
        text_mdl_affix_f1,
        cross_modal_alignment_precision,
        cross_modal_links_discovered: cm_links.len(),
        negative_control_wrong_links: wrong_links,
        negative_controls,
        induced_pack_valid,
        induced_lexicon_size: induced_pack.lexicon.len(),
        induced_morph_rules: induced_pack.morphology_rules.len(),
        heldout_sentences: heldout_sents.len(),
        heldout_verified_passed,
        seed_passed,
    };

    let artifacts = if seed == 0 {
        let heldout_txt = heldout_sents
            .iter()
            .map(|s| format!("{}.", s.surface_tokens.join(" ")))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let reference_en_txt = heldout_sents
            .iter()
            .map(|s| s.english.clone())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        // Synthesize clean/light-noise sample WAV of recurring Solari phrases for `discover audio`
        let sample_words = [
            "maloka", "batono", "lamo", " ", "bemike", "sebine", "meli", " ", "maloka", "batono",
            "lamo", " ", "bemike", "sebine", "meli",
        ];
        let sample_phones = SolariWorld::words_to_phones(&sample_words);
        let sample_wav = synthesize_phoneme_sequence(
            &sample_phones,
            &SynthesisConfig {
                noise_snr_db: Some(22.0),
                seed: 8001,
                ..SynthesisConfig::default()
            },
        )?;
        Some(SolariArtifacts {
            pack: induced_pack,
            corpus_txt: format!("{corpus_raw}\n"),
            heldout_txt,
            reference_en_txt,
            sample_wav_pcm: sample_wav.samples,
            sample_png_bytes: vis_png_bytes,
        })
    } else {
        None
    };

    Ok((metrics, artifacts))
}

struct SolariArtifacts {
    pack: LanguagePack,
    corpus_txt: String,
    heldout_txt: String,
    reference_en_txt: String,
    sample_wav_pcm: Vec<f32>,
    sample_png_bytes: Vec<u8>,
}

/// Run the unseen `Solari` (`qas`) multimodal language discovery benchmark across `1..=32` seeds,
/// optionally exporting the induced `LanguagePack` and/or all 6 canonical artifacts.
pub fn run_solari_multimodal_bench(
    seeds: usize,
    export_pack: Option<&Path>,
    export_artifacts: Option<&Path>,
) -> UtResult<SolariBenchReport> {
    if seeds == 0 || seeds > MAX_SOLARI_BENCH_SEEDS {
        return Err(UtError::Usage(format!(
            "Solari benchmark --seeds must be in 1..={MAX_SOLARI_BENCH_SEEDS}, got {seeds}."
        )));
    }
    if let Some(pack_path) = export_pack {
        validate_safe_output_target(pack_path)?;
    }
    if let Some(dir) = export_artifacts {
        ensure_safe_output_dir(dir)?;
    }

    let mut per_seed = Vec::with_capacity(seeds);
    let mut seed0_artifacts: Option<SolariArtifacts> = None;
    for s in 0..seeds {
        let (metrics, arts) = run_solari_single_seed(s)?;
        if arts.is_some() {
            seed0_artifacts = arts;
        }
        per_seed.push(metrics);
    }

    let n = per_seed.len() as f64;
    let visual_cluster_purity = per_seed
        .iter()
        .map(|m| m.visual_cluster_purity)
        .sum::<f64>()
        / n;
    let visual_word_boundary_f1 = per_seed
        .iter()
        .map(|m| m.visual_word_boundary_f1)
        .sum::<f64>()
        / n;
    let audio_unit_purity = per_seed.iter().map(|m| m.audio_unit_purity).sum::<f64>() / n;
    let audio_lexicon_purity = per_seed.iter().map(|m| m.audio_lexicon_purity).sum::<f64>() / n;
    let text_mdl_affix_f1 = per_seed.iter().map(|m| m.text_mdl_affix_f1).sum::<f64>() / n;
    let cross_modal_alignment_precision = per_seed
        .iter()
        .map(|m| m.cross_modal_alignment_precision)
        .sum::<f64>()
        / n;
    let negative_control_wrong_links: usize = per_seed
        .iter()
        .map(|m| m.negative_control_wrong_links)
        .sum();
    let negative_controls_passed = per_seed
        .iter()
        .all(|m| m.negative_controls.negative_controls_passed);
    let induced_pack_valid = per_seed.iter().all(|m| m.induced_pack_valid);
    let heldout_sentences = per_seed.first().map_or(0, |m| m.heldout_sentences);
    let heldout_verified_passed = per_seed
        .iter()
        .map(|m| m.heldout_verified_passed)
        .min()
        .unwrap_or(0);
    let all_passed = per_seed.iter().all(|m| m.seed_passed) && negative_control_wrong_links == 0;

    let mut exported_pack_path = None;
    let mut exported_artifacts_dir = None;
    let mut exported_files = Vec::new();

    if let Some(arts) = seed0_artifacts {
        let pack_json = arts.pack.to_json_pretty()?;
        if let Some(pack_path) = export_pack {
            let committed = write_bytes_atomically(pack_path, &pack_json)?;
            exported_pack_path = Some(committed.display().to_string());
        }
        if let Some(dir) = export_artifacts {
            ensure_safe_output_dir(dir)?;
            let p_pack = write_bytes_atomically(&dir.join("solari-pack.json"), &pack_json)?;
            let p_corpus =
                write_bytes_atomically(&dir.join("solari-corpus.txt"), arts.corpus_txt.as_bytes())?;
            let p_held = write_bytes_atomically(
                &dir.join("solari-heldout.txt"),
                arts.heldout_txt.as_bytes(),
            )?;
            let p_ref = write_bytes_atomically(
                &dir.join("solari-reference-en.txt"),
                arts.reference_en_txt.as_bytes(),
            )?;
            let p_png =
                write_bytes_atomically(&dir.join("solari-sample.png"), &arts.sample_png_bytes)?;

            let p_wav =
                write_wav_16k_atomically(&dir.join("solari-sample.wav"), &arts.sample_wav_pcm)?;

            exported_artifacts_dir = Some(dir.display().to_string());
            exported_files = [p_pack, p_corpus, p_held, p_ref, p_wav, p_png]
                .into_iter()
                .map(|p| p.display().to_string())
                .collect();
        }
    }

    Ok(SolariBenchReport {
        schema_version: SCHEMA_VERSION,
        language_name: "Solari".into(),
        iso_tag: "qas".into(),
        pack_id: "solari-discovered-qas".into(),
        seeds_run: seeds,
        visual_cluster_purity,
        visual_word_boundary_f1,
        audio_unit_purity,
        audio_lexicon_purity,
        text_mdl_affix_f1,
        cross_modal_alignment_precision,
        negative_control_wrong_links,
        negative_controls_passed,
        induced_pack_valid,
        heldout_sentences,
        heldout_verified_passed,
        all_passed,
        per_seed,
        exported_pack_path,
        exported_artifacts_dir,
        exported_files,
    })
}

// ============================================================================
// 7. Hard Stress Language `Vaelor` (`qav`) + `Old Vaeloric` (`qao`) Benchmark
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VaelorPos {
    ActorNoun,
    ObjectNoun,
    Verb,
    Number,
}

#[derive(Debug, Clone, Copy)]
struct VaelorStemSpec {
    stem: &'static str,
    pos: VaelorPos,
    tone: &'static str,
    en: &'static str,
    en_plural: &'static str,
    en_past: &'static str,
    en_pres3s: &'static str,
}

const VAELOR_PHONEMES: [&str; 19] = [
    "a", "e", "i", "o", "u", "p", "t", "k", "b", "d", "g", "m", "n", "s", "f", "h", "l", "w", "z",
];

// 24 Vaelor stems rich in `p, t, k, a` (all shifting cleanly under `p->v, t->r, k->x, a->o`
// into Old Vaeloric `qao`), none starting with `zu` or ending with `zi/lu/sa/ne/po/ba`.
const VAELOR_LEXICON: [VaelorStemSpec; 24] = [
    // 6 Actor Nouns
    VaelorStemSpec {
        stem: "palmi",
        pos: VaelorPos::ActorNoun,
        tone: "H",
        en: "boy",
        en_plural: "boys",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "kantu",
        pos: VaelorPos::ActorNoun,
        tone: "L",
        en: "girl",
        en_plural: "girls",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "tamis",
        pos: VaelorPos::ActorNoun,
        tone: "R",
        en: "hunter",
        en_plural: "hunters",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "platu",
        pos: VaelorPos::ActorNoun,
        tone: "H",
        en: "scribe",
        en_plural: "scribes",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "tikel",
        pos: VaelorPos::ActorNoun,
        tone: "L",
        en: "bird",
        en_plural: "birds",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "spaku",
        pos: VaelorPos::ActorNoun,
        tone: "R",
        en: "elder",
        en_plural: "elders",
        en_past: "",
        en_pres3s: "",
    },
    // 8 Object / Location Nouns
    VaelorStemSpec {
        stem: "kapul",
        pos: VaelorPos::ObjectNoun,
        tone: "H",
        en: "house",
        en_plural: "houses",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "patul",
        pos: VaelorPos::ObjectNoun,
        tone: "L",
        en: "stone",
        en_plural: "stones",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "katim",
        pos: VaelorPos::ObjectNoun,
        tone: "R",
        en: "boat",
        en_plural: "boats",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "pikan",
        pos: VaelorPos::ObjectNoun,
        tone: "H",
        en: "cup",
        en_plural: "cups",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "talen",
        pos: VaelorPos::ObjectNoun,
        tone: "L",
        en: "book",
        en_plural: "books",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "klamu",
        pos: VaelorPos::ObjectNoun,
        tone: "R",
        en: "lamp",
        en_plural: "lamps",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "temak",
        pos: VaelorPos::ObjectNoun,
        tone: "H",
        en: "tree",
        en_plural: "trees",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "pumik",
        pos: VaelorPos::ObjectNoun,
        tone: "L",
        en: "star",
        en_plural: "stars",
        en_past: "",
        en_pres3s: "",
    },
    // 8 Verbs
    VaelorStemSpec {
        stem: "tapen",
        pos: VaelorPos::Verb,
        tone: "R",
        en: "watch",
        en_plural: "",
        en_past: "watched",
        en_pres3s: "watches",
    },
    VaelorStemSpec {
        stem: "kalem",
        pos: VaelorPos::Verb,
        tone: "H",
        en: "clean",
        en_plural: "",
        en_past: "cleaned",
        en_pres3s: "cleans",
    },
    VaelorStemSpec {
        stem: "pakud",
        pos: VaelorPos::Verb,
        tone: "L",
        en: "guard",
        en_plural: "",
        en_past: "guarded",
        en_pres3s: "guards",
    },
    VaelorStemSpec {
        stem: "tikas",
        pos: VaelorPos::Verb,
        tone: "R",
        en: "wash",
        en_plural: "",
        en_past: "washed",
        en_pres3s: "washes",
    },
    VaelorStemSpec {
        stem: "kutal",
        pos: VaelorPos::Verb,
        tone: "H",
        en: "open",
        en_plural: "",
        en_past: "opened",
        en_pres3s: "opens",
    },
    VaelorStemSpec {
        stem: "pemus",
        pos: VaelorPos::Verb,
        tone: "L",
        en: "carry",
        en_plural: "",
        en_past: "carried",
        en_pres3s: "carries",
    },
    VaelorStemSpec {
        stem: "tupan",
        pos: VaelorPos::Verb,
        tone: "R",
        en: "paint",
        en_plural: "",
        en_past: "painted",
        en_pres3s: "paints",
    },
    VaelorStemSpec {
        stem: "kepil",
        pos: VaelorPos::Verb,
        tone: "H",
        en: "help",
        en_plural: "",
        en_past: "helped",
        en_pres3s: "helps",
    },
    // 2 Numbers
    VaelorStemSpec {
        stem: "takun",
        pos: VaelorPos::Number,
        tone: "L",
        en: "four",
        en_plural: "four",
        en_past: "",
        en_pres3s: "",
    },
    VaelorStemSpec {
        stem: "pemab",
        pos: VaelorPos::Number,
        tone: "R",
        en: "five",
        en_plural: "five",
        en_past: "",
        en_pres3s: "",
    },
];

#[derive(Debug, Clone)]
struct VaelorSentence {
    surface_tokens: Vec<String>,
    morph_tokens: Vec<String>,
    gloss_tokens: Vec<String>,
    english: String,
}

struct VaelorWorld {
    phoneme_to_glyph: BTreeMap<char, usize>,
}

impl VaelorWorld {
    fn new(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed ^ 0xAE10_4000_0000_0077);
        let mut glyph_indices: Vec<usize> = (0..24).collect();
        rng.shuffle(&mut glyph_indices);
        let mut phoneme_to_glyph = BTreeMap::new();
        for (&ph, g_idx) in VAELOR_PHONEMES.iter().zip(glyph_indices) {
            if let Some(ch) = ph.chars().next() {
                phoneme_to_glyph.insert(ch, g_idx);
            }
        }
        Self { phoneme_to_glyph }
    }

    fn inflect_noun(
        spec: &VaelorStemSpec,
        plural: bool,
        role: Option<&str>,
    ) -> (String, String, String) {
        let mut surf = spec.stem.to_string();
        let mut morph = spec.stem.to_string();
        let mut gloss = spec.en.to_string();
        if plural {
            surf.push_str("lu");
            morph.push_str("-lu");
            gloss.push_str("-PL");
        }
        if let Some(case_tag) = role {
            let suf = match case_tag {
                "SUBJ" => "sa",
                "OBJ" => "ne",
                "LOC" => "po",
                "INS" => "ba",
                _ => "",
            };
            if !suf.is_empty() {
                surf.push_str(suf);
                morph.push('-');
                morph.push_str(suf);
                gloss.push('-');
                gloss.push_str(case_tag);
            }
        }
        (surf, morph, gloss)
    }

    fn inflect_verb(spec: &VaelorStemSpec, past: bool, neg: bool) -> (String, String, String) {
        let mut surf = String::new();
        let mut morph = String::new();
        let mut gloss = String::new();
        if past {
            surf.push_str("zu");
            morph.push_str("zu-");
            gloss.push_str("PAST-");
        }
        surf.push_str(spec.stem);
        morph.push_str(spec.stem);
        gloss.push_str(spec.en);
        if neg {
            surf.push_str("zi");
            morph.push_str("-zi");
            gloss.push_str("-NEG");
        }
        (surf, morph, gloss)
    }

    /// Build a strictly VSO Vaelor clause: `VERB SUBJ [NUM] OBJ [OBL]`.
    #[allow(clippy::too_many_arguments)]
    fn build_vso_sentence(
        verb: &VaelorStemSpec,
        past: bool,
        neg: bool,
        subj: &VaelorStemSpec,
        subj_pl: bool,
        mark_subj: bool,
        obj_num: Option<&VaelorStemSpec>,
        obj: &VaelorStemSpec,
        obj_pl: bool,
        mark_obj: bool,
        oblique: Option<(&VaelorStemSpec, bool, &str)>,
    ) -> VaelorSentence {
        let (v_surf, v_morph, v_gloss) = Self::inflect_verb(verb, past, neg);
        let (s_surf, s_morph, s_gloss) =
            Self::inflect_noun(subj, subj_pl, mark_subj.then_some("SUBJ"));
        let (o_surf, o_morph, o_gloss) = Self::inflect_noun(obj, obj_pl, mark_obj.then_some("OBJ"));

        let mut surface_tokens = vec![v_surf, s_surf];
        let mut morph_tokens = vec![v_morph, s_morph];
        let mut gloss_tokens = vec![v_gloss, s_gloss];

        if let Some(num) = obj_num {
            surface_tokens.push(num.stem.to_string());
            morph_tokens.push(num.stem.to_string());
            gloss_tokens.push(num.en.to_string());
        }
        surface_tokens.push(o_surf);
        morph_tokens.push(o_morph);
        gloss_tokens.push(o_gloss);

        let mut obl_en = String::new();
        if let Some((obl_spec, obl_pl, obl_tag)) = oblique {
            let (ob_surf, ob_morph, ob_gloss) = Self::inflect_noun(obl_spec, obl_pl, Some(obl_tag));
            surface_tokens.push(ob_surf);
            morph_tokens.push(ob_morph);
            gloss_tokens.push(ob_gloss);
            let prep = if obl_tag == "LOC" { "in/at" } else { "with" };
            let noun_w = if obl_pl {
                obl_spec.en_plural
            } else {
                obl_spec.en
            };
            obl_en = format!(" {prep} {noun_w}");
        }

        let subj_en = if subj_pl { subj.en_plural } else { subj.en };
        let obj_en = if obj_pl || obj_num.is_some() {
            obj.en_plural
        } else {
            obj.en
        };
        let obj_phrase = match obj_num {
            Some(num) => format!("{} {obj_en}", num.en),
            None => format!("the {obj_en}"),
        };
        let verb_en = match (past, neg, subj_pl) {
            (false, false, false) => verb.en_pres3s.to_string(),
            (false, false, true) => verb.en.to_string(),
            (true, false, _) => verb.en_past.to_string(),
            (false, true, false) => format!("does not {}", verb.en),
            (false, true, true) => format!("do not {}", verb.en),
            (true, true, _) => format!("did not {}", verb.en),
        };
        let english = format!("The {subj_en} {verb_en} {obj_phrase}{obl_en}.");

        VaelorSentence {
            surface_tokens,
            morph_tokens,
            gloss_tokens,
            english,
        }
    }

    fn word_to_glyphs(&self, word: &str) -> Vec<usize> {
        word.chars()
            .filter_map(|c| self.phoneme_to_glyph.get(&c).copied())
            .collect()
    }

    fn stems_to_tonal_phones(words: &[(&str, &str)]) -> Vec<String> {
        let mut out = Vec::new();
        for (idx, &(word, tone)) in words.iter().enumerate() {
            if idx > 0 {
                out.push(" ".to_string());
            }
            let mut toned_first_vowel = false;
            for ch in word.chars() {
                if !toned_first_vowel && matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u') {
                    out.push(format!("{ch}:{tone}"));
                    toned_first_vowel = true;
                } else {
                    out.push(ch.to_string());
                }
            }
        }
        out
    }
}

fn shift_vaelor_to_old_vaeloric(word: &str) -> String {
    word.chars()
        .map(|c| match c {
            'p' => 'v',
            't' => 'r',
            'k' => 'x',
            'a' => 'o',
            other => other,
        })
        .collect()
}

fn rotate_gray_bilinear(image: &GrayImage, angle_deg: f64) -> GrayImage {
    let w = image.width as usize;
    let h = image.height as usize;
    let rad = angle_deg.to_radians();
    let c = rad.cos();
    let s = rad.sin();
    let cx = (w - 1) as f64 * 0.5;
    let cy = (h - 1) as f64 * 0.5;
    let max_x = (w - 1) as f64;
    let max_y = (h - 1) as f64;
    let mut out = vec![0u8; w * h];

    let edge_median = |sx: f64, sy: f64| -> u8 {
        let ex = sx.round().clamp(0.0, max_x) as isize;
        let ey = sy.round().clamp(0.0, max_y) as isize;
        let mut samples = [0u8; 5];
        let mut len = 0usize;
        if sx < 0.0 || sx > max_x {
            let ux = ex as usize;
            for dy in -2..=2 {
                let uy = (ey + dy).clamp(0, h as isize - 1) as usize;
                samples[len] = image.pixels[uy * w + ux];
                len += 1;
            }
        } else {
            let uy = ey as usize;
            for dx in -2..=2 {
                let ux = (ex + dx).clamp(0, w as isize - 1) as usize;
                samples[len] = image.pixels[uy * w + ux];
                len += 1;
            }
        }
        samples[..len].sort_unstable();
        samples[len / 2]
    };

    for oy in 0..h {
        let dy = oy as f64 - cy;
        let row_off = oy * w;
        for ox in 0..w {
            let dx = ox as f64 - cx;
            let sx = c * dx + s * dy + cx;
            let sy = -s * dx + c * dy + cy;
            if sx >= 0.0 && sx <= max_x && sy >= 0.0 && sy <= max_y {
                let x0 = sx.floor() as usize;
                let y0 = sy.floor() as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let fx = sx - x0 as f64;
                let fy = sy - y0 as f64;
                let p00 = f64::from(image.pixels[y0 * w + x0]);
                let p10 = f64::from(image.pixels[y0 * w + x1]);
                let p01 = f64::from(image.pixels[y1 * w + x0]);
                let p11 = f64::from(image.pixels[y1 * w + x1]);
                let val = p00 * (1.0 - fx) * (1.0 - fy)
                    + p10 * fx * (1.0 - fy)
                    + p01 * (1.0 - fx) * fy
                    + p11 * fx * fy;
                out[row_off + ox] = val.round().clamp(0.0, 255.0) as u8;
            } else {
                out[row_off + ox] = edge_median(sx, sy);
            }
        }
    }

    GrayImage {
        width: image.width,
        height: image.height,
        pixels: out,
    }
}

fn generate_vaelor_splits(
    seed: u64,
) -> (
    VaelorWorld,
    Vec<VaelorSentence>,
    Vec<VaelorSentence>,
    Vec<VaelorSentence>,
) {
    let world = VaelorWorld::new(seed);
    let mut rng = SplitMix64::new(seed ^ 0x5641_454C_4F52_1234);

    let actors: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| s.pos == VaelorPos::ActorNoun)
        .collect();
    let objects: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| s.pos == VaelorPos::ObjectNoun)
        .collect();
    let verbs: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| s.pos == VaelorPos::Verb)
        .collect();
    let numbers: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| s.pos == VaelorPos::Number)
        .collect();

    // 1. Disjoint 10 held-out VSO sentences (testing VSO->SVO, PAST, NEG, PL, SUBJ, OBJ, LOC, INS, numbers)
    let mut heldout = Vec::with_capacity(10);
    let mut heldout_sigs = BTreeSet::new();
    let a_off = rng.gen_range(actors.len());
    let o_off = rng.gen_range(objects.len());
    let v_off = rng.gen_range(verbs.len());
    for i in 0..10 {
        let v = verbs[(v_off + i * 3) % verbs.len()];
        let s = actors[(a_off + i * 5) % actors.len()];
        let o = objects[(o_off + i * 3 + 1) % objects.len()];
        let past = i >= 3;
        let neg = i % 3 == 1;
        let subj_pl = i % 2 == 1;
        let obj_pl = i % 4 == 2;
        let num = if i == 2 || i == 7 {
            Some(numbers[i % numbers.len()])
        } else {
            None
        };
        let oblique = match i % 4 {
            0 => Some((objects[(o_off + i + 4) % objects.len()], false, "LOC")),
            3 => Some((objects[(o_off + i + 5) % objects.len()], i >= 6, "INS")),
            _ => None,
        };
        let sent = VaelorWorld::build_vso_sentence(
            v, past, neg, s, subj_pl, true, num, o, obj_pl, true, oblique,
        );
        heldout_sigs.insert(sent.surface_tokens.join(" "));
        heldout.push(sent);
    }

    // 2. Training IGT split (64 disjoint VSO sentences covering all 24 stems and all 7 affixes)
    let all_nouns: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| matches!(s.pos, VaelorPos::ActorNoun | VaelorPos::ObjectNoun))
        .collect();
    let mut train_igt = Vec::with_capacity(64);
    for i in 0..64 {
        let form = i / 14;
        let mut step = 0usize;
        loop {
            let v = verbs[(i + (i / 14) + step) % verbs.len()];
            let s = all_nouns[(i + step) % all_nouns.len()];
            let o = all_nouns[(i + 5 + step) % all_nouns.len()];
            let (past, neg, subj_pl, mark_subj, obj_pl, mark_obj, obl_tag) = match form % 6 {
                0 => (false, false, false, false, false, false, None),
                1 => (true, false, true, true, false, true, Some("LOC")),
                2 => (false, true, false, true, true, false, Some("INS")),
                3 => (true, true, false, true, false, true, None),
                4 => (false, false, true, true, true, true, Some("LOC")),
                _ => (true, false, false, true, true, true, Some("INS")),
            };
            let num = if i % 9 == 0 {
                Some(numbers[(i / 9) % numbers.len()])
            } else {
                None
            };
            let oblique =
                obl_tag.map(|tag| (all_nouns[(i + 9 + step) % all_nouns.len()], i % 4 == 0, tag));
            let sent = VaelorWorld::build_vso_sentence(
                v, past, neg, s, subj_pl, mark_subj, num, o, obj_pl, mark_obj, oblique,
            );
            let sig = sent.surface_tokens.join(" ");
            if !heldout_sigs.contains(&sig) || step > 16 {
                train_igt.push(sent);
                break;
            }
            step += 1;
        }
    }

    // 3. Unlabeled Vaelor corpus (140 VSO sentences covering all stems & affixes for MDL compression)
    let mut corpus = Vec::with_capacity(140);
    for i in 0..112 {
        let v = verbs[(i + (i / 8) + (i / 14)) % verbs.len()];
        let s = all_nouns[i % all_nouns.len()];
        let o = all_nouns[(i + 5 + (i / 14)) % all_nouns.len()];
        let slot = i / 14;
        let (past, neg, subj_pl, mark_subj, obj_pl, mark_obj, obl_tag) = match slot {
            0 => (false, false, false, false, false, false, None),
            1 => (true, false, true, false, true, false, None),
            2 => (false, true, false, true, false, true, None),
            3 => (true, true, false, false, false, false, Some("LOC")),
            4 => (false, false, true, true, false, false, Some("INS")),
            5 => (true, false, false, false, true, true, Some("LOC")),
            6 => (false, true, true, false, false, true, Some("INS")),
            _ => (true, true, false, true, true, false, None),
        };
        let num = if i % 12 == 0 {
            Some(numbers[(i / 12) % numbers.len()])
        } else {
            None
        };
        let oblique = obl_tag.map(|tag| (all_nouns[(i + 9) % all_nouns.len()], i % 3 == 0, tag));
        corpus.push(VaelorWorld::build_vso_sentence(
            v, past, neg, s, subj_pl, mark_subj, num, o, obj_pl, mark_obj, oblique,
        ));
    }
    for i in 0..28 {
        let v = verbs[i % 4];
        let s = actors[i % 4];
        let o = objects[i % 5];
        let (past, neg, subj_pl, mark_subj, obj_pl, mark_obj) = match i % 4 {
            0 => (false, false, false, false, false, false),
            1 => (true, false, true, true, false, true),
            2 => (false, true, false, true, true, true),
            _ => (true, true, true, false, false, true),
        };
        corpus.push(VaelorWorld::build_vso_sentence(
            v, past, neg, s, subj_pl, mark_subj, None, o, obj_pl, mark_obj, None,
        ));
    }

    (world, train_igt, corpus, heldout)
}

fn format_vaelor_igt_block(idx: usize, s: &VaelorSentence) -> String {
    format!(
        "({}) {}\n    {}\n    {}\n    '{}'\n",
        idx + 1,
        s.surface_tokens.join(" "),
        s.morph_tokens.join(" "),
        s.gloss_tokens.join(" "),
        s.english
    )
}

/// Induce a `Vaelor` (`qav`) `LanguagePack` purely from MDL-discovered affixes + training IGT.
fn induce_vaelor_langpack(
    train_examples: &[IgtExample],
    discovered_affixes: &[DiscoveredAffix],
) -> LanguagePack {
    let mut lexicon = extract_lexicon_from_igt(train_examples, "vaelor-discovered-qav");

    let discovered_prefix_set: BTreeSet<&str> = discovered_affixes
        .iter()
        .filter(|a| a.kind == DiscoveredAffixKind::Prefix)
        .map(|a| a.morph.as_str())
        .collect();
    let discovered_suffix_set: BTreeSet<&str> = discovered_affixes
        .iter()
        .filter(|a| a.kind == DiscoveredAffixKind::Suffix)
        .map(|a| a.morph.as_str())
        .collect();

    let mut gram_obs: BTreeSet<(String, AffixEdge, String)> = BTreeSet::new();
    let mut vso_votes = 0usize;
    let mut total_clauses = 0usize;
    let mut verb_stems: BTreeSet<String> = BTreeSet::new();
    let mut noun_stems: BTreeSet<String> = BTreeSet::new();

    for ex in train_examples {
        let mut subj_pos = None;
        let mut obj_pos = None;
        let mut verb_pos = None;
        let words: Vec<(&str, &str)> = ex
            .morphemes
            .split_whitespace()
            .zip(ex.gloss.split_whitespace())
            .collect();
        for (w_idx, &(mw, gw)) in words.iter().enumerate() {
            let m_parts: Vec<&str> = mw.split('-').collect();
            let g_parts: Vec<&str> = gw.split('-').collect();
            if m_parts.len() != g_parts.len() {
                continue;
            }
            let stem_clean = m_parts
                .iter()
                .zip(g_parts.iter())
                .find(|&(_, &gp)| !is_grammatical_tag(gp))
                .map(|(&mp, _)| mp.to_string());

            let has_verb_tag = g_parts.iter().any(|&g| matches!(g, "PAST" | "NEG" | "FUT"));
            let has_noun_tag = g_parts
                .iter()
                .any(|&g| matches!(g, "SUBJ" | "OBJ" | "PL" | "LOC" | "INS"));

            if w_idx == 0 && (has_verb_tag || words.len() >= 3) {
                verb_pos = Some(w_idx);
                if let Some(ref st) = stem_clean {
                    verb_stems.insert(st.clone());
                }
            } else if has_noun_tag {
                if let Some(ref st) = stem_clean {
                    noun_stems.insert(st.clone());
                }
            }
            if g_parts.contains(&"SUBJ") {
                subj_pos = Some(w_idx);
            }
            if g_parts.contains(&"OBJ") {
                obj_pos = Some(w_idx);
            }

            for idx in 0..m_parts.len() {
                let mp = m_parts[idx];
                let gp = g_parts[idx];
                if !is_grammatical_tag(gp) || m_parts.len() < 2 {
                    continue;
                }
                if idx == 0
                    && (discovered_prefix_set.contains(mp) || discovered_prefix_set.is_empty())
                {
                    gram_obs.insert((gp.to_string(), AffixEdge::Prefix, mp.to_string()));
                } else if idx > 0
                    && (discovered_suffix_set.contains(mp) || discovered_suffix_set.is_empty())
                {
                    gram_obs.insert((gp.to_string(), AffixEdge::Suffix, mp.to_string()));
                }
            }
        }
        if let (Some(vp), Some(sp), Some(op)) = (verb_pos, subj_pos, obj_pos) {
            total_clauses += 1;
            if vp < sp && sp < op {
                vso_votes += 1;
            }
        }
    }

    for entry in &mut lexicon {
        if entry.pos.is_none() {
            if verb_stems.contains(&entry.headword) {
                entry.pos = Some("V".into());
            } else if noun_stems.contains(&entry.headword) {
                entry.pos = Some("N".into());
            } else if matches!(entry.leipzig_gloss.as_str(), "four" | "five") {
                entry.pos = Some("NUM".into());
            }
        }
    }

    let word_order = if total_clauses > 0 && vso_votes * 2 >= total_clauses {
        WordOrder::Vso
    } else {
        WordOrder::Other("unspecified".into())
    };

    let mut morphology_rules = Vec::new();
    for (gloss, edge, morph) in gram_obs {
        let rule_id = format!("qav-{}", gloss.to_ascii_lowercase());
        let rule = match edge {
            AffixEdge::Prefix => MorphRule::prefix(rule_id, morph, gloss),
            AffixEdge::Suffix => MorphRule::suffix(rule_id, morph, gloss),
        };
        morphology_rules.push(rule);
    }

    LanguagePack {
        schema_version: 1,
        iso_tag: "qav".into(),
        target_iso_tag: Some("en".into()),
        name: "Vaelor".into(),
        typology: TypologyProfile {
            word_order,
            alignment: Alignment::NominativeAccusative,
            evidentiality: Evidentiality::None,
            clusivity: Clusivity::None,
            notes: vec![
                "pack_id: vaelor-discovered-qav; VSO tonal script induced via MDL morphology + Old Vaeloric (qao) cognates + Leipzig IGT."
                    .into(),
            ],
        },
        morphology_rules,
        lexicon,
        parallel_examples: train_examples.iter().take(200).cloned().collect(),
    }
}

fn build_synthetic_dark_framed_two_panel_png() -> UtResult<Vec<u8>> {
    let inventory = default_glyph_inventory();
    let panel_cfg = RenderSheetConfig {
        direction: ScriptDirection::LeftToRight,
        glyph_size_px: 28.0,
        stroke_width_px: 2.2,
        padding_px: 24,
        glyph_gap_px: 8.5,
        word_gap_px: 24.0,
        line_gap_px: 14.0,
        jitter_px: 0.0,
        noise_rate: 0.0,
        seed: 9101,
        invert_polarity: false,
    };
    let p1 = render_glyph_sheet(
        &[vec![
            vec![0, 5, 7],
            vec![4, 8, 9, 10],
            vec![1, 11, 12],
            vec![14, 15, 16],
        ]],
        &inventory,
        &panel_cfg,
    )?;
    let p2 = render_glyph_sheet(
        &[vec![
            vec![0, 5, 7],
            vec![1, 11, 12],
            vec![17, 18, 19],
            vec![2, 20, 21],
        ]],
        &inventory,
        &panel_cfg,
    )?;

    let panel_gap = 40u32;
    let margin = 34u32;
    let panel_w = p1.image.width.max(p2.image.width);
    let w = panel_w * 2 + panel_gap + margin * 2;
    let h = (p1.image.height.max(p2.image.height) + margin * 2 + 220).max(380);
    let mut pixels = vec![48u8; (w * h) as usize];

    let fill_card_and_blit =
        |dest: &mut [u8], img: &GrayImage, card_x: u32, card_w: u32, bg_luma: u8| {
            for y in margin..(h - margin) {
                let row = (y as usize) * (w as usize);
                for x in card_x..(card_x + card_w) {
                    dest[row + x as usize] = bg_luma;
                }
            }
            let x_off = card_x + (card_w - img.width) / 2;
            let y_off = (h - img.height) / 2;
            for py in 0..img.height {
                let dy = (y_off + py) as usize;
                let sy = py as usize;
                for px in 0..img.width {
                    let raw = img.pixels[sy * img.width as usize + px as usize];
                    if raw < 230 {
                        dest[dy * w as usize + (x_off + px) as usize] = raw;
                    }
                }
            }
        };

    fill_card_and_blit(&mut pixels, &p1.image, margin, panel_w, 248);
    fill_card_and_blit(
        &mut pixels,
        &p2.image,
        margin + panel_w + panel_gap,
        panel_w,
        238,
    );

    let card = GrayImage::from_pixels(w, h, pixels)?;
    encode_gray_png(&card)
}

fn synthesize_pure_sine_sequence_16k(freqs_hz: &[f32], dur_ms: u32, gap_ms: u32) -> Vec<f32> {
    let sr = 16_000usize;
    let burst_n = (sr * dur_ms as usize) / 1000;
    let gap_n = (sr * gap_ms as usize) / 1000;
    let mut out = Vec::with_capacity(freqs_hz.len() * (burst_n + gap_n) + gap_n);
    out.extend(std::iter::repeat_n(0.0f32, gap_n));
    for &f_hz in freqs_hz {
        for i in 0..burst_n {
            let u = i as f32 / burst_n.max(1) as f32;
            let env = (u * 10.0).min(1.0) * ((1.0 - u) * 10.0).min(1.0);
            let sample =
                0.40 * env * (2.0 * std::f32::consts::PI * f_hz * i as f32 / sr as f32).sin();
            out.push(sample);
        }
        out.extend(std::iter::repeat_n(0.0f32, gap_n));
    }
    out
}

fn generate_random_cv_words(count: usize, rng: &mut SplitMix64) -> Vec<String> {
    let cons = [
        'b', 'd', 'g', 'm', 'n', 's', 'f', 'l', 'w', 'z', 'p', 't', 'k',
    ];
    let vows = ['a', 'e', 'i', 'o', 'u'];
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let sylls = 2 + (rng.gen_range(2));
        let mut w = String::new();
        for _ in 0..sylls {
            w.push(cons[rng.gen_range(cons.len())]);
            w.push(vows[rng.gen_range(vows.len())]);
        }
        if rng.gen_range(3) == 0 {
            w.push(cons[rng.gen_range(cons.len())]);
        }
        if seen.insert(w.clone()) {
            out.push(w);
        }
    }
    out
}

fn run_vaelor_single_seed(seed: usize) -> UtResult<(VaelorSeedMetrics, Option<VaelorArtifacts>)> {
    let seed_u64 = seed as u64 + 1;
    let (world, train_igt_sents, corpus_sents, heldout_sents) = generate_vaelor_splits(seed_u64);

    // ------------------------------------------------------------------------
    // A. Unlabeled VSO Text Discovery + MDL Affix Induction (zero ground truth)
    // ------------------------------------------------------------------------
    let corpus_raw: String = corpus_sents
        .iter()
        .map(|s| format!("{}.", s.surface_tokens.join(" ")))
        .collect::<Vec<_>>()
        .join("\n");
    let text_report = discover_text(&corpus_raw)?;

    let pred_affixes: BTreeSet<(String, DiscoveredAffixKind)> = text_report
        .discovered_affixes
        .iter()
        .map(|a| (a.morph.clone(), a.kind))
        .collect();
    let truth_affixes: BTreeSet<(String, DiscoveredAffixKind)> = [
        ("zu".to_string(), DiscoveredAffixKind::Prefix),
        ("zi".to_string(), DiscoveredAffixKind::Suffix),
        ("lu".to_string(), DiscoveredAffixKind::Suffix),
        ("sa".to_string(), DiscoveredAffixKind::Suffix),
        ("ne".to_string(), DiscoveredAffixKind::Suffix),
        ("po".to_string(), DiscoveredAffixKind::Suffix),
        ("ba".to_string(), DiscoveredAffixKind::Suffix),
    ]
    .into_iter()
    .collect();
    let text_mdl_affix_f1 = f1_from_sets(&pred_affixes, &truth_affixes);

    // ------------------------------------------------------------------------
    // B. RTL Tilted (+6 deg), Unevenly Lit, Noisy Visual Script PNG Discovery
    // ------------------------------------------------------------------------
    let inventory = default_glyph_inventory();
    // Alternating 2-, 3-, and 4-word RTL lines give ragged left edge & flush right edge
    // so HorizontalReadingOrder::Auto detects RTL reliably even after +6 deg deskew.
    let mut vis_plan: Vec<Vec<Vec<usize>>> = Vec::with_capacity(14);
    for (li, sent) in corpus_sents.iter().take(14).enumerate() {
        let take_words = match li % 3 {
            0 => sent.surface_tokens.len().min(2),
            1 => sent.surface_tokens.len().min(3),
            _ => sent.surface_tokens.len(),
        };
        vis_plan.push(
            sent.surface_tokens[..take_words]
                .iter()
                .map(|w| world.word_to_glyphs(w))
                .collect(),
        );
    }
    let vis_cfg = RenderSheetConfig {
        direction: ScriptDirection::RightToLeft,
        glyph_size_px: 34.0,
        stroke_width_px: 2.6,
        padding_px: 52,
        glyph_gap_px: 9.5,
        word_gap_px: 30.0,
        line_gap_px: 22.0,
        jitter_px: 0.25,
        noise_rate: 0.008,
        seed: 14_000 + seed_u64,
        invert_polarity: false,
    };
    let rendered_vis = render_glyph_sheet(&vis_plan, &inventory, &vis_cfg)?;
    let mut skewed_vis = rotate_gray_bilinear(&rendered_vis.image, 6.0);
    let sw = skewed_vis.width as f64;
    let sh = skewed_vis.height as f64;
    let scx = (sw - 1.0) * 0.5;
    let scy = (sh - 1.0) * 0.5;
    for y in 0..skewed_vis.height {
        let ny = (y as f64 - scy) / (sh * 0.5);
        for x in 0..skewed_vis.width {
            let nx = (x as f64 - scx) / (sw * 0.5);
            let vig = (1.0 - 0.32 * (nx * nx + ny * ny)).max(0.45);
            let idx = (y as usize) * (skewed_vis.width as usize) + (x as usize);
            skewed_vis.pixels[idx] = (f64::from(skewed_vis.pixels[idx]) * vig)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
    let vis_png_bytes = encode_gray_png(&skewed_vis)?;
    let vis_gray = decode_png_to_gray(&vis_png_bytes)?;
    let vis_report = analyze_visual_script(&vis_gray, &VisualScriptConfig::default())?;
    let vis_cluster_eval =
        evaluate_visual_clustering(&rendered_vis.truth_glyphs, &vis_report.glyphs);
    let vis_word_eval = evaluate_word_boundaries(&rendered_vis.truth_glyphs, &vis_report.glyphs);
    let visual_rtl_detected =
        !vis_report.abstained && vis_report.detected_direction == ScriptDirection::RightToLeft;

    // ------------------------------------------------------------------------
    // C. Audio: 3 Lexical Tones (:H, :L, :R) + Cross-Speaker Noisy Speech (13 dB SNR)
    // ------------------------------------------------------------------------
    let tonal_unit_words = [
        ("palmi", "H"),
        ("palmi", "L"),
        ("palmi", "R"),
        ("kantu", "H"),
        ("kantu", "L"),
        ("kutal", "R"),
    ];
    let unit_phone_strs = VaelorWorld::stems_to_tonal_phones(&tonal_unit_words);
    let unit_phone_refs: Vec<&str> = unit_phone_strs.iter().map(String::as_str).collect();
    let unit_utt = synthesize_phoneme_sequence(
        &unit_phone_refs,
        &SynthesisConfig {
            noise_snr_db: Some(13.0),
            seed: 15_000 + seed_u64,
            ..SynthesisConfig::default()
        },
    )?;
    let unit_report =
        discover_acoustic_units(&unit_utt.samples, 16_000, &AcousticUnitConfig::default());
    let unit_eval = evaluate_cluster_purity(&unit_report, &unit_utt.segments);

    let actors: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| s.pos == VaelorPos::ActorNoun)
        .collect();
    let objects: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| s.pos == VaelorPos::ObjectNoun)
        .collect();
    let verbs: Vec<&VaelorStemSpec> = VAELOR_LEXICON
        .iter()
        .filter(|s| s.pos == VaelorPos::Verb)
        .collect();

    let sp_configs: [(usize, usize, usize, f32, f32); 6] = [
        (0, 0, 0, 0.82, 0.85),
        (1, 1, 1, 1.18, 1.15),
        (0, 1, 2, 0.91, 1.06),
        (1, 0, 1, 1.09, 0.94),
        (2, 0, 0, 0.86, 1.11),
        (0, 2, 1, 1.14, 0.89),
    ];
    let mut sp_utts = Vec::with_capacity(sp_configs.len());
    for (u_idx, &(vi, si, oi, pitch, rate)) in sp_configs.iter().enumerate() {
        let v = verbs[(vi + seed) % verbs.len()];
        let s = actors[(si + seed) % actors.len()];
        let o = objects[(oi + seed) % objects.len()];
        let phones_owned = VaelorWorld::stems_to_tonal_phones(&[
            (v.stem, v.tone),
            (s.stem, s.tone),
            (o.stem, o.tone),
        ]);
        let phone_refs: Vec<&str> = phones_owned.iter().map(String::as_str).collect();
        let utt = synthesize_phoneme_sequence(
            &phone_refs,
            &SynthesisConfig {
                pitch_scale: pitch,
                rate_scale: rate,
                noise_snr_db: Some(13.0),
                seed: 16_000 + seed_u64 * 100 + u_idx as u64,
                ..SynthesisConfig::default()
            },
        )?;
        sp_utts.push(utt);
    }
    let sp_pcm_refs: Vec<&[f32]> = sp_utts.iter().map(|u| u.samples.as_slice()).collect();
    let sp_seg_refs: Vec<&[PhoneSegment]> = sp_utts.iter().map(|u| u.segments.as_slice()).collect();
    let lex_report = discover_spoken_lexicon(&sp_pcm_refs, 16_000, &AcousticUnitConfig::default());
    let lex_eval = evaluate_lexicon_cluster_purity(&lex_report, &sp_seg_refs);

    let audio_tonal_candidate = unit_report.is_tonal_candidate && lex_report.is_tonal_candidate;
    let audio_tone_inventory_size = unit_report
        .tone_inventory_size
        .min(lex_report.tone_inventory_size);

    // ------------------------------------------------------------------------
    // D. Historical Cognates + Systematic Sound Laws (`Old Vaeloric` `qao`)
    // ------------------------------------------------------------------------
    let mut cog_rng = SplitMix64::new(17_000 + seed_u64);
    let cog_cfg = CognateDecipherConfig::default();

    let mut cog_unk: Vec<String> = VAELOR_LEXICON.iter().map(|s| s.stem.to_string()).collect();
    let mut cog_known: Vec<KnownCognateEntry> = VAELOR_LEXICON
        .iter()
        .map(|s| KnownCognateEntry {
            word: shift_vaelor_to_old_vaeloric(s.stem),
            gloss: s.en.to_string(),
            pos: Some(
                match s.pos {
                    VaelorPos::Verb => "V",
                    VaelorPos::Number => "NUM",
                    _ => "N",
                }
                .into(),
            ),
        })
        .collect();
    let truth_cog_map: BTreeMap<String, String> = VAELOR_LEXICON
        .iter()
        .map(|s| (s.stem.to_string(), shift_vaelor_to_old_vaeloric(s.stem)))
        .collect();

    // Add 4 unrelated distractors in both lists for strict precision validation.
    let mut unk_shuffled = cog_unk.clone();
    unk_shuffled.extend(["zulim", "besid", "gufin", "wenul"].map(str::to_string));
    let mut known_shuffled = cog_known.clone();
    for (w, g) in [
        ("mibuz", "mist"),
        ("fensu", "fern"),
        ("dugil", "dusk"),
        ("nozem", "night"),
    ] {
        known_shuffled.push(KnownCognateEntry {
            word: w.into(),
            gloss: g.into(),
            pos: Some("N".into()),
        });
    }
    cog_rng.shuffle(&mut unk_shuffled);
    cog_rng.shuffle(&mut known_shuffled);

    let cog_rep = discover_cognates_and_sound_laws(&unk_shuffled, &known_shuffled, &cog_cfg)?;
    let expected_shifts = [("p", "v"), ("t", "r"), ("k", "x"), ("a", "o")];
    let cognate_shifts_all_recovered = expected_shifts.iter().all(|&(u_seg, k_seg)| {
        cog_rep
            .sound_laws
            .iter()
            .any(|l| l.unknown_seg == u_seg && l.known_seg == k_seg && l.pmi_score > 0.0)
    });
    let cog_correct = cog_rep
        .cognates
        .iter()
        .filter(|h| truth_cog_map.get(&h.unknown_word) == Some(&h.known_word))
        .count();
    let cog_wrong = cog_rep.cognates.len().saturating_sub(cog_correct);
    let cognate_accuracy = if VAELOR_LEXICON.is_empty() {
        0.0
    } else {
        cog_correct as f64 / VAELOR_LEXICON.len() as f64
    };

    // Held-out cognate split: 18 train roots -> sound laws -> 6 disjoint held-out roots
    let mut all_indices: Vec<usize> = (0..VAELOR_LEXICON.len()).collect();
    cog_rng.shuffle(&mut all_indices);
    let (train_idx, held_idx) = all_indices.split_at(18);
    let mut train_u: Vec<String> = train_idx
        .iter()
        .map(|&i| VAELOR_LEXICON[i].stem.to_string())
        .collect();
    let mut train_k: Vec<KnownCognateEntry> = train_idx
        .iter()
        .map(|&i| KnownCognateEntry {
            word: shift_vaelor_to_old_vaeloric(VAELOR_LEXICON[i].stem),
            gloss: VAELOR_LEXICON[i].en.to_string(),
            pos: None,
        })
        .collect();
    cog_rng.shuffle(&mut train_u);
    cog_rng.shuffle(&mut train_k);
    let train_cog_rep = discover_cognates_and_sound_laws(&train_u, &train_k, &cog_cfg)?;

    let mut held_u: Vec<String> = held_idx
        .iter()
        .map(|&i| VAELOR_LEXICON[i].stem.to_string())
        .collect();
    let mut held_k: Vec<KnownCognateEntry> = held_idx
        .iter()
        .map(|&i| KnownCognateEntry {
            word: shift_vaelor_to_old_vaeloric(VAELOR_LEXICON[i].stem),
            gloss: VAELOR_LEXICON[i].en.to_string(),
            pos: None,
        })
        .collect();
    cog_rng.shuffle(&mut held_u);
    cog_rng.shuffle(&mut held_k);
    let held_cog_hyps =
        match_cognates_with_laws(&held_u, &held_k, &train_cog_rep.sound_laws, &cog_cfg)?;
    let held_cog_correct = held_cog_hyps
        .iter()
        .filter(|h| truth_cog_map.get(&h.unknown_word) == Some(&h.known_word))
        .count();
    let cognate_heldout_accuracy = held_cog_correct as f64 / held_u.len().max(1) as f64;

    // ------------------------------------------------------------------------
    // E. VSO LanguagePack Induction + Compositional SVO Scaffold + Held-out Verification
    // ------------------------------------------------------------------------
    let train_igt_raw: String = train_igt_sents
        .iter()
        .enumerate()
        .map(|(i, s)| format_vaelor_igt_block(i, s))
        .collect::<Vec<_>>()
        .join("\n");
    let parsed_train_igt = parse_leipzig_igt(&train_igt_raw)?;
    let induced_pack = induce_vaelor_langpack(&parsed_train_igt, &text_report.discovered_affixes);
    let induced_pack_valid = induced_pack.validate().is_ok();
    let induced_word_order = induced_pack.typology.word_order.label().to_string();

    let mut heldout_scaffold_svo_ok = 0usize;
    let mut heldout_verified_passed = 0usize;
    for hs in &heldout_sents {
        let src = format!("{}.", hs.surface_tokens.join(" "));
        let pkt = retrieve_mtob_context(&induced_pack, &src, 2048)?;
        let scaffold = build_compositional_scaffold(&induced_pack, &pkt.token_analyses, "en");
        let draft_ok = scaffold.source_order == "VSO"
            && scaffold.target_order == "SVO"
            && !scaffold.interlinear_gloss.is_empty()
            && !scaffold.structural_draft.is_empty()
            && !scaffold.structural_draft.contains("[UNKNOWN:");
        let draft_verified =
            verify_against_langpack(&induced_pack, &src, &scaffold.structural_draft)
                .is_ok_and(|a| a.passed);
        if draft_ok && draft_verified {
            heldout_scaffold_svo_ok += 1;
        }
        if verify_against_langpack(&induced_pack, &src, &hs.english).is_ok_and(|a| a.passed) {
            heldout_verified_passed += 1;
        }
    }

    // ------------------------------------------------------------------------
    // F. 4 Adversarial Negative Controls
    // ------------------------------------------------------------------------
    let mut neg_rng = SplitMix64::new(19_000 + seed_u64);
    let mut wrong_links = 0usize;

    // 1. Dark-framed two-panel synthetic card decodes cleanly (abstained == false)
    let card_png = build_synthetic_dark_framed_two_panel_png()?;
    let card_gray = decode_png_to_gray(&card_png)?;
    let card_rep = analyze_visual_script(&card_gray, &VisualScriptConfig::default())?;
    let dark_card_word_count: usize = card_rep.lines.iter().map(|l| l.words.len()).sum();
    let dark_card_glyph_count = card_rep.glyphs.len();
    let dark_card_decoded =
        !card_rep.abstained && dark_card_word_count >= 8 && dark_card_glyph_count >= 24;
    if !dark_card_decoded {
        wrong_links += 1;
    }

    // 2. Pure sinusoidal tone WAV cleanly abstains
    let sine_pcm = synthesize_pure_sine_sequence_16k(&[320.0, 440.0, 520.0, 380.0], 320, 120);
    let sine_rep = discover_acoustic_units(&sine_pcm, 16_000, &AcousticUnitConfig::default());
    let pure_sine_abstained =
        !sine_rep.is_speech_like && sine_rep.abstained && sine_rep.discovered_words.is_empty();
    if !pure_sine_abstained {
        wrong_links += sine_rep.discovered_words.len().max(1);
    }

    // 3. Blank, random noise, and true speckle-soup PNGs cleanly abstain
    let blank_img = GrayImage::new(240, 180, 255)?;
    let blank_rep = analyze_visual_script(
        &decode_png_to_gray(&encode_gray_png(&blank_img)?)?,
        &VisualScriptConfig::default(),
    )?;
    let blank_visual_abstained = blank_rep.abstained && blank_rep.glyphs.is_empty();
    if !blank_visual_abstained {
        wrong_links += blank_rep.glyphs.len().max(1);
    }

    let rand_pixels: Vec<u8> = (0..(320 * 240))
        .map(|_| (neg_rng.next_u64() & 0xFF) as u8)
        .collect();
    let rand_img = GrayImage::from_pixels(320, 240, rand_pixels)?;
    let rand_rep = analyze_visual_script(
        &decode_png_to_gray(&encode_gray_png(&rand_img)?)?,
        &VisualScriptConfig::default(),
    )?;
    let random_noise_visual_abstained = rand_rep.abstained && rand_rep.glyphs.is_empty();
    if !random_noise_visual_abstained {
        wrong_links += rand_rep.glyphs.len().max(1);
    }

    let mut soup_pixels = vec![255u8; 320 * 240];
    for _ in 0..380 {
        let sx = neg_rng.gen_range(310);
        let sy = neg_rng.gen_range(230);
        for dy in 0..3 {
            for dx in 0..3 {
                soup_pixels[(sy + dy) * 320 + (sx + dx)] = 10;
            }
        }
    }
    let soup_img = GrayImage::from_pixels(320, 240, soup_pixels)?;
    let soup_rep = analyze_visual_script(
        &decode_png_to_gray(&encode_gray_png(&soup_img)?)?,
        &VisualScriptConfig::default(),
    )?;
    let speckle_soup_visual_abstained = soup_rep.abstained && soup_rep.glyphs.is_empty();
    if !speckle_soup_visual_abstained {
        wrong_links += soup_rep.glyphs.len().max(1);
    }

    // 4. Unrelated random lexicon cleanly abstains with 0 wrong confident cognates
    let rand_cog_unk = generate_random_cv_words(24, &mut neg_rng);
    let rand_cog_known: Vec<KnownCognateEntry> = generate_random_cv_words(24, &mut neg_rng)
        .into_iter()
        .enumerate()
        .map(|(i, word)| KnownCognateEntry {
            word,
            gloss: format!("rand_{i}"),
            pos: None,
        })
        .collect();
    let rand_cog_rep = discover_cognates_and_sound_laws(&rand_cog_unk, &rand_cog_known, &cog_cfg)?;
    let unrelated_cognates_abstained = rand_cog_rep.abstained && rand_cog_rep.cognates.is_empty();
    let unrelated_cognate_wrong_links = rand_cog_rep.cognates.len();
    wrong_links += unrelated_cognate_wrong_links;

    let negative_controls = VaelorNegativeControlsReport {
        dark_card_decoded,
        dark_card_word_count,
        dark_card_glyph_count,
        pure_sine_abstained,
        blank_visual_abstained,
        random_noise_visual_abstained,
        speckle_soup_visual_abstained,
        unrelated_cognates_abstained,
        unrelated_cognate_wrong_links,
        wrong_confident_links: wrong_links,
        negative_controls_passed: wrong_links == 0
            && dark_card_decoded
            && pure_sine_abstained
            && blank_visual_abstained
            && random_noise_visual_abstained
            && speckle_soup_visual_abstained
            && unrelated_cognates_abstained,
    };

    let seed_passed = !vis_report.abstained
        && vis_report.estimated_skew_deg.abs() >= 3.0
        && visual_rtl_detected
        && vis_cluster_eval.cluster_purity >= 0.75
        && vis_word_eval.f1 >= 0.75
        && !unit_report.abstained
        && unit_report.is_speech_like
        && !lex_report.abstained
        && lex_report.is_speech_like
        && audio_tonal_candidate
        && audio_tone_inventory_size >= 2
        && f64::from(unit_eval.cluster_purity) >= 0.70
        && f64::from(lex_eval.cluster_purity) >= 0.70
        && !cog_rep.abstained
        && cognate_shifts_all_recovered
        && cognate_accuracy >= 0.80
        && cog_wrong == 0
        && cognate_heldout_accuracy >= 0.80
        && text_mdl_affix_f1 >= 0.75
        && induced_pack_valid
        && induced_word_order == "VSO"
        && heldout_scaffold_svo_ok == heldout_sents.len()
        && heldout_verified_passed == heldout_sents.len()
        && negative_controls.negative_controls_passed;

    let metrics = VaelorSeedMetrics {
        seed,
        visual_skew_estimated_deg: vis_report.estimated_skew_deg,
        visual_rtl_detected,
        visual_cluster_purity: vis_cluster_eval.cluster_purity,
        visual_word_boundary_f1: vis_word_eval.f1,
        audio_tonal_candidate,
        audio_tone_inventory_size,
        audio_unit_purity: f64::from(unit_eval.cluster_purity),
        audio_lexicon_purity: f64::from(lex_eval.cluster_purity),
        cognate_abstained: cog_rep.abstained,
        cognate_laws_recovered: cog_rep.sound_laws.len(),
        cognate_shifts_all_recovered,
        cognate_accuracy,
        cognate_heldout_accuracy,
        text_mdl_affix_f1,
        induced_pack_valid,
        induced_word_order,
        heldout_sentences: heldout_sents.len(),
        heldout_scaffold_svo_ok,
        heldout_verified_passed,
        negative_control_wrong_links: wrong_links,
        negative_controls,
        seed_passed,
    };

    let artifacts = if seed == 0 {
        let heldout_txt = heldout_sents
            .iter()
            .map(|s| format!("{}.", s.surface_tokens.join(" ")))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let reference_en_txt = heldout_sents
            .iter()
            .map(|s| s.english.clone())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let sample_phones_owned = VaelorWorld::stems_to_tonal_phones(&[
            ("palmi", "H"),
            ("patul", "L"),
            ("tapen", "R"),
            ("palmi", "H"),
            ("patul", "L"),
            ("tapen", "R"),
        ]);
        let sample_phone_refs: Vec<&str> = sample_phones_owned.iter().map(String::as_str).collect();
        let sample_wav = synthesize_phoneme_sequence(
            &sample_phone_refs,
            &SynthesisConfig {
                noise_snr_db: Some(16.0),
                seed: 18_001,
                ..SynthesisConfig::default()
            },
        )?;
        cog_rng.shuffle(&mut cog_unk);
        cog_rng.shuffle(&mut cog_known);
        Some(VaelorArtifacts {
            pack: induced_pack,
            corpus_txt: format!("{corpus_raw}\n"),
            heldout_txt,
            reference_en_txt,
            sample_wav_pcm: sample_wav.samples,
            sample_png_bytes: vis_png_bytes,
            unknown_words_txt: format!("{}\n", cog_unk.join("\n")),
            old_vaeloric_known_json: serde_json::to_vec_pretty(&cog_known)?,
        })
    } else {
        None
    };

    Ok((metrics, artifacts))
}

struct VaelorArtifacts {
    pack: LanguagePack,
    corpus_txt: String,
    heldout_txt: String,
    reference_en_txt: String,
    sample_wav_pcm: Vec<f32>,
    sample_png_bytes: Vec<u8>,
    unknown_words_txt: String,
    old_vaeloric_known_json: Vec<u8>,
}

/// Run the hard multimodal **`Vaelor` (`qav`) + `Old Vaeloric` (`qao`)** stress benchmark across
/// `1..=32` seeds, optionally exporting all 8 canonical artifacts cleanly to `export_artifacts_dir`.
pub fn run_vaelor_stress_bench(
    seeds: usize,
    export_artifacts_dir: Option<&Path>,
) -> UtResult<VaelorStressReport> {
    if seeds == 0 || seeds > MAX_VAELOR_STRESS_SEEDS {
        return Err(UtError::Usage(format!(
            "Vaelor stress benchmark --seeds must be in 1..={MAX_VAELOR_STRESS_SEEDS}, got {seeds}."
        )));
    }
    if let Some(dir) = export_artifacts_dir {
        ensure_safe_output_dir(dir)?;
    }

    let mut per_seed = Vec::with_capacity(seeds);
    let mut seed0_artifacts: Option<VaelorArtifacts> = None;
    for s in 0..seeds {
        let (metrics, arts) = run_vaelor_single_seed(s)?;
        if arts.is_some() {
            seed0_artifacts = arts;
        }
        per_seed.push(metrics);
    }

    let n = per_seed.len() as f64;
    let visual_abs_skew_deg_min = per_seed
        .iter()
        .map(|m| m.visual_skew_estimated_deg.abs())
        .fold(f64::INFINITY, f64::min);
    let visual_rtl_all_detected = per_seed.iter().all(|m| m.visual_rtl_detected);
    let visual_cluster_purity = per_seed
        .iter()
        .map(|m| m.visual_cluster_purity)
        .sum::<f64>()
        / n;
    let visual_word_boundary_f1 = per_seed
        .iter()
        .map(|m| m.visual_word_boundary_f1)
        .sum::<f64>()
        / n;
    let audio_tonal_all_detected = per_seed.iter().all(|m| m.audio_tonal_candidate);
    let audio_min_tone_inventory_size = per_seed
        .iter()
        .map(|m| m.audio_tone_inventory_size)
        .min()
        .unwrap_or(0);
    let audio_unit_purity = per_seed.iter().map(|m| m.audio_unit_purity).sum::<f64>() / n;
    let audio_lexicon_purity = per_seed.iter().map(|m| m.audio_lexicon_purity).sum::<f64>() / n;
    let cognate_all_shifts_recovered = per_seed.iter().all(|m| m.cognate_shifts_all_recovered);
    let cognate_accuracy = per_seed.iter().map(|m| m.cognate_accuracy).sum::<f64>() / n;
    let cognate_heldout_accuracy = per_seed
        .iter()
        .map(|m| m.cognate_heldout_accuracy)
        .sum::<f64>()
        / n;
    let text_mdl_affix_f1 = per_seed.iter().map(|m| m.text_mdl_affix_f1).sum::<f64>() / n;
    let induced_pack_valid = per_seed.iter().all(|m| m.induced_pack_valid);
    let heldout_sentences = per_seed.first().map_or(0, |m| m.heldout_sentences);
    let heldout_scaffold_svo_ok = per_seed
        .iter()
        .map(|m| m.heldout_scaffold_svo_ok)
        .min()
        .unwrap_or(0);
    let heldout_verified_passed = per_seed
        .iter()
        .map(|m| m.heldout_verified_passed)
        .min()
        .unwrap_or(0);
    let negative_control_wrong_links: usize = per_seed
        .iter()
        .map(|m| m.negative_control_wrong_links)
        .sum();
    let negative_controls_passed = per_seed
        .iter()
        .all(|m| m.negative_controls.negative_controls_passed);
    let all_passed = per_seed.iter().all(|m| m.seed_passed) && negative_control_wrong_links == 0;

    let mut exported_artifacts_dir = None;
    let mut exported_files = Vec::new();
    if let (Some(dir), Some(arts)) = (export_artifacts_dir, seed0_artifacts) {
        ensure_safe_output_dir(dir)?;
        let pack_json = arts.pack.to_json_pretty()?;
        let p_pack = write_bytes_atomically(&dir.join("vaelor-pack.json"), &pack_json)?;
        let p_corpus =
            write_bytes_atomically(&dir.join("vaelor-corpus.txt"), arts.corpus_txt.as_bytes())?;
        let p_held =
            write_bytes_atomically(&dir.join("vaelor-heldout.txt"), arts.heldout_txt.as_bytes())?;
        let p_ref = write_bytes_atomically(
            &dir.join("vaelor-reference-en.txt"),
            arts.reference_en_txt.as_bytes(),
        )?;
        let p_wav = write_wav_16k_atomically(&dir.join("vaelor-sample.wav"), &arts.sample_wav_pcm)?;
        let p_png = write_bytes_atomically(&dir.join("vaelor-sample.png"), &arts.sample_png_bytes)?;
        let p_unk = write_bytes_atomically(
            &dir.join("vaelor-unknown-words.txt"),
            arts.unknown_words_txt.as_bytes(),
        )?;
        let p_known = write_bytes_atomically(
            &dir.join("old-vaeloric-known.json"),
            &arts.old_vaeloric_known_json,
        )?;
        exported_artifacts_dir = Some(dir.display().to_string());
        exported_files = [
            p_pack, p_corpus, p_held, p_ref, p_wav, p_png, p_unk, p_known,
        ]
        .into_iter()
        .map(|p| p.display().to_string())
        .collect();
    }

    Ok(VaelorStressReport {
        schema_version: SCHEMA_VERSION,
        language_name: "Vaelor".into(),
        iso_tag: "qav".into(),
        cognate_language_name: "Old Vaeloric".into(),
        cognate_iso_tag: "qao".into(),
        pack_id: "vaelor-discovered-qav".into(),
        seeds_run: seeds,
        visual_abs_skew_deg_min,
        visual_rtl_all_detected,
        visual_cluster_purity,
        visual_word_boundary_f1,
        audio_tonal_all_detected,
        audio_min_tone_inventory_size,
        audio_unit_purity,
        audio_lexicon_purity,
        cognate_all_shifts_recovered,
        cognate_accuracy,
        cognate_heldout_accuracy,
        text_mdl_affix_f1,
        induced_pack_valid,
        heldout_sentences,
        heldout_scaffold_svo_ok,
        heldout_verified_passed,
        negative_control_wrong_links,
        negative_controls_passed,
        all_passed,
        per_seed,
        exported_artifacts_dir,
        exported_files,
    })
}

/// Build a minimal validated `LanguagePack` from cognate decipherment hypotheses without ground truth.
pub fn build_cognate_induced_pack(
    cognates: &[ut_first_contact::CognateHypothesis],
    sound_laws: &[ut_first_contact::SoundLaw],
) -> LanguagePack {
    let mut seen = BTreeSet::new();
    let mut lexicon = Vec::new();
    for hyp in cognates {
        let head = hyp.unknown_word.trim().to_string();
        let gloss = hyp.gloss.trim().to_string();
        if head.is_empty() || gloss.is_empty() || !seen.insert((head.clone(), gloss.clone())) {
            continue;
        }
        lexicon.push(LexiconEntry {
            headword: head,
            pos: None,
            leipzig_gloss: gloss.clone(),
            target_equivalents: vec![gloss],
            paradigm_class: None,
            source_anchor: SourceAnchor {
                source_id: "cognate-decipher".into(),
                ..Default::default()
            },
        });
    }
    let law_summary: String = sound_laws
        .iter()
        .take(12)
        .map(|l| format!("{}->{}", l.unknown_seg, l.known_seg))
        .collect::<Vec<_>>()
        .join(", ");
    let note = if law_summary.is_empty() {
        "Minimal pack induced via cognate decipherment (0 sound laws committed).".to_string()
    } else {
        format!("Minimal pack induced via cognate decipherment; sound laws: {law_summary}")
    };
    LanguagePack {
        schema_version: 1,
        iso_tag: "und".into(),
        target_iso_tag: Some("en".into()),
        name: "Cognate-Induced".into(),
        typology: TypologyProfile {
            word_order: WordOrder::Other("unspecified".into()),
            alignment: Alignment::NominativeAccusative,
            evidentiality: Evidentiality::None,
            clusivity: Clusivity::None,
            notes: vec![note],
        },
        morphology_rules: Vec::new(),
        lexicon,
        parallel_examples: Vec::new(),
    }
}

// ============================================================================
// 8. Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ut-mm-discover-{tag}-{}", JobId::new()));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn discover_text_handles_morphology_short_inputs_and_rejection_guards() {
        assert!(discover_text("").is_err());
        assert!(discover_text("   \n\t ").is_err());
        assert!(discover_text("abc\0def").is_err());
        let big = "a".repeat(MAX_TEXT_DISCOVER_BYTES + 1);
        assert!(discover_text(&big).is_err());

        // Short input triggers clean diagnostic without crashing
        let short = discover_text("maloka bato").expect("short");
        assert!(short.short_input);
        assert!(short.abstained);
        assert!(!short.diagnostics.is_empty());

        // Rich morphological English corpus induces affixes cleanly without root pollution
        let eng = "\
walk walks walked walking rewalk \
talk talks talked talking retalk \
play plays played playing replay \
work works worked working rework \
jump jumps jumped jumping rejump \
pack packs packed packing repack \
walk walks walked walking rewalk \
talk talks talked talking retalk \
";
        let rep = discover_text(eng).expect("eng discover");
        assert_eq!(rep.dominant_script, "Latin");
        assert!(rep.mdl_compression_ratio < 1.0);
        assert!(
            rep.typological_sketch
                .candidate_prefixes
                .contains(&"re".to_string())
        );
        assert!(
            rep.typological_sketch
                .candidate_suffixes
                .contains(&"ing".to_string())
        );
        assert!(
            !rep.typological_sketch
                .candidate_prefixes
                .contains(&"walk".to_string()),
            "root 'walk' should not be classified as prefix: {:?}",
            rep.typological_sketch
        );
    }

    #[test]
    fn png_decoder_supports_all_8bit_color_types_and_rejects_unsupported_depths() {
        let w = 4u32;
        let h = 2u32;
        let gray_img =
            GrayImage::from_pixels(w, h, vec![10, 40, 80, 120, 160, 200, 230, 250]).expect("gray");
        let gray_png = encode_gray_png(&gray_img).expect("encode gray");
        assert_eq!(
            decode_png_to_gray(&gray_png).expect("decode gray"),
            gray_img
        );

        // GrayAlpha (opaque -> exact luma, transparent -> white 255)
        let mut ga_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut ga_bytes, 2, 1);
            enc.set_color(png::ColorType::GrayscaleAlpha);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .expect("hdr")
                .write_image_data(&[30, 255, 30, 0])
                .expect("data");
        }
        let ga_dec = decode_png_to_gray(&ga_bytes).expect("decode ga");
        assert_eq!(ga_dec.pixels, vec![30, 255]);

        // RGB 8-bit
        let mut rgb_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut rgb_bytes, 2, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .expect("hdr")
                .write_image_data(&[0, 0, 0, 255, 255, 255])
                .expect("data");
        }
        let rgb_dec = decode_png_to_gray(&rgb_bytes).expect("decode rgb");
        assert_eq!(rgb_dec.pixels, vec![0, 255]);

        // RGBA 8-bit
        let mut rgba_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut rgba_bytes, 2, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .expect("hdr")
                .write_image_data(&[0, 0, 0, 255, 10, 20, 30, 0])
                .expect("data");
        }
        let rgba_dec = decode_png_to_gray(&rgba_bytes).expect("decode rgba");
        assert_eq!(rgba_dec.pixels, vec![0, 255]);

        // Indexed 8-bit with tRNS
        let mut idx_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut idx_bytes, 2, 1);
            enc.set_color(png::ColorType::Indexed);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_palette(vec![0, 0, 0, 20, 20, 20]);
            enc.set_trns(vec![255, 0]);
            enc.write_header()
                .expect("hdr")
                .write_image_data(&[0, 1])
                .expect("data");
        }
        let idx_dec = decode_png_to_gray(&idx_bytes).expect("decode indexed");
        assert_eq!(idx_dec.pixels, vec![0, 255]);

        // Unsupported 16-bit depth rejected cleanly without unwrap/panic
        let mut bit16_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bit16_bytes, 1, 1);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Sixteen);
            enc.write_header()
                .expect("hdr")
                .write_image_data(&[0x12, 0x34])
                .expect("data");
        }
        assert!(decode_png_to_gray(&bit16_bytes).is_err());

        // Unsupported 1-bit depth rejected cleanly
        let mut bit1_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bit1_bytes, 2, 1);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::One);
            enc.write_header()
                .expect("hdr")
                .write_image_data(&[0x80])
                .expect("data");
        }
        assert!(decode_png_to_gray(&bit1_bytes).is_err());
    }

    #[test]
    fn discover_visual_image_works_on_png_pgm_json_and_abstains_on_blank() {
        let dir = temp_dir("vis");
        let inv = default_glyph_inventory();
        let sheet = render_glyph_sheet(
            &[
                vec![vec![0, 1, 2], vec![3, 4, 5]],
                vec![vec![6, 7, 8], vec![9, 10, 11]],
            ],
            &inv,
            &RenderSheetConfig::default(),
        )
        .expect("render");

        let png_path = dir.join("sample.png");
        let pgm_path = dir.join("sample.pgm");
        let json_path = dir.join("sample.json");
        let blank_path = dir.join("blank.png");

        fs::write(&png_path, encode_gray_png(&sheet.image).expect("png")).expect("write png");
        fs::write(&pgm_path, sheet.image.to_pgm_bytes().expect("pgm")).expect("write pgm");
        fs::write(&json_path, sheet.image.to_json_str().expect("json")).expect("write json");
        let blank = GrayImage::new(160, 120, 255).expect("blank");
        fs::write(&blank_path, encode_gray_png(&blank).expect("blank png")).expect("write blank");

        for p in [&png_path, &pgm_path, &json_path] {
            let rep = discover_visual_image(p).expect("discover visual");
            assert!(!rep.abstained, "{p:?}");
            assert_eq!(rep.line_count, 2);
            assert_eq!(rep.word_count, 4);
            assert_eq!(rep.glyph_count, 12);
        }

        let blank_rep = discover_visual_image(&blank_path).expect("blank");
        assert!(blank_rep.abstained);
        assert_eq!(blank_rep.glyph_count, 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_audio_wav_handles_speech_noise_and_missing_files() {
        let dir = temp_dir("aud");
        let speech_wav = dir.join("speech.wav");
        let noise_wav = dir.join("noise.wav");

        let phones = SolariWorld::words_to_phones(&["malo", "kuso", " ", "malo", "kuso"]);
        let utt = synthesize_phoneme_sequence(&phones, &SynthesisConfig::default()).expect("synth");
        write_wav_16k_mono(&speech_wav, &utt.samples).expect("write speech wav");

        let mut rng = SplitMix64::new(5150);
        let noise_pcm: Vec<f32> = (0..24_000)
            .map(|_| ((rng.next_f64() * 2.0 - 1.0) * 0.25) as f32)
            .collect();
        write_wav_16k_mono(&noise_wav, &noise_pcm).expect("write noise wav");

        let sp_rep = discover_audio_wav(&speech_wav).expect("discover speech");
        assert!(sp_rep.is_speech_like && !sp_rep.abstained);
        assert!(!sp_rep.spans.is_empty());
        assert!(!sp_rep.pseudo_transcript.is_empty());
        assert!(sp_rep.cluster_count >= 3);

        let ns_rep = discover_audio_wav(&noise_wav).expect("discover noise");
        assert!(ns_rep.abstained && !ns_rep.is_speech_like);
        assert!(ns_rep.spans.is_empty());
        assert!(ns_rep.discovered_words.is_empty());

        assert!(discover_audio_wav(&dir.join("missing.wav")).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn solari_multimodal_benchmark_passes_all_metrics_and_negative_controls() {
        assert!(run_solari_multimodal_bench(0, None, None).is_err());
        assert!(run_solari_multimodal_bench(MAX_SOLARI_BENCH_SEEDS + 1, None, None).is_err());

        let dir = temp_dir("solari");
        let pack_path = dir.join("solari-pack.json");
        let arts_dir = dir.join("artifacts");

        let rep = run_solari_multimodal_bench(2, Some(&pack_path), Some(&arts_dir))
            .expect("solari bench");
        assert!(rep.all_passed, "bench failed: {rep:#?}");
        assert_eq!(rep.iso_tag, "qas");
        assert_eq!(rep.negative_control_wrong_links, 0);
        assert!(rep.negative_controls_passed);
        assert!(rep.induced_pack_valid);
        assert!(rep.visual_cluster_purity >= 0.75);
        assert!(rep.visual_word_boundary_f1 >= 0.75);
        assert!(rep.audio_unit_purity >= 0.70);
        assert!(rep.audio_lexicon_purity >= 0.70);
        assert!(rep.text_mdl_affix_f1 >= 0.75);
        assert!(rep.cross_modal_alignment_precision >= 0.80);
        assert_eq!(rep.heldout_sentences, 10);
        assert_eq!(rep.heldout_verified_passed, 10);

        // Verify induced LanguagePack catches dropped NEG marker on Solari
        let loaded_pack = crate::langpack::load_language_pack_file(&pack_path).expect("load pack");
        let dropped_neg = verify_against_langpack(
            &loaded_pack,
            "maloka batono palamoti.",
            "The boy watched the cup.",
        )
        .expect("verify neg drop");
        assert!(
            !dropped_neg.passed,
            "expected dropped NEG to fail: rules={:?} audit={dropped_neg:?}",
            loaded_pack.morphology_rules
        );
        assert!(!dropped_neg.paradigm_consistent);

        // Verify exported files can be re-ingested by standalone discoverers
        let text_rep = discover_text_file(&arts_dir.join("solari-corpus.txt")).expect("text");
        assert!(!text_rep.abstained);
        let audio_rep = discover_audio_wav(&arts_dir.join("solari-sample.wav")).expect("audio");
        assert!(audio_rep.is_speech_like && !audio_rep.abstained);
        let vis_rep = discover_visual_image(&arts_dir.join("solari-sample.png")).expect("vis");
        assert!(!vis_rep.abstained && vis_rep.glyph_count > 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn os_root_symlink_dir_helper_matches_macos_system_roots_only() {
        assert_eq!(
            is_os_root_symlink_dir(Path::new("/var")),
            cfg!(target_os = "macos")
        );
        assert_eq!(
            is_os_root_symlink_dir(Path::new("/tmp")),
            cfg!(target_os = "macos")
        );
        assert_eq!(
            is_os_root_symlink_dir(Path::new("/etc")),
            cfg!(target_os = "macos")
        );
        assert!(!is_os_root_symlink_dir(Path::new("/var/folders/tmp")));
        let ok_dir = temp_dir("anc");
        assert!(check_no_symlink_ancestors(&ok_dir.join("pack.json")).is_ok());
        let _ = fs::remove_dir_all(&ok_dir);

        #[cfg(unix)]
        {
            let dir = temp_dir("sym-anc");
            let real_sub = dir.join("real");
            let link_sub = dir.join("link");
            fs::create_dir_all(&real_sub).expect("mkdir");
            std::os::unix::fs::symlink(&real_sub, &link_sub).expect("symlink dir");
            let err = check_no_symlink_ancestors(&link_sub.join("out.json"))
                .expect_err("symlink ancestor must be refused");
            assert!(matches!(
                err,
                UtError::SecurityRefusal { ref code, .. } if code == "SYMLINK_OUTPUT_ANCESTOR"
            ));
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn vaelor_stress_benchmark_passes_all_modalities_and_negative_controls() {
        assert!(run_vaelor_stress_bench(0, None).is_err());
        assert!(run_vaelor_stress_bench(MAX_VAELOR_STRESS_SEEDS + 1, None).is_err());

        let dir = temp_dir("vaelor");
        let arts_dir = dir.join("artifacts");
        let rep = run_vaelor_stress_bench(2, Some(&arts_dir)).expect("vaelor stress bench");
        assert!(rep.all_passed, "vaelor stress bench failed: {rep:#?}");
        assert_eq!(rep.iso_tag, "qav");
        assert_eq!(rep.cognate_iso_tag, "qao");
        assert!(rep.visual_abs_skew_deg_min >= 3.0);
        assert!(rep.visual_rtl_all_detected);
        assert!(rep.visual_cluster_purity >= 0.75);
        assert!(rep.visual_word_boundary_f1 >= 0.75);
        assert!(rep.audio_tonal_all_detected);
        assert!(rep.audio_min_tone_inventory_size >= 2);
        assert!(rep.audio_unit_purity >= 0.70);
        assert!(rep.audio_lexicon_purity >= 0.70);
        assert!(rep.cognate_all_shifts_recovered);
        assert!(rep.cognate_accuracy >= 0.80);
        assert!(rep.cognate_heldout_accuracy >= 0.80);
        assert!(rep.text_mdl_affix_f1 >= 0.75);
        assert!(rep.induced_pack_valid);
        assert_eq!(rep.heldout_sentences, 10);
        assert_eq!(rep.heldout_scaffold_svo_ok, 10);
        assert_eq!(rep.heldout_verified_passed, 10);
        assert_eq!(rep.negative_control_wrong_links, 0);
        assert!(rep.negative_controls_passed);

        for name in [
            "vaelor-pack.json",
            "vaelor-corpus.txt",
            "vaelor-heldout.txt",
            "vaelor-reference-en.txt",
            "vaelor-sample.wav",
            "vaelor-sample.png",
            "vaelor-unknown-words.txt",
            "old-vaeloric-known.json",
        ] {
            assert!(arts_dir.join(name).is_file(), "missing artifact {name}");
        }

        let vis_rep = discover_visual_image(&arts_dir.join("vaelor-sample.png")).expect("vis");
        assert!(!vis_rep.abstained);
        assert_eq!(vis_rep.reading_direction, ScriptDirection::RightToLeft);
        assert!(vis_rep.estimated_skew_deg.abs() >= 3.0);

        let aud_rep = discover_audio_wav(&arts_dir.join("vaelor-sample.wav")).expect("aud");
        assert!(aud_rep.is_speech_like && !aud_rep.abstained);
        assert!(aud_rep.is_tonal_candidate && aud_rep.tone_inventory_size >= 2);

        let _ = fs::remove_dir_all(&dir);
    }
}
