use super::*;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use ut_audio::{AcousticUnitConfig, decode_audio_file, discover_acoustic_units};
use ut_core::{UtError, UtResult};
use ut_engine::discovery::{Kind, Packet};
use ut_engine::multimodal_discover::{MAX_AUDIO_DISCOVER_BYTES, MAX_IMAGE_FILE_BYTES};
use ut_first_contact::{
    GrayImage, InkPolarity, LineMode, ScriptClassEstimate, ScriptDirection, VisualScriptConfig,
    analyze_visual_script,
};

const MAX_UI_TRANSCRIPT_CHARS: usize = 2000;
const MAX_DISPLAYED_WORDS: usize = 12;

pub fn install(ui: &MainWindow) {
    let session = RefCell::new(None::<Packet>);
    let weak = ui.as_weak();
    ui.on_archive(move |action| {
        let Some(ui) = weak.upgrade() else { return };
        let mut current = session.borrow_mut();
        let result = run(&ui, &mut current, action.as_str());
        match result {
            Ok(Some(message)) => {
                if !matches!(
                    action.as_str(),
                    "segment" | "compare" | "inspect-image" | "inspect-audio"
                ) && let Some(p) = current.as_ref()
                {
                    ui.set_archive_output(p.display().into());
                }
                ui.set_archive_status(message.into());
                ui.set_active_tab(6);
                ui.set_archive_mode(true);
                ui.set_pattern_mode(false);
            }
            Ok(None) => {}
            Err(e) => {
                if action == "handoff" {
                    ui.set_quick_status(e.to_string().into());
                } else {
                    ui.set_archive_status(e.to_string().into());
                }
            }
        }
    });
}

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

fn sanitize_single_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn sanitize_and_truncate(text: &str, max_chars: usize) -> String {
    let cleaned: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .map(|c| {
            if c == '\n' || c == '\t' || !c.is_control() {
                c
            } else {
                ' '
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    match trimmed.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}… (truncated)", &trimmed[..idx]),
        None => trimmed.to_string(),
    }
}

fn script_class_label(class: ScriptClassEstimate) -> &'static str {
    match class {
        ScriptClassEstimate::Abstained => "Abstained",
        ScriptClassEstimate::Abjad => "Abjad",
        ScriptClassEstimate::Alphabet => "Alphabet",
        ScriptClassEstimate::Abugida => "Abugida",
        ScriptClassEstimate::Syllabary => "Syllabary",
        ScriptClassEstimate::Logography => "Logography",
    }
}

fn direction_label(dir: ScriptDirection) -> &'static str {
    match dir {
        ScriptDirection::LeftToRight => "Left-to-right",
        ScriptDirection::RightToLeft => "Right-to-left",
        ScriptDirection::TopToBottom => "Top-to-bottom",
    }
}

fn line_mode_label(mode: LineMode) -> &'static str {
    match mode {
        LineMode::Horizontal => "Horizontal lines",
        LineMode::VerticalColumns => "Vertical columns",
    }
}

fn ink_polarity_label(polarity: InkPolarity) -> &'static str {
    match polarity {
        InkPolarity::DarkOnLight => "Dark ink on light background",
        InkPolarity::LightOnDark => "Light ink on dark background",
    }
}

fn read_visual_preprocessing_details(path: &Path) -> UtResult<(String, f64)> {
    let bytes = read_bounded_regular_bytes(path, MAX_IMAGE_FILE_BYTES, "Visual script file")?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let image = match ext.as_str() {
        "png" => ut_engine::decode_png_to_gray(&bytes)?,
        "pgm" => GrayImage::from_pgm_bytes(&bytes)?,
        "json" => {
            let text = std::str::from_utf8(&bytes).map_err(|_| UtError::UnsupportedInput {
                code: "INVALID_JSON_UTF8".into(),
                message: "Visual JSON raster must be valid UTF-8.".into(),
            })?;
            GrayImage::from_json_str(text)?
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
    let detailed = analyze_visual_script(&image, &VisualScriptConfig::default())?;
    Ok((detailed.binarization_mode, detailed.estimated_skew_deg))
}

fn read_audio_tonal_details(
    path: &Path,
    report: &ut_engine::AudioDiscoveryReport,
) -> UtResult<(usize, bool)> {
    if report.duration_ms == 0 {
        return Ok((0, false));
    }
    let canonical =
        validate_regular_non_symlink_file(path, MAX_AUDIO_DISCOVER_BYTES, "Audio file")?;
    let decoded = decode_audio_file(&canonical, false)?;
    if decoded.samples_mono_f32.is_empty() {
        return Ok((0, false));
    }
    let raw = discover_acoustic_units(
        &decoded.samples_mono_f32,
        decoded.sample_rate,
        &AcousticUnitConfig::default(),
    );
    Ok((raw.tone_inventory_size, raw.is_tonal_candidate))
}

/// Run offline visual script discovery on a `.png`, `.pgm`, or `.json` file and format
/// `(archive_output_text, status_line)` without modifying any packet or writing to disk.
pub fn inspect_visual_file_summary(path: &Path) -> UtResult<(String, String)> {
    let report = ut_engine::discover_visual_image(path)?;
    let (binarization_mode, estimated_skew_deg) = read_visual_preprocessing_details(path)?;
    let bin_mode_clean = if binarization_mode.trim().is_empty() {
        "none".to_string()
    } else {
        sanitize_single_line(&binarization_mode)
    };
    let class_name = script_class_label(report.script_class);
    let reason_clean = report
        .abstention_reason
        .as_deref()
        .map(sanitize_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "No usable glyph structure found.".to_string());
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| sanitize_single_line(&path.display().to_string()));
    let transcript = if report.glyph_transcript.trim().is_empty() {
        "(none)".to_string()
    } else {
        sanitize_and_truncate(&report.glyph_transcript, MAX_UI_TRANSCRIPT_CHARS)
    };
    let note = sanitize_single_line(&report.entropy_profile.diagnostic_note);

    let mut out = String::new();
    let _ = writeln!(out, "Offline visual script inspection (read-only)");
    let _ = writeln!(out, "File: {file_name}");
    let _ = writeln!(
        out,
        "Format: {} ({} x {} px)",
        sanitize_single_line(&report.format),
        report.width,
        report.height
    );
    if report.abstained {
        let _ = writeln!(out, "Status: Abstained — {reason_clean}");
    } else {
        let _ = writeln!(out, "Status: Active (abstained: false)");
    }
    let _ = writeln!(out, "Script class: {class_name}");
    let _ = writeln!(out, "Binarization mode: {bin_mode_clean}");
    let _ = writeln!(out, "Estimated skew: {estimated_skew_deg:.2} deg");
    let _ = writeln!(
        out,
        "Reading direction: {}",
        direction_label(report.reading_direction)
    );
    let _ = writeln!(out, "Line mode: {}", line_mode_label(report.line_mode));
    let _ = writeln!(
        out,
        "Ink polarity: {}",
        ink_polarity_label(report.ink_polarity)
    );
    let _ = writeln!(
        out,
        "Counts: {} lines, {} words, {} glyphs, {} unique clusters",
        report.line_count, report.word_count, report.glyph_count, report.unique_cluster_count
    );
    let _ = writeln!(
        out,
        "Entropy diagnostics: H1={:.3} bits, H2|1={:.3} bits, excess_MI={:.3} bits, zipf_slope={:.3}, ZM_alpha={:.3}, ZM_R2={:.3}, regime={:?}",
        report.unigram_entropy_bits,
        report.conditional_bigram_entropy_bits,
        report.entropy_profile.excess_bigram_mi_bits,
        report.zipf_slope,
        report.entropy_profile.zipf_mandelbrot_alpha,
        report.entropy_profile.zipf_mandelbrot_r2,
        report.entropy_profile.regime
    );
    if !note.is_empty() {
        let _ = writeln!(out, "Entropy note: {note}");
    }
    let _ = writeln!(out, "\nGlyph transcript:\n{transcript}");

    let status_line = if report.abstained {
        format!("Visual inspection abstained ({class_name}): {reason_clean}")
    } else {
        format!(
            "Visual script inspected ({class_name}): {} lines, {} words, {} glyphs, {} unique clusters (skew {estimated_skew_deg:.2} deg, {bin_mode_clean}).",
            report.line_count, report.word_count, report.glyph_count, report.unique_cluster_count
        )
    };
    Ok((out, status_line))
}

/// Run offline WAV acoustic discovery and format `(archive_output_text, status_line)`
/// without modifying any packet or writing to disk.
pub fn inspect_audio_file_summary(path: &Path) -> UtResult<(String, String)> {
    let report = ut_engine::discover_audio_wav(path)?;
    let (tone_inventory_size, is_tonal_candidate) = read_audio_tonal_details(path, &report)?;
    let decoder = sanitize_single_line(&report.decoder_used);
    let reason_clean = report
        .abstention_reason
        .as_deref()
        .map(sanitize_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Input does not appear speech-like.".to_string());
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| sanitize_single_line(&path.display().to_string()));
    let pseudo_transcript = if report.pseudo_transcript.trim().is_empty() {
        "(none)".to_string()
    } else {
        sanitize_and_truncate(&report.pseudo_transcript, MAX_UI_TRANSCRIPT_CHARS)
    };

    let mut out = String::new();
    let _ = writeln!(out, "Offline audio acoustic inspection (read-only)");
    let _ = writeln!(out, "File: {file_name}");
    let _ = writeln!(out, "Decoder used: {decoder}");
    let _ = writeln!(out, "Sample rate: {} Hz", report.sample_rate);
    let _ = writeln!(out, "Duration: {} ms", report.duration_ms);
    if report.abstained {
        let _ = writeln!(
            out,
            "Status: Abstained (is_speech_like: {}) — {reason_clean}",
            report.is_speech_like
        );
    } else {
        let _ = writeln!(
            out,
            "Status: Active (is_speech_like: {}, abstained: false)",
            report.is_speech_like
        );
    }
    let _ = writeln!(
        out,
        "Voiced ratio: {:.1}% ({:.3})",
        report.voiced_ratio * 100.0,
        report.voiced_ratio
    );
    let _ = writeln!(
        out,
        "Acoustic units: {} clusters, {} motifs, {} spans, mean_silhouette={:.3}",
        report.cluster_count,
        report.motif_cluster_count,
        report.spans.len(),
        report.mean_silhouette
    );
    let _ = writeln!(out, "Tone inventory size: {tone_inventory_size}");
    let _ = writeln!(out, "Tonal candidate: {is_tonal_candidate}");
    let _ = writeln!(out, "Discovered words: {}", report.discovered_words.len());
    if !report.discovered_words.is_empty() {
        let preview: Vec<String> = report
            .discovered_words
            .iter()
            .take(MAX_DISPLAYED_WORDS)
            .map(|w| {
                format!(
                    "{} [{}] (x{})",
                    sanitize_single_line(&w.word_id),
                    sanitize_single_line(&w.canonical_units.join("-")),
                    w.utterance_count
                )
            })
            .collect();
        let suffix = if report.discovered_words.len() > MAX_DISPLAYED_WORDS {
            format!(
                " … (+{} more)",
                report.discovered_words.len() - MAX_DISPLAYED_WORDS
            )
        } else {
            String::new()
        };
        let _ = writeln!(out, "Word forms: {}{}", preview.join(", "), suffix);
    }
    let _ = writeln!(out, "\nPseudo-transcript:\n{pseudo_transcript}");

    let status_line = if report.abstained {
        format!(
            "Audio inspection abstained (speech_like={}): {reason_clean}",
            report.is_speech_like
        )
    } else {
        format!(
            "Audio inspected ({decoder}, {} Hz, {} ms): {} clusters, {} discovered words, tone_inventory={tone_inventory_size} (tonal={is_tonal_candidate}).",
            report.sample_rate,
            report.duration_ms,
            report.cluster_count,
            report.discovered_words.len()
        )
    };
    Ok((out, status_line))
}

fn run(ui: &MainWindow, session: &mut Option<Packet>, action: &str) -> UtResult<Option<String>> {
    if action == "inspect-image" {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Inspect script image")
            .add_filter("Script image", &["png", "pgm", "json"])
            .pick_file()
        else {
            return Ok(None);
        };
        let (summary, status_line) = inspect_visual_file_summary(&path)?;
        ui.set_archive_output(summary.into());
        return Ok(Some(status_line));
    }
    if action == "inspect-audio" {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Inspect WAV recording")
            .add_filter("WAV audio", &["wav"])
            .pick_file()
        else {
            return Ok(None);
        };
        let (summary, status_line) = inspect_audio_file_summary(&path)?;
        ui.set_archive_output(summary.into());
        return Ok(Some(status_line));
    }
    let mut p = session.clone().unwrap_or_else(Packet::empty);
    let message = match action {
        "handoff" => {
            let text = ui.get_quick_source().to_string();
            let report = ut_engine::identify_route(
                ut_core::identify_text(&text),
                ui.get_source_lang().as_str(),
                Some(ui.get_target_lang().as_str()),
                ui.get_backend_spec().as_str(),
            )?;
            p.add_text("From Translate".into(), text, Some(&report))?;
            "Original text and identification copied into this local session. Save a packet to keep it."
        }
        "new" => {
            if session.is_some()
                && !confirm_removal(
                    "Discard this in-memory set of observations? Saved packets stay intact.".into(),
                )
            {
                return Ok(None);
            }
            *session = None;
            ui.set_archive_output("".into());
            return Ok(Some(
                "Add a UTF-8 transcription or use Explore in Translate.".into(),
            ));
        }
        "add" | "open" | "import" => {
            let Some(path) = rfd::FileDialog::new().pick_file() else {
                return Ok(None);
            };
            match action {
                "open" => {
                    if session.is_some()
                        && !confirm_removal(
                            "Replace this in-memory set with the saved packet?".into(),
                        )
                    {
                        return Ok(None);
                    }
                    p = Packet::open(&path)?;
                    "Reopened the evidence. Findings were recomputed."
                }
                "import" => {
                    p.import_anchors(&path)?;
                    "Checked the cited lines and imported the examples."
                }
                _ => {
                    p.add_file(&path)?;
                    "Checked the transcription. Identical copies count once."
                }
            }
        }
        "compare" => {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Transcription", &["txt", "md"])
                .pick_file()
            else {
                return Ok(None);
            };
            let comparison = p.compare_file(&path)?;
            ui.set_archive_output(format!("{}\n\n{}", comparison.display(), p.display()).into());
            return Ok(Some(
                "Only existing citations were used. The separate document stays out of the packet."
                    .into(),
            ));
        }
        "worksheet" => {
            let document = ui
                .get_anchor_doc()
                .trim()
                .parse()
                .map_err(|_| UtError::Usage("Enter a document number.".into()))?;
            let Some(path) = rfd::FileDialog::new()
                .set_file_name("worksheet.json")
                .save_file()
            else {
                return Ok(None);
            };
            p.worksheet(document, &path)?;
            return Ok(Some(format!(
                "Saved a worksheet for document {document}. Edit kind and meaning, then choose Import."
            )));
        }
        "save" | "export" => {
            let export = action == "export";
            let Some(path) = rfd::FileDialog::new()
                .set_file_name(if export {
                    "findings.json"
                } else {
                    "evidence.json"
                })
                .save_file()
            else {
                return Ok(None);
            };
            p.save(&path, false, export)?;
            return Ok(Some(format!("Saved a new copy at {}", path.display())));
        }
        "anchor" | "segment" => {
            let index = |n: SharedString| {
                n.trim()
                    .parse()
                    .map_err(|_| UtError::Usage("Enter the document and line numbers.".into()))
            };
            if action == "segment" {
                let result = p.segment(
                    index(ui.get_anchor_doc())?,
                    index(ui.get_anchor_line())?,
                    ui.get_anchor_signal().trim(),
                )?;
                ui.set_archive_output(format!("{}\n\n{}", result.display(), p.display()).into());
                return Ok(Some(
                    "Showing possible splits above the original lines. No citations changed."
                        .into(),
                ));
            }
            let kind = match ui.get_anchor_kind().as_str() {
                "name" => Kind::Name,
                "parallel" => Kind::Parallel,
                "grammar" => Kind::Grammar,
                _ => Kind::Glossary,
            };
            p.anchor(
                index(ui.get_anchor_doc())?,
                index(ui.get_anchor_line())?,
                ui.get_anchor_signal().trim().into(),
                ui.get_anchor_meaning().trim().into(),
                kind,
            )?;
            "Added a proposed reading. No translation memory changed."
        }
        "undo" => {
            p.undo(None)?;
            "Retracted the last active citation. History retained."
        }
        _ => return Err(UtError::Usage("Unknown action.".into())),
    };
    *session = Some(p);
    Ok(Some(message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{prefix}-{}", ut_core::JobId::new()));
            fs::create_dir_all(&dir).expect("create temp test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn inspect_visual_file_summary_reads_bank_png_without_abstaining() {
        let bank_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/eval/bank.png");
        let (output, status) =
            inspect_visual_file_summary(&bank_path).expect("inspect bank.png visual summary");

        assert!(
            output.contains("Status: Active (abstained: false)"),
            "expected non-abstained visual output, got:\n{output}"
        );
        assert!(
            !status.to_ascii_lowercase().contains("abstained"),
            "unexpected abstention in status: {status}"
        );
        assert!(
            output.contains("10 words") && status.contains("10 words"),
            "expected '10 words' in output/status:\n{output}\nstatus: {status}"
        );
        assert!(
            output.contains("37 glyphs") && status.contains("37 glyphs"),
            "expected '37 glyphs' in output/status:\n{output}\nstatus: {status}"
        );
        for required_field in [
            "Script class:",
            "Binarization mode:",
            "Estimated skew:",
            "Reading direction:",
            "Line mode:",
            "Entropy diagnostics:",
        ] {
            assert!(
                output.contains(required_field),
                "missing '{required_field}' in output:\n{output}"
            );
        }
        let transcript_part = output
            .split("Glyph transcript:\n")
            .nth(1)
            .expect("Glyph transcript section")
            .trim();
        assert!(
            !transcript_part.is_empty() && transcript_part != "(none)",
            "expected non-empty glyph_transcript, got '{transcript_part}'"
        );
    }

    #[test]
    fn inspect_visual_file_summary_abstains_cleanly_on_blank_pgm() {
        let dir = TempDirGuard::new("ut-discover-vis");
        let blank_pgm = dir.path().join("blank.pgm");
        let img = GrayImage::new(160, 120, 255).expect("blank image");
        let bytes = img.to_pgm_bytes().expect("pgm bytes");
        fs::write(&blank_pgm, bytes).expect("write blank.pgm");

        let (output, status) =
            inspect_visual_file_summary(&blank_pgm).expect("blank PGM should abstain cleanly");
        assert!(
            output.contains("Status: Abstained"),
            "expected Abstained in output:\n{output}"
        );
        assert!(
            status.contains("Visual inspection abstained"),
            "expected abstained status line, got: {status}"
        );
        assert!(
            output.contains("0 words, 0 glyphs"),
            "expected zero word/glyph counts in output:\n{output}"
        );
    }

    #[test]
    fn inspect_audio_file_summary_abstains_on_pure_sine_accepts_speech_and_errors_on_missing() {
        let dir = TempDirGuard::new("ut-discover-aud");

        // 1. Pure 440 Hz sine wave -> must abstain cleanly without erroring.
        let sine_wav = dir.path().join("pure_sine.wav");
        let sine_pcm: Vec<f32> = (0..24_000)
            .map(|i| 0.35 * (2.0 * std::f32::consts::PI * 440.0 * (i as f32) / 16_000.0).sin())
            .collect();
        ut_audio::write_wav_16k_mono(&sine_wav, &sine_pcm).expect("write sine wav");

        let (sine_out, sine_status) =
            inspect_audio_file_summary(&sine_wav).expect("pure sine summary");
        assert!(
            sine_out.contains("Status: Abstained (is_speech_like: false)"),
            "expected abstention on pure sine:\n{sine_out}"
        );
        assert!(
            sine_status.contains("Audio inspection abstained (speech_like=false)"),
            "unexpected pure-sine status: {sine_status}"
        );
        assert!(
            sine_out.contains("Sample rate: 16000 Hz"),
            "missing sample rate:\n{sine_out}"
        );
        assert!(
            sine_out.contains("Tone inventory size:"),
            "missing tone_inventory_size:\n{sine_out}"
        );

        // 2. Synthesized speech WAV -> non-abstained acoustic discovery + bounded pseudo_transcript.
        let speech_wav = dir.path().join("speech.wav");
        let phones = [
            "m", "a:H", "l", "o:L", " ", "k", "u:H", "s", "o:L", " ", "m", "a:H", "l", "o:L", " ",
            "k", "u:H", "s", "o:L",
        ];
        let utt =
            ut_audio::synthesize_phoneme_sequence(&phones, &ut_audio::SynthesisConfig::default())
                .expect("synth speech");
        ut_audio::write_wav_16k_mono(&speech_wav, &utt.samples).expect("write speech wav");

        let (speech_out, speech_status) =
            inspect_audio_file_summary(&speech_wav).expect("speech summary");
        assert!(
            speech_out.contains("Status: Active (is_speech_like: true, abstained: false)"),
            "expected active speech output:\n{speech_out}"
        );
        assert!(
            !speech_status.to_ascii_lowercase().contains("abstained"),
            "unexpected abstention in speech status: {speech_status}"
        );
        for required_field in [
            "Decoder used:",
            "Voiced ratio:",
            "Acoustic units:",
            "Tone inventory size:",
            "Tonal candidate:",
            "Discovered words:",
            "Pseudo-transcript:",
        ] {
            assert!(
                speech_out.contains(required_field),
                "missing '{required_field}' in speech output:\n{speech_out}"
            );
        }
        let pseudo_part = speech_out
            .split("Pseudo-transcript:\n")
            .nth(1)
            .expect("Pseudo-transcript section")
            .trim();
        assert!(
            !pseudo_part.is_empty() && pseudo_part != "(none)",
            "expected non-empty pseudo_transcript, got '{pseudo_part}'"
        );

        // 3. Missing file -> clean UtError.
        let missing = dir.path().join("missing.wav");
        assert!(inspect_audio_file_summary(&missing).is_err());
    }

    #[test]
    fn sanitize_and_truncate_handles_unicode_boundaries_and_control_chars() {
        let raw = "  alpha\x07\x1b[31mβγδ  ";
        let truncated = sanitize_and_truncate(raw, 13);
        assert!(!truncated.contains('\x07') && !truncated.contains('\x1b'));
        assert!(truncated.ends_with("… (truncated)"), "{truncated}");

        let clean = sanitize_single_line("line1\n\tline2\r\n");
        assert_eq!(clean, "line1 line2");
    }

    #[test]
    fn discover_tab_inspect_buttons_have_unique_labels_and_invoke_archive_actions() {
        thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !READY.replace(true) {
            i_slint_backend_testing::init_no_event_loop();
        }
        let app = MainWindow::new().expect("window");
        app.set_active_tab(6);
        app.set_archive_mode(true);
        app.set_pattern_mode(false);

        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        app.on_archive(move |action| log.borrow_mut().push(action.to_string()));

        for (label, expected_action) in [
            ("Inspect image", "inspect-image"),
            ("Inspect audio", "inspect-audio"),
        ] {
            let found: Vec<_> = ElementHandle::find_by_accessible_label(&app, label)
                .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
                .collect();
            assert_eq!(found.len(), 1, "expected 1 '{label}' button");
            found[0].invoke_accessible_default_action();
            assert_eq!(
                seen.borrow().last().map(String::as_str),
                Some(expected_action),
                "button '{label}' did not fire '{expected_action}'"
            );
        }
    }
}
