use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, Write};

use roxmltree::Node;
use ut_core::{
    ContainerRole, Glossary, InlineTag, InlineTagKind, InlineToken, InspectReport, Locator,
    QaConfig, Segment, SegmentIr, Severity, UtError, UtResult, Warning, WarningCode,
};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::patch::{BytePatch, apply_byte_patches, format_text_element, patch_opening_tag_attr};
use crate::security::{
    archive_has_name, decode_xml_utf8, list_archive_names, parse_xml_strict, read_part_bounded,
    scan_package_hazards, simple_locator,
};
use crate::{
    OoxmlPolicy, SegmentTranslator, TranslateOutcome, is_rtl_language, translate_with_validation,
};

struct DocxParagraphPlan {
    segment: Segment,
    xml_range: std::ops::Range<usize>,
    p_open_tag: String,
    p_pr_xml: Option<String>,
    base_rpr_xml: Option<String>,
    /// Preserved paragraph-level bookmark/comment range start markers (TOC & cross-reference safety).
    preserved_prefix_xml: String,
    /// Preserved paragraph-level bookmark/comment range end markers.
    preserved_suffix_xml: String,
    /// Optional 1:1 matched `mc:Fallback` paragraph range for optional VML mirroring.
    fallback_mirror_range: Option<std::ops::Range<usize>>,
}

struct DocxAltTextPlan {
    segment: Segment,
    elem_range: std::ops::Range<usize>,
    attr_name: String,
}

struct DocxPartPlan {
    part_path: String,
    original_xml: String,
    paragraphs: Vec<DocxParagraphPlan>,
    alt_texts: Vec<DocxAltTextPlan>,
    blockers: Vec<Warning>,
    warnings: Vec<Warning>,
    skipped_count: usize,
}

fn discover_docx_parts<R: Read + Seek>(
    archive: &ZipArchive<R>,
    policy: &OoxmlPolicy,
) -> UtResult<Vec<String>> {
    let mut parts: Vec<String> = list_archive_names(archive)?
        .into_iter()
        .filter(|name| {
            name == "word/document.xml"
                || (name.starts_with("word/header") && name.ends_with(".xml"))
                || (name.starts_with("word/footer") && name.ends_with(".xml"))
                || name == "word/footnotes.xml"
                || name == "word/endnotes.xml"
                || (policy.translate_comments && name == "word/comments.xml")
        })
        .collect();
    parts.sort();
    Ok(parts)
}

pub fn inspect_docx<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    source_path: &str,
    source_sha256: ut_core::ContentHash,
    policy: &OoxmlPolicy,
) -> UtResult<InspectReport> {
    let (mut blockers, mut warnings, skipped_parts) = scan_package_hazards(archive, policy)?;
    let parts = discover_docx_parts(archive, policy)?;
    let mut running_total = 0u64;

    // Check settings.xml for write protection
    if archive_has_name(archive, "word/settings.xml") {
        let bytes = read_part_bounded(
            archive,
            "word/settings.xml",
            &policy.limits,
            &mut running_total,
        )?;
        let xml = decode_xml_utf8(&bytes, "word/settings.xml")?;
        let doc = parse_xml_strict(&xml, "word/settings.xml", &policy.limits)?;
        if doc
            .descendants()
            .any(|n| n.has_tag_name("documentProtection"))
        {
            warnings.push(Warning {
                code: WarningCode::WriteProtected,
                severity: Severity::Warning,
                locator: Some(simple_locator("word/settings.xml")),
                message: "Document has editing/write protection (w:documentProtection)".into(),
                detail: None,
            });
        }
    }

    let mut total_segments = 0usize;
    for part in &parts {
        let plan = plan_docx_part(archive, part, policy, &mut running_total)?;
        total_segments += plan.paragraphs.len() + plan.alt_texts.len();
        blockers.extend(plan.blockers);
        warnings.extend(plan.warnings);
    }

    Ok(InspectReport {
        schema_version: ut_core::SCHEMA_VERSION,
        source_path: source_path.to_string(),
        source_sha256,
        format: "docx".into(),
        supported: blockers.is_empty(),
        translatable_segments: total_segments,
        parts_inspected: parts.len(),
        skipped_parts,
        blockers,
        warnings,
    })
}

pub fn extract_docx_segments<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    policy: &OoxmlPolicy,
) -> UtResult<(Vec<Segment>, Vec<Warning>)> {
    let (blockers, mut warnings, _) = scan_package_hazards(archive, policy)?;
    warnings.extend(blockers);
    let parts = discover_docx_parts(archive, policy)?;
    let mut running_total = 0u64;
    let mut out = Vec::new();
    for part in &parts {
        let plan = plan_docx_part(archive, part, policy, &mut running_total)?;
        warnings.extend(plan.blockers);
        warnings.extend(plan.warnings);
        for p in plan.paragraphs {
            out.push(p.segment);
        }
        for a in plan.alt_texts {
            out.push(a.segment);
        }
    }
    Ok((out, warnings))
}

#[allow(clippy::too_many_arguments)]
pub fn translate_docx<R: Read + Seek, W: Write + Seek, T: SegmentTranslator>(
    archive: &mut ZipArchive<R>,
    writer: W,
    source_lang: &str,
    target_lang: &str,
    policy: &OoxmlPolicy,
    glossary: Option<&Glossary>,
    qa_cfg: &QaConfig,
    translator: &mut T,
) -> UtResult<TranslateOutcome> {
    let (mut blockers, mut warnings, _) = scan_package_hazards(archive, policy)?;
    let parts = discover_docx_parts(archive, policy)?;
    let mut running_total = 0u64;

    let mut plans = Vec::new();
    for part in &parts {
        let plan = plan_docx_part(archive, part, policy, &mut running_total)?;
        blockers.extend(plan.blockers.clone());
        warnings.extend(plan.warnings.clone());
        plans.push(plan);
    }

    if let Some(first_blocker) = blockers.first() {
        return Err(UtError::UnsupportedInput {
            code: format!("{:?}", first_blocker.code),
            message: first_blocker.message.clone(),
        });
    }

    // Compute cross-segment context hashes before translation
    let mut all_segments: Vec<Segment> = Vec::new();
    for plan in &plans {
        for p in &plan.paragraphs {
            all_segments.push(p.segment.clone());
        }
        for a in &plan.alt_texts {
            all_segments.push(a.segment.clone());
        }
    }
    Segment::compute_context_hashes(&mut all_segments);
    let mut seg_lookup: HashMap<String, Segment> = all_segments
        .into_iter()
        .map(|s| (s.id.clone(), s))
        .collect();

    let mut translated = 0usize;
    let mut unchanged = 0usize;
    let mut skipped = 0usize;
    let mut suspicious = 0usize;
    let mut total_segments = 0usize;

    let mut patched_parts: HashMap<String, String> = HashMap::new();
    let rtl = policy.auto_rtl_layout && is_rtl_language(target_lang);

    for plan in plans {
        skipped += plan.skipped_count;
        let mut patches: Vec<BytePatch> = Vec::new();

        for p_plan in &plan.paragraphs {
            total_segments += 1;
            let seg = seg_lookup
                .remove(&p_plan.segment.id)
                .unwrap_or_else(|| p_plan.segment.clone());
            let (maybe_target, seg_warnings, is_suspicious) = translate_with_validation(
                &seg,
                source_lang,
                target_lang,
                policy,
                glossary,
                qa_cfg,
                translator,
            )?;
            warnings.extend(seg_warnings);
            if is_suspicious {
                suspicious += 1;
            }
            if let Some(target_ir) = maybe_target {
                let rebuilt = rebuild_docx_paragraph(p_plan, &target_ir, target_lang, rtl);
                patches.push(BytePatch {
                    start: p_plan.xml_range.start,
                    end: p_plan.xml_range.end,
                    replacement: rebuilt,
                });
                if policy.mirror_vml_fallback {
                    if let Some(fb_range) = &p_plan.fallback_mirror_range {
                        let mirror_xml = format!(
                            "<w:p><w:r>{}</w:r></w:p>",
                            format_text_element("w:t", &target_ir.plain_text())
                        );
                        patches.push(BytePatch {
                            start: fb_range.start,
                            end: fb_range.end,
                            replacement: mirror_xml,
                        });
                    }
                }
                translated += 1;
            } else {
                unchanged += 1;
            }
        }

        if !plan.alt_texts.is_empty() {
            let doc = parse_xml_strict(&plan.original_xml, &plan.part_path, &policy.limits)?;
            for a_plan in &plan.alt_texts {
                total_segments += 1;
                let seg = seg_lookup
                    .remove(&a_plan.segment.id)
                    .unwrap_or_else(|| a_plan.segment.clone());
                let (maybe_target, seg_warnings, is_suspicious) = translate_with_validation(
                    &seg,
                    source_lang,
                    target_lang,
                    policy,
                    glossary,
                    qa_cfg,
                    translator,
                )?;
                warnings.extend(seg_warnings);
                if is_suspicious {
                    suspicious += 1;
                }
                if let Some(target_ir) = maybe_target {
                    if let Some(node) = doc
                        .descendants()
                        .find(|n| n.is_element() && n.range() == a_plan.elem_range)
                    {
                        if let Some(patch) = patch_opening_tag_attr(
                            &plan.original_xml,
                            node,
                            &a_plan.attr_name,
                            &target_ir.plain_text(),
                        ) {
                            patches.push(patch);
                            translated += 1;
                        } else {
                            unchanged += 1;
                        }
                    }
                } else {
                    unchanged += 1;
                }
            }
        }

        if !patches.is_empty() {
            let patched_xml =
                apply_byte_patches(&plan.original_xml, patches, &plan.part_path, &policy.limits)?;
            patched_parts.insert(plan.part_path, patched_xml);
        }
    }

    // Surgically write output archive: untouched parts copied raw (`raw_copy_file`)!
    let mut zip_writer = ZipWriter::new(writer);
    let names = list_archive_names(archive)?;
    for name in names {
        if let Some(new_xml) = patched_parts.remove(&name) {
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zip_writer
                .start_file(&name, options)
                .map_err(|e| UtError::Internal(format!("zip write error: {e}")))?;
            zip_writer.write_all(new_xml.as_bytes())?;
        } else {
            let raw_entry = archive
                .by_name(&name)
                .map_err(|e| UtError::Internal(format!("zip copy error for '{name}': {e}")))?;
            zip_writer.raw_copy_file(raw_entry).map_err(|e| {
                UtError::Internal(format!("zip raw_copy_file error for '{name}': {e}"))
            })?;
        }
    }
    zip_writer
        .finish()
        .map_err(|e| UtError::Internal(format!("zip finish error: {e}")))?;

    Ok(TranslateOutcome {
        warnings,
        translated,
        unchanged,
        skipped,
        suspicious,
        inaccessible: 0,
        total_segments,
    })
}

fn plan_docx_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part_path: &str,
    policy: &OoxmlPolicy,
    running_total: &mut u64,
) -> UtResult<DocxPartPlan> {
    let bytes = read_part_bounded(archive, part_path, &policy.limits, running_total)?;
    let xml = decode_xml_utf8(&bytes, part_path)?;
    let doc = parse_xml_strict(&xml, part_path, &policy.limits)?;

    let mut blockers = Vec::new();
    let mut warnings = Vec::new();
    let mut paragraphs = Vec::new();
    let mut alt_texts = Vec::new();
    let mut skipped_count = 0usize;

    // Detect tracked changes anywhere in part
    let has_tracked = doc.descendants().any(|n| {
        n.is_element()
            && matches!(
                n.tag_name().name(),
                "ins" | "del" | "moveFrom" | "moveTo" | "delText"
            )
    });
    if has_tracked {
        let w = Warning {
            code: WarningCode::TrackedChanges,
            severity: if policy.allow_tracked_changes {
                Severity::Warning
            } else {
                Severity::Blocking
            },
            locator: Some(simple_locator(part_path)),
            message: format!(
                "Active tracked changes (w:ins/w:del) found in '{part_path}'; accept or reject changes first"
            ),
            detail: None,
        };
        if policy.allow_tracked_changes {
            warnings.push(w);
        } else {
            blockers.push(w);
        }
    }

    // Detect mc:AlternateContent VML fallbacks & map 1:1 Choice -> Fallback paragraphs
    let mut fallback_by_choice_range: HashMap<std::ops::Range<usize>, std::ops::Range<usize>> =
        HashMap::new();
    let mut fallback_count = 0usize;
    for ac in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "AlternateContent")
    {
        let choice = ac
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "Choice");
        let fallback = ac
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "Fallback");
        if let (Some(ch), Some(fb)) = (choice, fallback) {
            fallback_count += 1;
            let ch_ps: Vec<_> = ch
                .descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "p")
                .collect();
            let fb_ps: Vec<_> = fb
                .descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "p")
                .collect();
            if ch_ps.len() == fb_ps.len() {
                for (cp, fp) in ch_ps.into_iter().zip(fb_ps) {
                    fallback_by_choice_range.insert(cp.range(), fp.range());
                }
            }
        }
    }
    if fallback_count > 0 && !policy.mirror_vml_fallback {
        warnings.push(Warning {
            code: WarningCode::FallbackStale,
            severity: Severity::Warning,
            locator: Some(simple_locator(part_path)),
            message: format!(
                "{fallback_count} mc:AlternateContent VML fallback block(s) left untouched (only mc:Choice translated to avoid duplicate text)"
            ),
            detail: None,
        });
    }

    // Walk paragraphs in document order (skipping mc:Fallback, footnote separators, and locked/data-bound SDTs!)
    let mut para_idx = 0u32;
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "p")
    {
        // Never double-translate mc:Fallback VML duplicates
        if has_ancestor_named(node, "Fallback") {
            continue;
        }
        // Skip nested paragraphs inside drawings/textboxes that belong to a parent paragraph already scheduled?
        // Only patch paragraphs that do NOT contain nested `<w:p>` elements (or skip outer if inner handled cleanly)
        if node
            .descendants()
            .skip(1)
            .any(|d| d.is_element() && d.tag_name().name() == "p")
        {
            continue;
        }
        // Skip footnote/endnote separator nodes (w:type="separator" or "continuationSeparator")
        if let Some(fn_anc) =
            find_ancestor_named(node, "footnote").or_else(|| find_ancestor_named(node, "endnote"))
        {
            if let Some(t) = attr_by_local(fn_anc, "type") {
                if t == "separator" || t == "continuationSeparator" {
                    continue;
                }
            }
        }
        // Check ALL ancestor Content Controls (w:sdt) for data-binding or lock (catches nested unlocked-inside-locked SDTs!)
        if has_locked_or_bound_sdt_ancestor(node) {
            skipped_count += 1;
            warnings.push(Warning {
                code: WarningCode::ContentControlLocked,
                severity: Severity::Warning,
                locator: Some(Locator {
                    part_path: part_path.to_string(),
                    paragraph_index: Some(para_idx),
                    display: format!("{part_path}#p{para_idx}"),
                    ..Default::default()
                }),
                message: "Skipped data-bound or locked content control (w:sdt) — Word reverts direct edits to customXml-bound controls".into(),
                detail: None,
            });
            para_idx += 1;
            continue;
        }
        // Skip empty vertical-merge continuation cells
        if let Some(tc) = find_ancestor_named(node, "tc") {
            if is_vmerge_continuation(tc) && collect_plain_text(node).trim().is_empty() {
                continue;
            }
        }

        if let Some((mut plan, para_warnings)) =
            extract_docx_paragraph(node, &xml, part_path, para_idx)
        {
            plan.fallback_mirror_range = fallback_by_choice_range.get(&node.range()).cloned();
            warnings.extend(para_warnings);
            paragraphs.push(plan);
        }
        para_idx += 1;
    }

    // Alt text on wp:docPr/@descr (skip any docPr strictly nested inside a planned paragraph range to avoid overlapping byte patches!)
    if policy.translate_alt_text {
        let mut alt_idx = 0u32;
        for node in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "docPr")
        {
            if has_ancestor_named(node, "Fallback") {
                continue;
            }
            let nr = node.range();
            let overlaps_planned_para = paragraphs
                .iter()
                .any(|p| nr.start < p.xml_range.end && nr.end > p.xml_range.start);
            if overlaps_planned_para {
                continue;
            }
            if let Some(descr) = node.attribute("descr") {
                if !descr.trim().is_empty() {
                    let ir = SegmentIr::plain(descr);
                    let locator = Locator {
                        part_path: part_path.to_string(),
                        paragraph_index: Some(alt_idx),
                        display: format!("{part_path}#alt{alt_idx}"),
                        ..Default::default()
                    };
                    let seg = Segment {
                        id: format!("{part_path}:alt:{alt_idx}"),
                        locator,
                        container_role: ContainerRole::AltText,
                        source_plain: descr.to_string(),
                        source_norm_hash: ir.normalized_hash(),
                        prev_seg_hash: None,
                        next_seg_hash: None,
                        ice_double_hash: ir.normalized_hash(),
                        ir,
                        layout_box: None,
                    };
                    alt_texts.push(DocxAltTextPlan {
                        segment: seg,
                        elem_range: node.range(),
                        attr_name: "descr".into(),
                    });
                    alt_idx += 1;
                }
            }
        }
    }

    Ok(DocxPartPlan {
        part_path: part_path.to_string(),
        original_xml: xml,
        paragraphs,
        alt_texts,
        blockers,
        warnings,
        skipped_count,
    })
}

fn extract_docx_paragraph(
    p: Node<'_, '_>,
    xml: &str,
    part_path: &str,
    para_idx: u32,
) -> Option<(DocxParagraphPlan, Vec<Warning>)> {
    let mut warnings = Vec::new();
    let p_range = p.range();
    let p_slice = &xml[p_range.clone()];
    let open_end = crate::patch::find_opening_tag_end(p_slice)?;
    let p_open_tag = p_slice[..=open_end].to_string();

    let p_pr_node = p
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "pPr");
    let p_pr_xml = p_pr_node.map(|n| xml[n.range()].to_string());

    let role = infer_docx_role(part_path, p, p_pr_node);
    let native_anchor = attr_by_local(p, "paraId").map(ToString::to_string);

    // Determine dominant (most frequent by char count, deterministic tie-break by first-seen order) visual rPr!
    let mut rpr_counts: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();
    let mut seen_order = 0usize;
    for child in p
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "r")
    {
        if run_is_hidden_vanish(child) {
            continue;
        }
        let txt = collect_run_text(child);
        if txt.is_empty() {
            continue;
        }
        let raw_rpr = child
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "rPr")
            .map(|n| xml[n.range()].to_string())
            .unwrap_or_default();
        let norm_key = normalize_visual_rpr(&raw_rpr);
        let entry = rpr_counts.entry(norm_key).or_insert_with(|| {
            let ord = seen_order;
            seen_order += 1;
            (0, ord, raw_rpr)
        });
        entry.0 += txt.chars().count();
    }
    let dominant_key = rpr_counts
        .iter()
        .max_by(|(_, (c1, o1, _)), (_, (c2, o2, _))| c1.cmp(c2).then_with(|| o2.cmp(o1)))
        .map(|(k, _)| k.clone())
        .unwrap_or_default();
    let base_rpr_xml = rpr_counts
        .get(&dominant_key)
        .map(|(_, _, raw)| raw.clone())
        .filter(|s| !s.is_empty());

    let mut tokens: Vec<InlineToken> = Vec::new();
    let mut tags: BTreeMap<u32, InlineTag> = BTreeMap::new();
    let mut original_data: BTreeMap<String, String> = BTreeMap::new();
    let mut preserved_prefix_xml = String::new();
    let mut preserved_suffix_xml = String::new();
    let mut next_tag_id = 1u32;

    // Track nested complex field depth (`w:fldChar` begin -> separate -> end)
    let mut complex_field_depth: usize = 0;
    let mut complex_field_raw = String::new();

    // Coalesce adjacent text runs with identical visual style
    let mut style_id_by_norm: HashMap<String, u32> = HashMap::new();
    let mut active_style_id: Option<u32> = None;

    let close_active_style = |active: &mut Option<u32>, tokens: &mut Vec<InlineToken>| {
        if let Some(id) = active.take() {
            tokens.push(InlineToken::Close(id));
        }
    };

    for child in p.children().filter(|c| c.is_element()) {
        let name = child.tag_name().name();
        if matches!(name, "bookmarkStart" | "commentRangeStart") {
            preserved_prefix_xml.push_str(&xml[child.range()]);
            continue;
        }
        if matches!(name, "bookmarkEnd" | "commentRangeEnd") {
            preserved_suffix_xml.push_str(&xml[child.range()]);
            continue;
        }
        if matches!(name, "pPr" | "proofErr" | "permStart" | "permEnd") {
            continue;
        }

        // Nested complex field handling across runs (depth counter prevents inner fields from clobbering outer fields!)
        if name == "r" {
            let fld_type = child
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "fldChar")
                .and_then(|fc| attr_by_local(fc, "fldCharType"));
            if fld_type == Some("begin") {
                if complex_field_depth == 0 {
                    close_active_style(&mut active_style_id, &mut tokens);
                    complex_field_raw.clear();
                }
                complex_field_depth += 1;
                complex_field_raw.push_str(&xml[child.range()]);
                continue;
            }
            if complex_field_depth > 0 {
                complex_field_raw.push_str(&xml[child.range()]);
                if fld_type == Some("end") {
                    complex_field_depth -= 1;
                    if complex_field_depth == 0 {
                        let id = next_tag_id;
                        next_tag_id += 1;
                        let key = format!("ph_{id}");
                        original_data.insert(key.clone(), std::mem::take(&mut complex_field_raw));
                        tags.insert(
                            id,
                            InlineTag {
                                id,
                                kind: InlineTagKind::Placeholder,
                                can_reorder: true,
                                can_copy: false,
                                can_delete: false,
                                original_data_ref: key,
                                label: Some("field".into()),
                            },
                        );
                        tokens.push(InlineToken::Placeholder(id));
                    }
                }
                continue;
            }
        }

        if name == "oMath" || name == "oMathPara" {
            close_active_style(&mut active_style_id, &mut tokens);
            let id = next_tag_id;
            next_tag_id += 1;
            let key = format!("ph_{id}");
            original_data.insert(key.clone(), xml[child.range()].to_string());
            tags.insert(
                id,
                InlineTag {
                    id,
                    kind: InlineTagKind::Placeholder,
                    can_reorder: true,
                    can_copy: false,
                    can_delete: false,
                    original_data_ref: key,
                    label: Some("equation".into()),
                },
            );
            tokens.push(InlineToken::Placeholder(id));
            warnings.push(Warning {
                code: WarningCode::EquationProtected,
                severity: Severity::Info,
                locator: Some(Locator {
                    part_path: part_path.to_string(),
                    paragraph_index: Some(para_idx),
                    display: format!("{part_path}#p{para_idx}"),
                    ..Default::default()
                }),
                message: "Protected inline OMML equation (<m:oMath>) as opaque placeholder".into(),
                detail: None,
            });
            continue;
        }

        if name == "hyperlink" {
            close_active_style(&mut active_style_id, &mut tokens);
            let h_slice = &xml[child.range()];
            let Some(h_open_end) = crate::patch::find_opening_tag_end(h_slice) else {
                continue;
            };
            let h_open = h_slice[..=h_open_end].to_string();
            let link_text = collect_plain_text(child);
            if link_text.is_empty() {
                // Preserve image-only / empty-text hyperlink intact as opaque placeholder instead of dropping!
                let id = next_tag_id;
                next_tag_id += 1;
                let key = format!("ph_{id}");
                original_data.insert(key.clone(), h_slice.to_string());
                tags.insert(
                    id,
                    InlineTag {
                        id,
                        kind: InlineTagKind::Placeholder,
                        can_reorder: true,
                        can_copy: false,
                        can_delete: false,
                        original_data_ref: key,
                        label: Some("hyperlink_object".into()),
                    },
                );
                tokens.push(InlineToken::Placeholder(id));
                continue;
            }
            let inner_rpr = child
                .descendants()
                .find(|d| d.is_element() && d.tag_name().name() == "rPr")
                .map(|n| xml[n.range()].to_string())
                .unwrap_or_default();

            let id = next_tag_id;
            next_tag_id += 1;
            let key = format!("link_{id}");
            // Length-prefixed encoding is immune to `|`, quotes, or any character inside `w:tooltip` / anchors!
            let encoded = format!("LINKLEN:{}:{h_open}{inner_rpr}", h_open.len());
            original_data.insert(key.clone(), encoded);
            tags.insert(
                id,
                InlineTag {
                    id,
                    kind: InlineTagKind::Paired,
                    can_reorder: true,
                    can_copy: false,
                    can_delete: false,
                    original_data_ref: key,
                    label: Some("hyperlink".into()),
                },
            );
            tokens.push(InlineToken::Open(id));
            tokens.push(InlineToken::Text(link_text));
            tokens.push(InlineToken::Close(id));
            continue;
        }

        if name == "r" {
            // Quarantine hidden runs (`<w:vanish/>` / `<w:webHidden/>`) as opaque placeholders so invisible prompt-injection never reaches the LLM!
            if run_is_hidden_vanish(child) {
                close_active_style(&mut active_style_id, &mut tokens);
                let id = next_tag_id;
                next_tag_id += 1;
                let key = format!("ph_{id}");
                original_data.insert(key.clone(), xml[child.range()].to_string());
                tags.insert(
                    id,
                    InlineTag {
                        id,
                        kind: InlineTagKind::Placeholder,
                        can_reorder: true,
                        can_copy: false,
                        can_delete: false,
                        original_data_ref: key,
                        label: Some("hidden_run".into()),
                    },
                );
                tokens.push(InlineToken::Placeholder(id));
                continue;
            }

            let raw_rpr = child
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "rPr")
                .map(|n| xml[n.range()].to_string())
                .unwrap_or_default();
            let norm_key = normalize_visual_rpr(&raw_rpr);

            // Walk run children in exact document order so mixed runs (`<w:t>Line 1</w:t><w:br/><w:t>Line 2</w:t>`)
            // NEVER silently drop `<w:br/>`, `<w:tab/>`, `<w:drawing>`, or `<w:footnoteReference>`!
            for rchild in child.children().filter(|c| c.is_element()) {
                let cname = rchild.tag_name().name();
                if cname == "rPr" {
                    continue;
                }
                if cname == "t" {
                    let txt = rchild.text().unwrap_or("");
                    if txt.is_empty() {
                        continue;
                    }
                    if norm_key == dominant_key {
                        close_active_style(&mut active_style_id, &mut tokens);
                        push_merged_text(&mut tokens, txt.to_string());
                    } else {
                        let tag_id = if let Some(&existing) = style_id_by_norm.get(&norm_key) {
                            existing
                        } else {
                            let id = next_tag_id;
                            next_tag_id += 1;
                            let key = format!("rpr_{id}");
                            original_data.insert(key.clone(), raw_rpr.clone());
                            tags.insert(
                                id,
                                InlineTag {
                                    id,
                                    kind: InlineTagKind::Paired,
                                    can_reorder: true,
                                    can_copy: true,
                                    can_delete: false,
                                    original_data_ref: key,
                                    label: Some("style".into()),
                                },
                            );
                            style_id_by_norm.insert(norm_key.clone(), id);
                            id
                        };
                        if active_style_id != Some(tag_id) {
                            close_active_style(&mut active_style_id, &mut tokens);
                            tokens.push(InlineToken::Open(tag_id));
                            active_style_id = Some(tag_id);
                        }
                        push_merged_text(&mut tokens, txt.to_string());
                    }
                } else {
                    // Opaque inline run child (<w:br/>, <w:tab/>, <w:drawing>, <w:footnoteReference>, <w:sym>, etc.)
                    close_active_style(&mut active_style_id, &mut tokens);
                    let id = next_tag_id;
                    next_tag_id += 1;
                    let key = format!("ph_{id}");
                    let wrapped = format!("<w:r>{raw_rpr}{}</w:r>", &xml[rchild.range()]);
                    original_data.insert(key.clone(), wrapped);
                    tags.insert(
                        id,
                        InlineTag {
                            id,
                            kind: InlineTagKind::Placeholder,
                            can_reorder: true,
                            can_copy: false,
                            can_delete: false,
                            original_data_ref: key,
                            label: Some(cname.to_string()),
                        },
                    );
                    tokens.push(InlineToken::Placeholder(id));
                }
            }
            continue;
        }

        // Preserve any other paragraph child elements (<w:fldSimple>, run-level <w:sdt>, <w:ins>/<w:del>) verbatim!
        close_active_style(&mut active_style_id, &mut tokens);
        let id = next_tag_id;
        next_tag_id += 1;
        let key = format!("ph_{id}");
        original_data.insert(key.clone(), xml[child.range()].to_string());
        tags.insert(
            id,
            InlineTag {
                id,
                kind: InlineTagKind::Placeholder,
                can_reorder: true,
                can_copy: false,
                can_delete: false,
                original_data_ref: key,
                label: Some(name.to_string()),
            },
        );
        tokens.push(InlineToken::Placeholder(id));
    }

    // Flush any unclosed multi-paragraph complex field buffer so `<w:fldChar begin/>` is never deleted!
    if !complex_field_raw.is_empty() {
        close_active_style(&mut active_style_id, &mut tokens);
        let id = next_tag_id;
        let key = format!("ph_{id}");
        original_data.insert(key.clone(), std::mem::take(&mut complex_field_raw));
        tags.insert(
            id,
            InlineTag {
                id,
                kind: InlineTagKind::Placeholder,
                can_reorder: true,
                can_copy: false,
                can_delete: false,
                original_data_ref: key,
                label: Some("unclosed_field".into()),
            },
        );
        tokens.push(InlineToken::Placeholder(id));
    }
    close_active_style(&mut active_style_id, &mut tokens);

    let ir = SegmentIr {
        tokens,
        tags,
        original_data,
    };
    let source_plain = ir.plain_text();
    if source_plain.trim().is_empty() {
        return None;
    }

    let locator = Locator {
        part_path: part_path.to_string(),
        paragraph_index: Some(para_idx),
        native_anchor: native_anchor.clone(),
        display: format!("{part_path}#p{para_idx}"),
        ..Default::default()
    };
    let norm_hash = ir.normalized_hash();
    let seg = Segment {
        id: format!("{part_path}:p:{para_idx}"),
        locator,
        container_role: role,
        source_plain,
        source_norm_hash: norm_hash.clone(),
        prev_seg_hash: None,
        next_seg_hash: None,
        ice_double_hash: norm_hash,
        ir,
        layout_box: None,
    };

    Some((
        DocxParagraphPlan {
            segment: seg,
            xml_range: p_range,
            p_open_tag,
            p_pr_xml,
            base_rpr_xml,
            preserved_prefix_xml,
            preserved_suffix_xml,
            fallback_mirror_range: None,
        },
        warnings,
    ))
}

fn rebuild_docx_paragraph(
    plan: &DocxParagraphPlan,
    target: &SegmentIr,
    target_lang: &str,
    rtl: bool,
) -> String {
    let mut out = String::new();
    out.push_str(&plan.p_open_tag);

    // Preserve pPr and inject <w:bidi/> if translating into an RTL target language
    match &plan.p_pr_xml {
        Some(ppr) => {
            if rtl && !ppr.contains("<w:bidi") {
                if let Some(idx) = ppr.rfind("</w:pPr>") {
                    out.push_str(&ppr[..idx]);
                    out.push_str("<w:bidi/>");
                    out.push_str(&ppr[idx..]);
                } else {
                    out.push_str(ppr);
                }
            } else {
                out.push_str(ppr);
            }
        }
        None if rtl => {
            out.push_str("<w:pPr><w:bidi/></w:pPr>");
        }
        None => {}
    }
    out.push_str(&plan.preserved_prefix_xml);

    let base_rpr = inject_docx_lang_and_rtl(plan.base_rpr_xml.as_deref(), target_lang, rtl);
    let mut open_stack: Vec<u32> = Vec::new();

    for tok in &target.tokens {
        match tok {
            InlineToken::Open(id) => {
                if let Some(tag) = target.tags.get(id)
                    && let Some(orig) = target.original_data.get(&tag.original_data_ref)
                    && let Some((h_open, _)) = decode_link_data(orig)
                {
                    out.push_str(&h_open);
                }
                open_stack.push(*id);
            }
            InlineToken::Close(id) => {
                open_stack.pop();
                if let Some(tag) = target.tags.get(id)
                    && target
                        .original_data
                        .get(&tag.original_data_ref)
                        .is_some_and(|o| decode_link_data(o).is_some())
                {
                    out.push_str("</w:hyperlink>");
                }
            }
            InlineToken::Placeholder(id) => {
                if let Some(tag) = target.tags.get(id) {
                    if let Some(raw_xml) = target.original_data.get(&tag.original_data_ref) {
                        out.push_str(raw_xml);
                    }
                }
            }
            InlineToken::Text(text) => {
                if text.is_empty() {
                    continue;
                }
                let run_rpr = if let Some(top_id) = open_stack.last() {
                    let owned_rpr = target
                        .tags
                        .get(top_id)
                        .and_then(|t| target.original_data.get(&t.original_data_ref))
                        .map(|s| {
                            if let Some((_, r)) = decode_link_data(s) {
                                r
                            } else {
                                s.clone()
                            }
                        })
                        .filter(|s| !s.is_empty());
                    inject_docx_lang_and_rtl(
                        owned_rpr.as_deref().or(plan.base_rpr_xml.as_deref()),
                        target_lang,
                        rtl,
                    )
                } else {
                    base_rpr.clone()
                };
                out.push_str("<w:r>");
                out.push_str(&run_rpr);
                out.push_str(&format_text_element("w:t", text));
                out.push_str("</w:r>");
            }
        }
    }

    out.push_str(&plan.preserved_suffix_xml);
    out.push_str("</w:p>");
    out
}

fn decode_link_data(raw: &str) -> Option<(String, String)> {
    if let Some(rest) = raw.strip_prefix("LINKLEN:") {
        let (len_str, payload) = rest.split_once(':')?;
        let open_len: usize = len_str.parse().ok()?;
        if open_len <= payload.len() && payload.is_char_boundary(open_len) {
            return Some((
                payload[..open_len].to_string(),
                payload[open_len..].to_string(),
            ));
        }
        None
    } else if let Some(rest) = raw.strip_prefix("LINK|") {
        rest.split_once('|')
            .map(|(a, b)| (a.to_string(), b.to_string()))
    } else {
        None
    }
}

fn run_is_hidden_vanish(run: Node<'_, '_>) -> bool {
    let Some(rpr) = run
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "rPr")
    else {
        return false;
    };
    rpr.children().any(|c| {
        c.is_element()
            && matches!(c.tag_name().name(), "vanish" | "webHidden")
            && !matches!(attr_by_local(c, "val"), Some("0" | "false" | "off"))
    })
}

fn has_locked_or_bound_sdt_ancestor(node: Node<'_, '_>) -> bool {
    for anc in node.ancestors().skip(1) {
        if anc.is_element() && anc.tag_name().name() == "sdt" {
            if let Some(sdt_pr) = anc.children().find(|c| c.has_tag_name("sdtPr")) {
                let has_binding = sdt_pr
                    .descendants()
                    .any(|d| d.is_element() && d.tag_name().name() == "dataBinding");
                let has_lock = sdt_pr.descendants().any(|d| {
                    d.is_element()
                        && d.tag_name().name() == "lock"
                        && attr_by_local(d, "val")
                            .map(|v| v == "sdtContentLocked" || v == "contentLocked")
                            .unwrap_or(false)
                });
                if has_binding || has_lock {
                    return true;
                }
            }
        }
    }
    false
}

fn inject_docx_lang_and_rtl(existing_rpr: Option<&str>, target_lang: &str, rtl: bool) -> String {
    let bcp47 = crate::patch::escape_xml_attr(&normalize_ooxml_locale(target_lang));
    let lang_el = if rtl {
        format!("<w:lang w:val=\"{bcp47}\" w:bidi=\"{bcp47}\"/>")
    } else if matches!(
        ut_core::glossary::primary_lang(target_lang),
        "ja" | "zh" | "ko"
    ) {
        format!("<w:lang w:val=\"{bcp47}\" w:eastAsia=\"{bcp47}\"/>")
    } else {
        format!("<w:lang w:val=\"{bcp47}\"/>")
    };
    let rtl_el = if rtl { "<w:rtl/>" } else { "" };

    match existing_rpr {
        None | Some("") => format!("<w:rPr>{rtl_el}{lang_el}</w:rPr>"),
        Some(rpr) => {
            // Strip any existing `<w:lang .../>` or `<w:lang ...></w:lang>` using XML-aware removal!
            let cleaned = strip_self_closing_tag(rpr, "w:lang");
            if let Some(idx) = cleaned.rfind("</w:rPr>") {
                let mut s = String::with_capacity(cleaned.len() + 64);
                s.push_str(&cleaned[..idx]);
                if rtl && !cleaned.contains("<w:rtl") {
                    s.push_str("<w:rtl/>");
                }
                s.push_str(&lang_el);
                s.push_str(&cleaned[idx..]);
                s
            } else {
                format!("<w:rPr>{rtl_el}{lang_el}</w:rPr>")
            }
        }
    }
}

/// Remove XML elements matching `tag_name` (both self-closing `<w:lang .../>` and paired `<w:lang ...></w:lang>`)
/// safely using `quick_xml::Reader` (namespace-prefix agnostic so Word 2010+ `w14:`/`w15:`/`w16:` sibling tags never fail!).
pub(crate) fn strip_self_closing_tag(xml: &str, tag_name: &str) -> String {
    use quick_xml::Reader;
    use quick_xml::events::Event;

    let local = tag_name.split(':').next_back().unwrap_or(tag_name);
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut out = String::with_capacity(xml.len());
    let mut last_copy = 0usize;
    let mut skip_depth = 0usize;

    loop {
        let ev_start = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let ev_end = reader.buffer_position() as usize;
                let n_local = e.local_name();
                if skip_depth > 0 {
                    skip_depth += 1;
                } else if n_local.as_ref() == local {
                    out.push_str(&xml[last_copy..ev_start]);
                    skip_depth = 1;
                }
                if skip_depth > 0 {
                    last_copy = ev_end;
                }
            }
            Ok(Event::End(_)) => {
                let ev_end = reader.buffer_position() as usize;
                if skip_depth > 0 {
                    skip_depth -= 1;
                    last_copy = ev_end;
                }
            }
            Ok(Event::Empty(e)) => {
                let ev_end = reader.buffer_position() as usize;
                let n_local = e.local_name();
                if skip_depth > 0 {
                    last_copy = ev_end;
                } else if n_local.as_ref() == local {
                    out.push_str(&xml[last_copy..ev_start]);
                    last_copy = ev_end;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {
                if skip_depth > 0 {
                    last_copy = reader.buffer_position() as usize;
                }
            }
            Err(_) => return xml.to_string(),
        }
    }
    if last_copy <= xml.len() {
        out.push_str(&xml[last_copy..]);
    }
    out
}

pub(crate) fn normalize_ooxml_locale(lang: &str) -> String {
    match lang.to_ascii_lowercase().as_str() {
        "en" => "en-US".into(),
        "de" => "de-DE".into(),
        "fr" => "fr-FR".into(),
        "es" => "es-ES".into(),
        "ja" => "ja-JP".into(),
        "zh" => "zh-CN".into(),
        "ko" => "ko-KR".into(),
        "ar" => "ar-SA".into(),
        "he" => "he-IL".into(),
        "pl" => "pl-PL".into(),
        "ru" => "ru-RU".into(),
        "pt" => "pt-BR".into(),
        other => other.to_string(),
    }
}

fn normalize_visual_rpr(rpr: &str) -> String {
    let mut s = strip_self_closing_tag(rpr, "w:noProof");
    s = strip_self_closing_tag(&s, "w:lang");
    s.retain(|c| !c.is_whitespace());
    s
}

fn collect_run_text(run: Node<'_, '_>) -> String {
    let mut s = String::new();
    for c in run.children() {
        if c.is_element() && c.tag_name().name() == "t" {
            if let Some(t) = c.text() {
                s.push_str(t);
            }
        }
    }
    s
}

fn collect_plain_text(node: Node<'_, '_>) -> String {
    let mut s = String::new();
    for d in node.descendants() {
        if d.is_element() && d.tag_name().name() == "t" {
            if let Some(t) = d.text() {
                s.push_str(t);
            }
        }
    }
    s
}

fn push_merged_text(tokens: &mut Vec<InlineToken>, text: String) {
    if let Some(InlineToken::Text(prev)) = tokens.last_mut() {
        prev.push_str(&text);
    } else {
        tokens.push(InlineToken::Text(text));
    }
}

fn has_ancestor_named(node: Node<'_, '_>, name: &str) -> bool {
    find_ancestor_named(node, name).is_some()
}

fn find_ancestor_named<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    let mut cur = node.parent();
    while let Some(p) = cur {
        if p.is_element() && p.tag_name().name() == name {
            return Some(p);
        }
        cur = p.parent();
    }
    None
}

fn is_vmerge_continuation(tc: Node<'_, '_>) -> bool {
    tc.children()
        .find(|c| c.is_element() && c.tag_name().name() == "tcPr")
        .and_then(|pr| {
            pr.children()
                .find(|c| c.is_element() && c.tag_name().name() == "vMerge")
        })
        .map(|vm| attr_by_local(vm, "val").is_none())
        .unwrap_or(false)
}

fn infer_docx_role(part_path: &str, p: Node<'_, '_>, p_pr: Option<Node<'_, '_>>) -> ContainerRole {
    if part_path.contains("header") {
        return ContainerRole::Header;
    }
    if part_path.contains("footer") {
        return ContainerRole::Footer;
    }
    if part_path.contains("footnote") {
        return ContainerRole::Footnote;
    }
    if part_path.contains("endnote") {
        return ContainerRole::Endnote;
    }
    if has_ancestor_named(p, "tc") {
        return ContainerRole::TableCell;
    }
    if let Some(pr) = p_pr {
        if let Some(style) = pr
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "pStyle")
            .and_then(|s| attr_by_local(s, "val"))
        {
            if style.to_ascii_lowercase().starts_with("heading")
                || style.eq_ignore_ascii_case("title")
            {
                return ContainerRole::Heading;
            }
        }
    }
    ContainerRole::DocumentBody
}

pub(crate) fn attr_by_local<'a>(node: Node<'a, '_>, local: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == local)
        .map(|a| a.value())
}
