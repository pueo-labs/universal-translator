use super::*;
use std::time::Duration;

#[derive(PartialEq, Eq)]
struct SessionKey {
    config: WorkerConfig,
    backend: String,
    project: String,
    source: String,
    target: String,
    settings: ut_core::ContentHash,
    runtime: [Option<std::ffi::OsString>; 11],
}

/// One synchronous request at a time. No input, translation, KV or output cache.
#[derive(Default)]
pub struct QuickSession {
    active: Option<(SessionKey, WorkerSupervisor, Instant)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuickTiming {
    pub reused: bool,
    pub startup_ms: u64,
    pub compute_ms: u64,
    pub total_ms: u64,
}

#[derive(Debug)]
pub struct QuickResult {
    pub translation: String,
    pub model: ModelExecutionInfo,
    pub warnings: Vec<Warning>,
    pub timing: QuickTiming,
}

impl QuickSession {
    pub fn clear(&mut self) {
        self.active = None;
    }

    /// The desktop also calls this on an idle timer, without queuing behind active work.
    pub fn expire(&mut self) {
        if self
            .active
            .as_ref()
            .is_some_and(|(_, _, at)| at.elapsed() >= Duration::from_secs(30))
        {
            self.clear();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn translate(
        &mut self,
        project: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        backend_spec: &str,
        worker_exe: &Path,
        glossary: Option<&Glossary>,
        style: &StyleProfile,
        cancel: &CancelToken,
    ) -> UtResult<QuickResult> {
        self.translate_with_notes(
            project,
            text,
            source_lang,
            target_lang,
            backend_spec,
            worker_exe,
            glossary,
            style,
            &[],
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn translate_with_notes(
        &mut self,
        project: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        backend_spec: &str,
        worker_exe: &Path,
        glossary: Option<&Glossary>,
        style: &StyleProfile,
        translator_notes: &[String],
        cancel: &CancelToken,
    ) -> UtResult<QuickResult> {
        self.translate_inner(
            project,
            text,
            source_lang,
            target_lang,
            backend_spec,
            worker_exe,
            glossary,
            style,
            translator_notes,
            None,
            true,
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn translate_span_checked(
        &mut self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        backend_spec: &str,
        worker_exe: &Path,
        glossary: Option<&Glossary>,
        style: &StyleProfile,
        locator: ut_core::Locator,
        cancel: &CancelToken,
    ) -> UtResult<(String, bool, Vec<Warning>, ModelExecutionInfo)> {
        let res0 = self.translate_inner(
            "",
            text,
            source_lang,
            target_lang,
            backend_spec,
            worker_exe,
            glossary,
            style,
            &[],
            None,
            false,
            cancel,
        )?;
        let report = ut_core::identify_text(text).with_source(source_lang)?;
        let eff_src = report.source()?;
        let cfg = QaConfig::new(eff_src, target_lang);
        let allow_multi = text.contains('\n');
        let (acc0, warns0) = crate::evaluate_wire_segment(
            text,
            &res0.translation,
            locator.clone(),
            &cfg,
            glossary,
            allow_multi,
        );
        let directives = crate::repair::build_repair_counter_evidence(&warns0);
        let feedback = if !directives.is_empty() {
            Some(directives.join("; "))
        } else if !acc0 {
            Some(
                "[DegradedFormatting] Keep segment non-empty and preserve inline structure.".into(),
            )
        } else {
            None
        };

        let (best_text, accepted, warnings, model) = if let Some(fb) = feedback {
            let res1 = self.translate_inner(
                "",
                text,
                source_lang,
                target_lang,
                backend_spec,
                worker_exe,
                glossary,
                style,
                &[],
                Some(&fb),
                false,
                cancel,
            )?;
            let (acc1, warns1) = crate::evaluate_wire_segment(
                text,
                &res1.translation,
                locator,
                &cfg,
                glossary,
                allow_multi,
            );
            let s0 = (usize::from(!acc0), warns0.len());
            let s1 = (usize::from(!acc1), warns1.len());
            if s1 < s0 && s1.0 <= s0.0 {
                (res1.translation, acc1, warns1, res1.model)
            } else {
                (res0.translation, acc0, warns0, res0.model)
            }
        } else {
            (res0.translation, acc0, warns0, res0.model)
        };

        let final_text = if accepted {
            best_text
        } else {
            text.to_string()
        };
        Ok((final_text, accepted, warnings, model))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn translate_candidate(
        &mut self,
        project: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        backend_spec: &str,
        worker_exe: &Path,
        glossary: Option<&Glossary>,
        style: &StyleProfile,
        retry_feedback: Option<&str>,
        cancel: &CancelToken,
    ) -> UtResult<QuickResult> {
        self.translate_candidate_with_notes(
            project,
            text,
            source_lang,
            target_lang,
            backend_spec,
            worker_exe,
            glossary,
            style,
            &[],
            retry_feedback,
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn translate_candidate_with_notes(
        &mut self,
        project: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        backend_spec: &str,
        worker_exe: &Path,
        glossary: Option<&Glossary>,
        style: &StyleProfile,
        translator_notes: &[String],
        retry_feedback: Option<&str>,
        cancel: &CancelToken,
    ) -> UtResult<QuickResult> {
        self.translate_inner(
            project,
            text,
            source_lang,
            target_lang,
            backend_spec,
            worker_exe,
            glossary,
            style,
            translator_notes,
            retry_feedback,
            false,
            cancel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn translate_inner(
        &mut self,
        project: &str,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        backend_spec: &str,
        worker_exe: &Path,
        glossary: Option<&Glossary>,
        style: &StyleProfile,
        translator_notes: &[String],
        retry_feedback: Option<&str>,
        enforce_qa_gate: bool,
        cancel: &CancelToken,
    ) -> UtResult<QuickResult> {
        ut_core::validate_lang_code(source_lang, true)?;
        ut_core::validate_lang_code(target_lang, false)?;
        if cancel.is_cancelled() {
            self.clear();
            return Err(UtError::Cancelled);
        }
        let start = Instant::now();
        if text.trim().is_empty() || text.len() > 4 * 1024 * 1024 {
            return Err(UtError::Usage("Enter text up to 4 MiB.".into()));
        }
        if text
            .split(['\r', '\n'])
            .filter(|line| !line.trim().is_empty())
            .take(513)
            .count()
            > 512
        {
            return Err(UtError::Usage(
                "For more than 512 lines, use a text file job.".into(),
            ));
        }
        let job_id = JobId::new();
        let report = ut_core::identify_text(text).with_source(source_lang)?;
        let effective_src = report.source()?;
        let cfg = resolve_worker_config(worker_exe, backend_spec, effective_src, target_lang)?;
        let key = SessionKey {
            config: cfg,
            backend: backend_spec.into(),
            project: project.into(),
            source: effective_src.into(),
            target: target_lang.into(),
            settings: sha256_bytes(&serde_json::to_vec(&(glossary, style))?),
            runtime: [
                "UT_OLLAMA_PORT",
                "UT_OLLAMA_CTX",
                "UT_LLAMA_SERVER",
                "UT_LLAMA_STARTUP_SECONDS",
                "UT_LLAMA_DEVICE",
                "UT_LLAMA_THREADS",
                "UT_INDEX_DIR",
                "UT_HY_DIR",
                "UT_LLAMA_CLI",
                "UT_LLAMA_CTX_SIZE",
                "UT_LLAMA_CACHE_RAM",
            ]
            .map(std::env::var_os),
        };
        self.expire();
        let previous = self.active.take().filter(|(old, _, _)| old == &key);
        let reused = previous.is_some();
        let worker_start = Instant::now();
        let mut sup = match previous {
            Some((_, worker, _)) => worker,
            None => WorkerSupervisor::spawn_cancellable(&key.config, cancel)?,
        };
        let startup_ms = worker_start.elapsed().as_millis() as u64;
        let model = sup.model_info.clone();
        let bound_glossary = if source_lang.eq_ignore_ascii_case("auto") {
            glossary.map(|g| {
                let mut cloned = g.clone();
                cloned.bind_auto_source_locale(effective_src);
                cloned
            })
        } else {
            None
        };
        let effective_glossary = bound_glossary.as_ref().or(glossary);

        // Keep authored line endings, paragraph breaks and indentation outside the model.
        // Build the result privately until every line has passed its own checks.
        let mut translation = String::with_capacity(text.len());
        let mut warnings = Vec::new();
        let mut compute_ms = 0u64;
        let lines: Vec<&str> = text.split_inclusive(['\r', '\n']).collect();
        let mut msg_past_context: Vec<ut_core::prompt::ContextPair> = Vec::new();
        for (index, &line) in lines.iter().enumerate() {
            let line_text = line.trim();
            if line_text.is_empty() {
                translation.push_str(line);
                continue;
            }
            let src_ir = SegmentIr::from_wire_input(line_text).map_err(|errors| {
                UtError::Usage(format!("Check the source markup. {}", errors[0]))
            })?;
            let start_byte = line.len() - line.trim_start().len();
            let matched = effective_glossary
                .map(|g| g.match_source(line_text, effective_src, target_lang))
                .unwrap_or_default();
            let next_source = lines[index + 1..]
                .iter()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .map(ToString::to_string);
            let req = TranslationRequest {
                job_id: job_id.clone(),
                segment_id: format!("text:{index}"),
                source_lang: effective_src.to_string(),
                target_lang: target_lang.to_string(),
                source_wire: line_text.to_string(),
                matched_terms: matched,
                style: style.clone(),
                past_context: msg_past_context.clone(),
                fuzzy_examples: vec![],
                retry_feedback: retry_feedback.map(str::to_string),
                section_heading: None,
                next_source,
                translator_notes: translator_notes.to_vec(),
            };
            // Taking the worker out of the slot makes every error and cancellation discard it.
            let (out, _, elapsed) = sup.translate(req, PromptConfig::default(), cancel)?;
            if cancel.is_cancelled() {
                return Err(UtError::Cancelled);
            }
            let out = out.trim();
            let mut line_accepted = true;
            if enforce_qa_gate {
                let tgt_ir = src_ir.parse_wire_output(out).map_err(|errors| {
                    UtError::QaThresholdTripped(format!(
                        "Translation changed protected markup. {}",
                        errors[0]
                    ))
                })?;
                let qa = ut_core::check_segment_qa(
                    &src_ir,
                    &tgt_ir,
                    effective_glossary,
                    None,
                    &QaConfig::new(effective_src, target_lang),
                );
                if qa.has_blocking() || out.is_empty() || out.contains(['\r', '\n']) {
                    let messages = qa
                        .warnings
                        .iter()
                        .map(|w| w.message.as_str())
                        .collect::<Vec<_>>()
                        .join(" ");
                    return Err(UtError::QaThresholdTripped(format!(
                        "No safe translation was produced. {messages}"
                    )));
                }
                warnings.extend(qa.warnings);
            } else if let Ok(tgt_ir) = src_ir.parse_wire_output(out) {
                let qa = ut_core::check_segment_qa(
                    &src_ir,
                    &tgt_ir,
                    effective_glossary,
                    None,
                    &QaConfig::new(effective_src, target_lang),
                );
                if qa.has_blocking() || out.is_empty() || out.contains(['\r', '\n']) {
                    line_accepted = false;
                }
                warnings.extend(qa.warnings);
            } else {
                line_accepted = false;
            }
            if cancel.is_cancelled() {
                return Err(UtError::Cancelled);
            }

            if line_accepted {
                msg_past_context.push(ut_core::prompt::ContextPair {
                    source: line_text.to_string(),
                    target: out.to_string(),
                });
                if msg_past_context.len() > 3 {
                    msg_past_context.remove(0);
                }
            }

            translation.push_str(&line[..start_byte]);
            translation.push_str(out);
            translation.push_str(&line[start_byte + line_text.len()..]);
            if translation.len() > 16 * 1024 * 1024 {
                return Err(UtError::Usage("Quick Text result exceeds 16 MiB.".into()));
            }
            compute_ms = compute_ms.saturating_add(elapsed);
        }
        sup.flush_state()?;
        self.active = Some((key, sup, Instant::now()));
        Ok(QuickResult {
            translation,
            warnings,
            model,
            timing: QuickTiming {
                reused,
                startup_ms,
                compute_ms,
                total_ms: start.elapsed().as_millis() as u64,
            },
        })
    }
}
