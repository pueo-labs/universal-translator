use std::collections::{BTreeMap, HashMap, HashSet};

use super::*;
use ut_formats::{
    CatalogContextMap, JSON_CATALOG_FORMAT_LABEL, JSON_CATALOG_PART_PATH, JsonCatalogDocument,
    catalog_char_len, encode_catalog_review_edit, extract_json_catalog_segments,
    format_catalog_locator_display, format_catalog_translator_note, parse_json_catalog_strict,
    render_catalog_ir, splice_json_catalog, translate_catalog_icu_strict,
    translate_catalog_leaf_strict, verify_json_catalog_output, verify_placeholder_parity,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn translate_json_catalog_job(
    store: &mut UtStore,
    doc_rev_id: &str,
    source_sha256: &ut_core::ContentHash,
    src: &str,
    doc: &JsonCatalogDocument,
    previous_project_glossary: Option<&Glossary>,
    supervisor: &mut WorkerSupervisor,
    project_tm: Vec<TmEntry>,
    style_hash: String,
    job_id: &JobId,
    opts: &TranslateJobOptions,
    prompt_cfg: PromptConfig,
    langpack: Option<&langpack::LanguagePack>,
    cancel: &CancelToken,
) -> UtResult<(Vec<u8>, Coverage, Vec<Warning>, String)> {
    let ctx_map = opts.catalog_context.as_ref();
    let canonical_list = if store.doc_rev_exists(doc_rev_id)? {
        store
            .load_doc_segments(doc_rev_id)?
            .into_iter()
            .map(|s| s.segment)
            .collect::<Vec<_>>()
    } else {
        let extracted = extract_json_catalog_segments(doc, ctx_map);
        let parent = opts.revise_from_doc_rev_id.clone().or_else(|| {
            store
                .latest_doc_revision_for_source(
                    &opts.project_id,
                    &opts.input_path.display().to_string(),
                )
                .ok()
                .flatten()
        });
        store.save_doc_revision(
            doc_rev_id,
            &opts.project_id,
            &opts.input_path.display().to_string(),
            source_sha256,
            parent.as_deref(),
            &extracted,
        )?;
        extracted
    };

    let mut revision_plans: HashMap<String, (ut_review::AlignedSegmentPlan, Option<String>)> =
        HashMap::new();
    if let Some(prev_rev_id) = &opts.revise_from_doc_rev_id {
        let old_segs = store.load_doc_segments(prev_rev_id)?;
        let mut old_pairs = Vec::with_capacity(old_segs.len());
        let mut old_src_by_db_id = HashMap::with_capacity(old_segs.len());
        for s in old_segs {
            let rev = store.load_active_revision(&s.seg_id)?;
            old_src_by_db_id.insert(s.seg_id.clone(), s.segment.source_plain.clone());
            old_pairs.push((s, rev));
        }
        let summary = ut_review::align_document_revision(
            &old_pairs,
            &canonical_list,
            previous_project_glossary,
            opts.glossary.as_ref(),
            &opts.source_lang,
            &opts.target_lang,
            &opts.style,
            &HashSet::new(),
        );
        for plan in summary.plans {
            let old_src = plan
                .matched_old_seg_id
                .as_ref()
                .and_then(|id| old_src_by_db_id.get(id).cloned());
            revision_plans.insert(plan.new_seg_id.clone(), (plan, old_src));
        }
    }

    let seg_by_id: HashMap<String, Segment> = canonical_list
        .into_iter()
        .map(|s| (s.id.clone(), s))
        .collect();

    let mut bridge = make_plain_bridge(
        supervisor,
        project_tm,
        style_hash.clone(),
        job_id,
        opts,
        prompt_cfg,
        cancel,
    )
    .with_langpack(langpack);

    let qa_cfg = QaConfig::new(&opts.source_lang, &opts.target_lang);
    let mut coverage = Coverage {
        skipped: doc.unrelated_value_count,
        ..Coverage::default()
    };
    let mut warnings = Vec::new();
    let mut replacements: BTreeMap<String, String> = BTreeMap::new();
    let flat = doc.flat_top_level_keys();

    for (idx, entry) in doc.entries.iter().enumerate() {
        if entry.is_empty_or_ws {
            coverage.skipped += 1;
            continue;
        }
        let key_ctx = ctx_map.and_then(|m| m.resolve(entry, &flat));
        if key_ctx.is_some_and(|c| !c.is_translatable()) {
            coverage.skipped += 1;
            continue;
        }
        let Some(seg) = seg_by_id.get(&entry.pointer) else {
            coverage.skipped += 1;
            continue;
        };
        let db_seg_id = format!("{doc_rev_id}::{}", seg.id);
        let loc = ut_core::Locator {
            part_path: JSON_CATALOG_PART_PATH.into(),
            native_anchor: Some(entry.pointer.clone()),
            display: format_catalog_locator_display(&entry.pointer, key_ctx),
            ..Default::default()
        };

        // 1. SQLite segment checkpoint reuse (resumed job)
        if let Some(existing) = store.load_active_revision(&db_seg_id)? {
            let restored = render_catalog_ir(&existing.target_ir);
            if verify_placeholder_parity(&entry.value, &restored, entry.is_complex_icu).is_ok() {
                coverage.total_segments += 1;
                coverage.translated += 1;
                replacements.insert(entry.pointer.clone(), restored);
                continue;
            }
        }

        // 2. Live 4-tier incremental revision alignment (`--revise-from`)
        let mut is_fuzzy_repair = false;
        if let Some((plan, _old_src)) = revision_plans.get(&entry.pointer) {
            if !plan.reopened
                && let Some(carried) = &plan.carried_target
            {
                let restored = render_catalog_ir(carried);
                if verify_placeholder_parity(&entry.value, &restored, entry.is_complex_icu).is_ok()
                {
                    let seg_rev_id = format!("sr:{}", JobId::new());
                    store.save_segment_revision(
                        &seg_rev_id,
                        &db_seg_id,
                        carried,
                        SegmentProvenance::LockedIce,
                        None,
                        &style_hash,
                        &[],
                        &[],
                    )?;
                    if let Some(budget) = key_ctx.and_then(|c| c.max_chars) {
                        let len = catalog_char_len(&restored);
                        if len > budget {
                            coverage.suspicious += 1;
                            warnings.push(Warning {
                                code: WarningCode::OverflowRisk,
                                severity: Severity::Warning,
                                locator: Some(loc.clone()),
                                message: format!(
                                    "Translated catalog entry exceeded character budget ({len} > {budget} chars)."
                                ),
                                detail: None,
                            });
                        }
                    }
                    coverage.total_segments += 1;
                    coverage.translated += 1;
                    coverage.reused_ice += 1;
                    replacements.insert(entry.pointer.clone(), restored);
                    continue;
                }
            } else if plan.reopened
                && matches!(
                    plan.tier,
                    ut_review::AlignmentTier::AnchoredEdit
                        | ut_review::AlignmentTier::FuzzyRepairCandidate
                )
            {
                is_fuzzy_repair = true;
            }
        }

        // 3. Fresh translation with per-key context and strict placeholder protection
        let next_source = doc.entries[idx + 1..]
            .iter()
            .find(|n| {
                !n.is_empty_or_ws
                    && ctx_map
                        .and_then(|m| m.resolve(n, &flat))
                        .is_none_or(ut_formats::CatalogKeyContext::is_translatable)
            })
            .map(|n| n.value.clone());
        let parent_heading = if entry.path.len() > 1 {
            Some(entry.path[..entry.path.len() - 1].join("/"))
        } else {
            key_ctx
                .and_then(|c| c.role.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        };
        let seg_ctx = SegmentContext {
            locator_hint: entry.pointer.clone(),
            translator_note: Some(format_catalog_translator_note(&entry.pointer, key_ctx)),
            section_heading: parent_heading,
            next_source,
        };

        let mut entry_warnings: Vec<Warning> = Vec::new();
        let allow_multiline = entry.value.contains('\n');
        let (restored, accepted, mut has_warnings) = if entry.is_complex_icu {
            translate_catalog_icu_strict(
                &entry.pointer,
                &entry.value,
                &opts.target_lang,
                false,
                &seg_ctx,
                &mut |wire, branch_ctx| {
                    let branch_loc = ut_core::Locator {
                        part_path: JSON_CATALOG_PART_PATH.into(),
                        native_anchor: Some(branch_ctx.locator_hint.clone()),
                        display: format_catalog_locator_display(&entry.pointer, key_ctx),
                        ..Default::default()
                    };
                    let (draft, acc, redacted) = bridge.translate_wire_with_repair(
                        branch_ctx,
                        wire,
                        &branch_loc,
                        &qa_cfg,
                        allow_multiline,
                    )?;
                    if let Some(ph_warn) = redacted
                        .iter()
                        .find(|w| w.code == WarningCode::UnmatchedPlaceholder)
                    {
                        return Err(UtError::QaThresholdTripped(format!(
                            "PLACEHOLDER_DRIFT at '{}': {}",
                            entry.pointer, ph_warn.message
                        )));
                    }
                    let has_w = !redacted.is_empty();
                    entry_warnings.extend(redacted);
                    Ok(CheckedTranslation {
                        wire: if acc { draft } else { wire.to_string() },
                        accepted: acc,
                        has_warnings: has_w,
                    })
                },
            )?
        } else {
            translate_catalog_leaf_strict(
                &entry.pointer,
                &entry.value,
                false,
                &seg_ctx,
                &mut |wire, leaf_ctx| {
                    let (draft, acc, redacted) = bridge.translate_wire_with_repair(
                        leaf_ctx,
                        wire,
                        &loc,
                        &qa_cfg,
                        allow_multiline,
                    )?;
                    if let Some(ph_warn) = redacted
                        .iter()
                        .find(|w| w.code == WarningCode::UnmatchedPlaceholder)
                    {
                        return Err(UtError::QaThresholdTripped(format!(
                            "PLACEHOLDER_DRIFT at '{}': {}",
                            entry.pointer, ph_warn.message
                        )));
                    }
                    let has_w = !redacted.is_empty();
                    entry_warnings.extend(redacted);
                    Ok(CheckedTranslation {
                        wire: if acc { draft } else { wire.to_string() },
                        accepted: acc,
                        has_warnings: has_w,
                    })
                },
            )?
        };

        coverage.total_segments += 1;
        if accepted {
            if let Some(budget) = key_ctx.and_then(|c| c.max_chars) {
                let len = catalog_char_len(&restored);
                if len > budget {
                    has_warnings = true;
                    entry_warnings.push(Warning {
                        code: WarningCode::OverflowRisk,
                        severity: Severity::Warning,
                        locator: Some(loc.clone()),
                        message: format!(
                            "Translated catalog entry exceeded character budget ({len} > {budget} chars)."
                        ),
                        detail: None,
                    });
                }
            }
            let target_ir = encode_catalog_review_edit(&seg.ir, &entry.value, &restored)
                .map_err(|e| UtError::QaThresholdTripped(format!("PLACEHOLDER_DRIFT: {e}")))?;
            let prov = if is_fuzzy_repair {
                SegmentProvenance::FuzzyRepaired
            } else {
                SegmentProvenance::FreshMt
            };
            let glossary_deps: Vec<(String, String)> = match opts.glossary.as_ref() {
                Some(g) => g
                    .match_source(&entry.value, &opts.source_lang, &opts.target_lang)
                    .iter()
                    .filter_map(|m| {
                        g.concepts
                            .iter()
                            .find(|c| c.concept_id == m.concept_id)
                            .map(|c| (c.concept_id.clone(), c.revision_hash().0))
                    })
                    .collect(),
                None => Vec::new(),
            };
            let seg_rev_id = format!("sr:{}", JobId::new());
            store.save_segment_revision(
                &seg_rev_id,
                &db_seg_id,
                &target_ir,
                prov,
                None,
                &style_hash,
                &[],
                &glossary_deps,
            )?;
            coverage.translated += 1;
            bridge.push_past_context(entry.value.clone(), restored.clone());
            replacements.insert(entry.pointer.clone(), restored);
        } else {
            coverage.unchanged += 1;
        }
        if has_warnings {
            coverage.suspicious += 1;
        }
        warnings.extend(entry_warnings);
    }

    let rendered = splice_json_catalog(src, doc, &replacements)?;
    verify_json_catalog_output(src, &rendered, ctx_map)?;
    Ok((
        rendered.into_bytes(),
        coverage,
        warnings,
        JSON_CATALOG_FORMAT_LABEL.to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn export_reviewed_json_catalog(
    source: &Path,
    expected_sha256: &str,
    targets: &HashMap<String, String>,
    catalog_context: Option<&CatalogContextMap>,
    output_path: &Path,
    collision: CollisionPolicy,
    missing: usize,
) -> UtResult<ReviewedCopy> {
    protect_original(source, output_path)?;
    if ext_lower(output_path) != "json" {
        return Err(UtError::Usage(
            "Save the reviewed catalog copy as a .json file.".into(),
        ));
    }
    let src = read_bounded_utf8(source, MAX_TEXT_INPUT_BYTES, "Input file")?;
    if sha256_bytes(src.as_bytes()).as_str() != expected_sha256 {
        return Err(changed_source());
    }
    let doc = parse_json_catalog_strict(&src)?;
    let flat = doc.flat_top_level_keys();
    let mut replacements: BTreeMap<String, String> = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut skipped = doc.unrelated_value_count;

    for entry in &doc.entries {
        if entry.is_empty_or_ws {
            skipped += 1;
            continue;
        }
        let key_ctx = catalog_context.and_then(|m| m.resolve(entry, &flat));
        if key_ctx.is_some_and(|c| !c.is_translatable()) {
            skipped += 1;
            continue;
        }
        if let Some(target_text) = targets.get(&entry.pointer) {
            if let Some(budget) = key_ctx.and_then(|c| c.max_chars) {
                let len = catalog_char_len(target_text);
                if len > budget {
                    warnings.push(Warning {
                        code: WarningCode::OverflowRisk,
                        severity: Severity::Warning,
                        locator: Some(ut_core::Locator {
                            part_path: JSON_CATALOG_PART_PATH.into(),
                            native_anchor: Some(entry.pointer.clone()),
                            display: format_catalog_locator_display(&entry.pointer, key_ctx),
                            ..Default::default()
                        }),
                        message: format!(
                            "Reviewed catalog entry exceeded character budget ({len} > {budget} chars)."
                        ),
                        detail: None,
                    });
                }
            }
            replacements.insert(entry.pointer.clone(), target_text.clone());
        }
    }

    let rendered = splice_json_catalog(&src, &doc, &replacements)?;
    verify_json_catalog_output(&src, &rendered, catalog_context)?;
    check_source(source, expected_sha256)?;

    let job_id = JobId::new();
    let staged = StagedOutput::write_bytes(output_path, &job_id, rendered.as_bytes())?;
    let committed = commit_staged_file(&staged.staged_path, output_path, collision)?;
    Ok(ReviewedCopy {
        output_path: committed,
        status: output_status(missing, &warnings),
        warnings,
        skipped,
        inaccessible: 0,
        missing,
    })
}
