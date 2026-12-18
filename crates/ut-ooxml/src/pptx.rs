use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, Write};

use roxmltree::Node;
use unicode_width::UnicodeWidthStr;
use ut_core::{
    AutofitMode, ContainerRole, Glossary, InlineTag, InlineTagKind, InlineToken, InspectReport,
    LayoutBoxSpec, Locator, QaConfig, Segment, SegmentIr, Severity, UtError, UtResult, Warning,
    WarningCode,
};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::docx::{attr_by_local, normalize_ooxml_locale};
use crate::patch::{BytePatch, apply_byte_patches, escape_xml_text, patch_opening_tag_attr};
use crate::security::{
    archive_has_name, decode_xml_utf8, list_archive_names, parse_xml_strict, read_part_bounded,
    scan_package_hazards, simple_locator,
};
use crate::{
    OoxmlPolicy, SegmentTranslator, TranslateOutcome, is_rtl_language, translate_with_validation,
};

const EMU_PER_PT: f64 = 12_700.0;

/// How many untranslated master or layout lines a receipt names one by one.
const MASTER_TEXT_LISTED: usize = 24;

struct PptxParaPlan {
    segment: Segment,
    xml_range: std::ops::Range<usize>,
    p_pr_xml: Option<String>,
    end_para_rpr_xml: Option<String>,
    base_rpr_xml: Option<String>,
}

struct PptxAltTextPlan {
    segment: Segment,
    elem_range: std::ops::Range<usize>,
    attr_name: String,
}

struct PptxPartPlan {
    part_path: String,
    original_xml: String,
    paragraphs: Vec<PptxParaPlan>,
    alt_texts: Vec<PptxAltTextPlan>,
    warnings: Vec<Warning>,
}

/// Discover PPTX slides strictly in presentation order (`p:sldIdLst` + `presentation.xml.rels`),
/// followed by notes slides (when enabled) and optional static master/layout shapes.
type PptxDiscoveredPart = (String, Option<u32>, Option<String>);

fn discover_pptx_parts<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    policy: &OoxmlPolicy,
    running_total: &mut u64,
) -> UtResult<(Vec<PptxDiscoveredPart>, Vec<Warning>)> {
    let mut parts = Vec::new();
    let mut warnings = Vec::new();

    // Parse ppt/_rels/presentation.xml.rels -> rId -> Target
    let mut rel_map: HashMap<String, String> = HashMap::new();
    if archive_has_name(archive, "ppt/_rels/presentation.xml.rels") {
        let bytes = read_part_bounded(
            archive,
            "ppt/_rels/presentation.xml.rels",
            &policy.limits,
            running_total,
        )?;
        let xml = decode_xml_utf8(&bytes, "ppt/_rels/presentation.xml.rels")?;
        let doc = parse_xml_strict(&xml, "ppt/_rels/presentation.xml.rels", &policy.limits)?;
        for rel in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "Relationship")
        {
            if let (Some(id), Some(target)) = (rel.attribute("Id"), rel.attribute("Target")) {
                let norm = target.trim_start_matches('/');
                let full = if norm.starts_with("ppt/") {
                    norm.to_string()
                } else {
                    format!("ppt/{norm}")
                };
                rel_map.insert(id.to_string(), full);
            }
        }
    }

    // Parse ppt/presentation.xml for slide order and modifyVerifier write protection
    if archive_has_name(archive, "ppt/presentation.xml") {
        let bytes = read_part_bounded(
            archive,
            "ppt/presentation.xml",
            &policy.limits,
            running_total,
        )?;
        let xml = decode_xml_utf8(&bytes, "ppt/presentation.xml")?;
        let doc = parse_xml_strict(&xml, "ppt/presentation.xml", &policy.limits)?;
        if doc
            .descendants()
            .any(|n| n.is_element() && n.tag_name().name() == "modifyVerifier")
        {
            warnings.push(Warning {
                code: WarningCode::WriteProtected,
                severity: Severity::Warning,
                locator: Some(simple_locator("ppt/presentation.xml")),
                message: "Presentation has modify protection (p:modifyVerifier)".into(),
                detail: None,
            });
        }

        let mut slide_num = 1u32;
        for sld in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "sldId")
        {
            let sld_id = sld.attribute("id").map(ToString::to_string);
            if let Some(rid) = attr_by_local(sld, "id").and_then(|_| {
                sld.attributes()
                    .find(|a| a.name() == "id" && a.namespace().is_some())
                    .map(|a| a.value())
            }) {
                if let Some(target) = rel_map.get(rid) {
                    if archive_has_name(archive, target) {
                        parts.push((target.clone(), Some(slide_num), sld_id));
                        slide_num += 1;
                    }
                }
            }
        }
    }

    let all_names = list_archive_names(archive)?;

    // Fallback if presentation.xml lacked rId attributes
    if parts.is_empty() {
        let mut fallback: Vec<String> = all_names
            .iter()
            .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
            .cloned()
            .collect();
        fallback.sort();
        for (i, p) in fallback.into_iter().enumerate() {
            parts.push((p, Some((i + 1) as u32), None));
        }
    }

    // Notes slides
    if policy.translate_notes {
        let mut notes: Vec<String> = all_names
            .iter()
            .filter(|n| n.starts_with("ppt/notesSlides/notesSlide") && n.ends_with(".xml"))
            .cloned()
            .collect();
        notes.sort();
        for n in notes {
            parts.push((n, None, None));
        }
    }

    // Report skipped master/layout policy cleanly
    let master_layouts: Vec<String> = all_names
        .iter()
        .filter(|n| {
            (n.starts_with("ppt/slideMasters/") || n.starts_with("ppt/slideLayouts/"))
                && n.ends_with(".xml")
        })
        .cloned()
        .collect();
    if !master_layouts.is_empty() && !policy.translate_master_static {
        // Fixed text on a master or layout shows on every slide that uses it.
        // Name each line so a reviewer can see what stayed in the source language.
        let mut fixed = Vec::new();
        for part in &master_layouts {
            let plan = plan_pptx_part(archive, part, None, None, policy, running_total)?;
            fixed.extend(plan.paragraphs.into_iter().map(|p| p.segment));
        }
        if fixed.is_empty() {
            warnings.push(Warning {
                code: WarningCode::MasterLayoutSkipped,
                severity: Severity::Info,
                locator: None,
                message: format!(
                    "{} slide master/layout part(s) hold no fixed text (template placeholders are never translated)",
                    master_layouts.len()
                ),
                detail: None,
            });
        }
        let more = fixed.len().saturating_sub(MASTER_TEXT_LISTED);
        for segment in fixed.into_iter().take(MASTER_TEXT_LISTED) {
            warnings.push(Warning {
                code: WarningCode::MasterLayoutSkipped,
                severity: Severity::Warning,
                message: format!(
                    "Left untranslated on {}: \"{}\"",
                    segment.locator.part_path,
                    segment.source_plain.chars().take(120).collect::<String>()
                ),
                locator: Some(segment.locator),
                detail: Some(
                    "This text is part of the slide master or layout and shows on every slide that uses it. Use --translate-master-text to include it."
                        .into(),
                ),
            });
        }
        if more > 0 {
            warnings.push(Warning {
                code: WarningCode::MasterLayoutSkipped,
                severity: Severity::Warning,
                locator: None,
                message: format!(
                    "{more} more line(s) of master or layout text were left untranslated"
                ),
                detail: None,
            });
        }
    } else if policy.translate_master_static {
        for ml in master_layouts {
            parts.push((ml, None, None));
        }
    }

    Ok((parts, warnings))
}

pub fn inspect_pptx<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    source_path: &str,
    source_sha256: ut_core::ContentHash,
    policy: &OoxmlPolicy,
) -> UtResult<InspectReport> {
    let (blockers, mut warnings, skipped_parts) = scan_package_hazards(archive, policy)?;
    let mut running_total = 0u64;
    let (parts, disc_warnings) = discover_pptx_parts(archive, policy, &mut running_total)?;
    warnings.extend(disc_warnings);

    let mut total_segments = 0usize;
    for (part, slide_idx, sld_id) in &parts {
        let plan = plan_pptx_part(
            archive,
            part,
            *slide_idx,
            sld_id.as_deref(),
            policy,
            &mut running_total,
        )?;
        total_segments += plan.paragraphs.len() + plan.alt_texts.len();
        warnings.extend(plan.warnings);
    }

    Ok(InspectReport {
        schema_version: ut_core::SCHEMA_VERSION,
        source_path: source_path.to_string(),
        source_sha256,
        format: "pptx".into(),
        supported: blockers.is_empty(),
        translatable_segments: total_segments,
        parts_inspected: parts.len(),
        skipped_parts,
        blockers,
        warnings,
    })
}

pub fn extract_pptx_segments<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    policy: &OoxmlPolicy,
) -> UtResult<(Vec<Segment>, Vec<Warning>)> {
    let (blockers, mut warnings, _) = scan_package_hazards(archive, policy)?;
    warnings.extend(blockers);
    let mut running_total = 0u64;
    let (parts, disc_warnings) = discover_pptx_parts(archive, policy, &mut running_total)?;
    warnings.extend(disc_warnings);

    let mut out = Vec::new();
    for (part, slide_idx, sld_id) in &parts {
        let plan = plan_pptx_part(
            archive,
            part,
            *slide_idx,
            sld_id.as_deref(),
            policy,
            &mut running_total,
        )?;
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
pub fn translate_pptx<R: Read + Seek, W: Write + Seek, T: SegmentTranslator>(
    archive: &mut ZipArchive<R>,
    writer: W,
    source_lang: &str,
    target_lang: &str,
    policy: &OoxmlPolicy,
    glossary: Option<&Glossary>,
    qa_cfg: &QaConfig,
    translator: &mut T,
) -> UtResult<TranslateOutcome> {
    let (blockers, mut warnings, _) = scan_package_hazards(archive, policy)?;
    if let Some(first_blocker) = blockers.first() {
        return Err(UtError::UnsupportedInput {
            code: format!("{:?}", first_blocker.code),
            message: first_blocker.message.clone(),
        });
    }

    let mut running_total = 0u64;
    let (parts, disc_warnings) = discover_pptx_parts(archive, policy, &mut running_total)?;
    warnings.extend(disc_warnings);

    let mut plans = Vec::new();
    for (part, slide_idx, sld_id) in &parts {
        let plan = plan_pptx_part(
            archive,
            part,
            *slide_idx,
            sld_id.as_deref(),
            policy,
            &mut running_total,
        )?;
        warnings.extend(plan.warnings.clone());
        plans.push(plan);
    }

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
    let mut suspicious = 0usize;
    let mut total_segments = 0usize;
    let mut patched_parts: HashMap<String, String> = HashMap::new();
    let rtl = policy.auto_rtl_layout && is_rtl_language(target_lang);

    for plan in plans {
        let mut patches = Vec::new();

        // Group shape-level translated text for Tier-1 overflow estimation
        let mut shape_texts: HashMap<String, (LayoutBoxSpec, Locator, Vec<String>)> =
            HashMap::new();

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
                if let Some(box_spec) = &seg.layout_box {
                    let shape_key = format!(
                        "{}:{}",
                        seg.locator.part_path,
                        seg.locator.shape_id.as_deref().unwrap_or("0")
                    );
                    shape_texts
                        .entry(shape_key)
                        .or_insert_with(|| (box_spec.clone(), seg.locator.clone(), Vec::new()))
                        .2
                        .push(target_ir.plain_text());
                }
                let rebuilt = rebuild_pptx_paragraph(p_plan, &target_ir, target_lang, rtl);
                patches.push(BytePatch {
                    start: p_plan.xml_range.start,
                    end: p_plan.xml_range.end,
                    replacement: rebuilt,
                });
                translated += 1;
            } else {
                unchanged += 1;
            }
        }

        // Tier-1 pure-Rust PPTX box overflow check (never silently shrinks font sizes!)
        for (_, (box_spec, locator, paras)) in shape_texts {
            if let Some(overflow_warn) = estimate_pptx_box_overflow(&box_spec, &paras, &locator) {
                warnings.push(overflow_warn);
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

    // Write output ZIP preserving untouched parts raw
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
        skipped: 0,
        suspicious,
        inaccessible: 0,
        total_segments,
    })
}

fn plan_pptx_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part_path: &str,
    slide_index: Option<u32>,
    sld_id: Option<&str>,
    policy: &OoxmlPolicy,
    running_total: &mut u64,
) -> UtResult<PptxPartPlan> {
    let bytes = read_part_bounded(archive, part_path, &policy.limits, running_total)?;
    let xml = decode_xml_utf8(&bytes, part_path)?;
    let doc = parse_xml_strict(&xml, part_path, &policy.limits)?;

    let is_master_or_layout =
        part_path.contains("slideMasters/") || part_path.contains("slideLayouts/");
    let is_notes = part_path.contains("notesSlides/");

    let mut paragraphs = Vec::new();
    let mut alt_texts = Vec::new();
    let warnings = Vec::new();

    // Shapes (`p:sp`), skipping `mc:Fallback` to prevent duplicate segments & seg.id collisions
    for sp in doc.descendants().filter(|n| {
        n.is_element()
            && n.tag_name().name() == "sp"
            && !n
                .ancestors()
                .any(|a| a.is_element() && a.tag_name().name() == "Fallback")
    }) {
        // Never translate template placeholder prompt text on slideMasters/slideLayouts!
        let ph_type = sp
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "ph")
            .and_then(|ph| ph.attribute("type"));
        if is_master_or_layout
            && sp
                .descendants()
                .any(|n| n.is_element() && n.tag_name().name() == "ph")
        {
            continue;
        }
        let shape_id = sp
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "cNvPr")
            .and_then(|n| n.attribute("id"))
            .unwrap_or("0")
            .to_string();

        let box_spec = extract_shape_box_spec(sp, ph_type);
        let role = if is_notes {
            ContainerRole::SpeakerNotes
        } else if matches!(ph_type, Some("title" | "ctrTitle" | "subTitle")) {
            ContainerRole::SlideTitle
        } else {
            ContainerRole::SlideBody
        };

        if let Some(tx_body) = sp
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "txBody")
        {
            for (para_idx, p) in tx_body
                .children()
                .filter(|c| c.is_element() && c.tag_name().name() == "p")
                .enumerate()
            {
                if let Some(plan) = extract_pptx_paragraph(
                    p,
                    &xml,
                    part_path,
                    slide_index,
                    sld_id,
                    &shape_id,
                    para_idx as u32,
                    role,
                    box_spec.clone(),
                ) {
                    paragraphs.push(plan);
                }
            }
        }
    }

    // Tables (`a:tbl`), skipping `mc:Fallback`
    for (tbl_idx, tbl) in doc
        .descendants()
        .filter(|n| {
            n.is_element()
                && n.tag_name().name() == "tbl"
                && !n
                    .ancestors()
                    .any(|a| a.is_element() && a.tag_name().name() == "Fallback")
        })
        .enumerate()
    {
        for (cell_idx, tc) in tbl
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "tc")
            .enumerate()
        {
            let shape_id = format!("tbl{tbl_idx}_c{cell_idx}");
            for (para_idx, p) in tc
                .descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "p")
                .enumerate()
            {
                if let Some(plan) = extract_pptx_paragraph(
                    p,
                    &xml,
                    part_path,
                    slide_index,
                    sld_id,
                    &shape_id,
                    para_idx as u32,
                    ContainerRole::TableCell,
                    None,
                ) {
                    paragraphs.push(plan);
                }
            }
        }
    }

    // Alt text on `p:cNvPr/@descr`
    if policy.translate_alt_text {
        let mut alt_idx = 0u32;
        for node in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "cNvPr")
        {
            if let Some(descr) = node.attribute("descr") {
                if !descr.trim().is_empty() {
                    let ir = SegmentIr::plain(descr);
                    let shape_id = node.attribute("id").map(ToString::to_string);
                    let display = match slide_index {
                        Some(s) => format!("slide:{s}/alt:{alt_idx}"),
                        None => format!("{part_path}#alt{alt_idx}"),
                    };
                    let seg = Segment {
                        id: format!("{part_path}:alt:{alt_idx}"),
                        locator: Locator {
                            part_path: part_path.to_string(),
                            slide_index,
                            shape_id,
                            paragraph_index: Some(alt_idx),
                            display,
                            ..Default::default()
                        },
                        container_role: ContainerRole::AltText,
                        source_plain: descr.to_string(),
                        source_norm_hash: ir.normalized_hash(),
                        prev_seg_hash: None,
                        next_seg_hash: None,
                        ice_double_hash: ir.normalized_hash(),
                        ir,
                        layout_box: None,
                    };
                    alt_texts.push(PptxAltTextPlan {
                        segment: seg,
                        elem_range: node.range(),
                        attr_name: "descr".into(),
                    });
                    alt_idx += 1;
                }
            }
        }
    }

    Ok(PptxPartPlan {
        part_path: part_path.to_string(),
        original_xml: xml,
        paragraphs,
        alt_texts,
        warnings,
    })
}

fn extract_shape_box_spec(sp: Node<'_, '_>, ph_type: Option<&str>) -> Option<LayoutBoxSpec> {
    let ext = sp
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "ext")?;
    let cx: f64 = ext.attribute("cx")?.parse().ok()?;
    let cy: f64 = ext.attribute("cy")?.parse().ok()?;
    if !cx.is_finite() || !cy.is_finite() || cx <= 0.0 || cy <= 0.0 {
        return None;
    }

    let body_pr = sp
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "bodyPr");
    let l_ins: f64 = body_pr
        .and_then(|b| b.attribute("lIns"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(91_440.0); // 0.1 in default
    let r_ins: f64 = body_pr
        .and_then(|b| b.attribute("rIns"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(91_440.0);
    let t_ins: f64 = body_pr
        .and_then(|b| b.attribute("tIns"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(45_720.0);
    let b_ins: f64 = body_pr
        .and_then(|b| b.attribute("bIns"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(45_720.0);

    let autofit = if let Some(b) = body_pr {
        if b.children().any(|c| c.has_tag_name("noAutofit")) {
            AutofitMode::NoAutofit
        } else if b.children().any(|c| c.has_tag_name("normAutofit")) {
            AutofitMode::NormAutofit
        } else if b.children().any(|c| c.has_tag_name("spAutoFit")) {
            AutofitMode::ShapeAutofit
        } else {
            AutofitMode::Unspecified
        }
    } else {
        AutofitMode::Unspecified
    };

    let is_vertical = body_pr
        .and_then(|b| b.attribute("vert"))
        .is_some_and(|v| v != "horz");

    // Find explicit font size (in hundredths of a point) or sensible default by placeholder type
    let font_size_pt = sp
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "rPr" && n.attribute("sz").is_some())
        .and_then(|r| r.attribute("sz"))
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|sz| sz.is_finite() && *sz > 0.0)
        .map(|sz| sz / 100.0)
        .unwrap_or(match ph_type {
            Some("title" | "ctrTitle") => 32.0,
            _ => 18.0,
        });

    let width_pt = ((cx - l_ins - r_ins) / EMU_PER_PT).max(1.0);
    let height_pt = ((cy - t_ins - b_ins) / EMU_PER_PT).max(1.0);

    Some(LayoutBoxSpec {
        width_pt,
        height_pt,
        font_size_pt,
        autofit,
        is_vertical,
    })
}

/// Pure-Rust Tier-1 PPTX box overflow estimator (flags definite/probable overflow without shrinking text).
pub fn estimate_pptx_box_overflow(
    spec: &LayoutBoxSpec,
    paragraphs: &[String],
    locator: &Locator,
) -> Option<Warning> {
    let (avail_w, avail_h) = if spec.is_vertical {
        (spec.height_pt, spec.width_pt)
    } else {
        (spec.width_pt, spec.height_pt)
    };
    let avg_col_advance = spec.font_size_pt * 0.54; // conservative proportional Latin/wide advance
    let line_height = spec.font_size_pt * 1.25;
    let cols_per_line = (avail_w / avg_col_advance).max(1.0);

    let mut total_lines = 0.0f64;
    for para in paragraphs {
        if para.trim().is_empty() {
            total_lines += 1.0;
            continue;
        }
        // Greedy word-wrap simulation in Unicode visual columns
        let mut cur_cols = 0.0f64;
        let mut para_lines = 1.0f64;
        for word in para.split_whitespace() {
            let w_cols = UnicodeWidthStr::width(word) as f64;
            if cur_cols > 0.0 && cur_cols + 1.0 + w_cols > cols_per_line {
                para_lines += 1.0;
                cur_cols = w_cols;
            } else {
                cur_cols = if cur_cols == 0.0 {
                    w_cols
                } else {
                    cur_cols + 1.0 + w_cols
                };
            }
            if cur_cols > cols_per_line {
                let extra = (cur_cols / cols_per_line).floor();
                para_lines += extra;
                cur_cols -= extra * cols_per_line;
            }
        }
        total_lines += para_lines;
    }

    let est_height = total_lines * line_height;
    let ratio = est_height / avail_h;
    if ratio > 1.02 {
        let mode_note = match spec.autofit {
            AutofitMode::NoAutofit => "box has a:noAutofit (text will clip or overflow)",
            AutofitMode::NormAutofit => {
                "box has a:normAutofit (PowerPoint will shrink text on open)"
            }
            AutofitMode::ShapeAutofit => {
                "box has a:spAutoFit (shape may grow and collide with neighbors)"
            }
            AutofitMode::Unspecified => "fixed box geometry exceeded",
        };
        return Some(Warning {
            code: WarningCode::OverflowRisk,
            severity: Severity::Warning,
            locator: Some(locator.clone()),
            message: format!(
                "Estimated text height ({est_height:.1} pt) exceeds box height ({avail_h:.1} pt, {ratio:.2}x): {mode_note}"
            ),
            detail: Some(format!(
                "width_pt={avail_w:.1} height_pt={avail_h:.1} font_pt={:.1} est_lines={total_lines:.0}",
                spec.font_size_pt
            )),
        });
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn extract_pptx_paragraph(
    p: Node<'_, '_>,
    xml: &str,
    part_path: &str,
    slide_index: Option<u32>,
    sld_id: Option<&str>,
    shape_id: &str,
    para_idx: u32,
    role: ContainerRole,
    box_spec: Option<LayoutBoxSpec>,
) -> Option<PptxParaPlan> {
    let p_range = p.range();
    let p_pr_xml = p
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "pPr")
        .map(|n| xml[n.range()].to_string());
    let end_para_rpr_xml = p
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "endParaRPr")
        .map(|n| xml[n.range()].to_string());

    // Dominant a:rPr hoisting (deterministic BTreeMap + first-seen tie-breaker!)
    let mut rpr_counts: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();
    let mut seen_order = 0usize;
    for child in p
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "r")
    {
        let txt = collect_pptx_run_text(child);
        if txt.is_empty() {
            continue;
        }
        let raw_rpr = child
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "rPr")
            .map(|n| xml[n.range()].to_string())
            .unwrap_or_default();
        // Never hoist hyperlink click properties into the paragraph's default base style!
        if raw_rpr.contains("hlinkClick") {
            continue;
        }
        let norm = normalize_pptx_rpr(&raw_rpr);
        let entry = rpr_counts.entry(norm).or_insert_with(|| {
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
    let mut next_tag_id = 1u32;
    let mut style_id_by_norm: HashMap<String, u32> = HashMap::new();
    let mut active_style_id: Option<u32> = None;

    let close_active = |active: &mut Option<u32>, tokens: &mut Vec<InlineToken>| {
        if let Some(id) = active.take() {
            tokens.push(InlineToken::Close(id));
        }
    };

    for child in p.children().filter(|c| c.is_element()) {
        match child.tag_name().name() {
            "pPr" | "endParaRPr" => continue,
            "br" | "fld" => {
                close_active(&mut active_style_id, &mut tokens);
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
                        label: Some(child.tag_name().name().to_string()),
                    },
                );
                tokens.push(InlineToken::Placeholder(id));
            }
            "r" => {
                let txt = collect_pptx_run_text(child);
                if txt.is_empty() {
                    continue;
                }
                let raw_rpr = child
                    .children()
                    .find(|c| c.is_element() && c.tag_name().name() == "rPr")
                    .map(|n| xml[n.range()].to_string())
                    .unwrap_or_default();
                let is_link = raw_rpr.contains("hlinkClick");
                let norm = normalize_pptx_rpr(&raw_rpr);

                if norm == dominant_key && !is_link {
                    close_active(&mut active_style_id, &mut tokens);
                    if let Some(InlineToken::Text(prev)) = tokens.last_mut() {
                        prev.push_str(&txt);
                    } else {
                        tokens.push(InlineToken::Text(txt));
                    }
                } else {
                    let tag_id = if !is_link {
                        if let Some(&existing) = style_id_by_norm.get(&norm) {
                            existing
                        } else {
                            let id = next_tag_id;
                            next_tag_id += 1;
                            let key = format!("rpr_{id}");
                            original_data.insert(key.clone(), raw_rpr);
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
                            style_id_by_norm.insert(norm, id);
                            id
                        }
                    } else {
                        let id = next_tag_id;
                        next_tag_id += 1;
                        let key = format!("link_{id}");
                        original_data.insert(key.clone(), raw_rpr);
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
                        id
                    };
                    if active_style_id != Some(tag_id) {
                        close_active(&mut active_style_id, &mut tokens);
                        tokens.push(InlineToken::Open(tag_id));
                        active_style_id = Some(tag_id);
                    }
                    if let Some(InlineToken::Text(prev)) = tokens.last_mut() {
                        prev.push_str(&txt);
                    } else {
                        tokens.push(InlineToken::Text(txt));
                    }
                }
            }
            _ => {
                // Preserve unknown/math paragraph children (<a14:m>, <m:oMath>, etc.) as opaque placeholders!
                close_active(&mut active_style_id, &mut tokens);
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
                        label: Some(child.tag_name().name().to_string()),
                    },
                );
                tokens.push(InlineToken::Placeholder(id));
            }
        }
    }
    close_active(&mut active_style_id, &mut tokens);

    let ir = SegmentIr {
        tokens,
        tags,
        original_data,
    };
    let source_plain = ir.plain_text();
    if source_plain.trim().is_empty() {
        return None;
    }

    let native_anchor = sld_id.map(|sid| format!("{sid}:{shape_id}:{para_idx}"));
    let display = match slide_index {
        Some(s) => format!("slide:{s}/shape:{shape_id}/p:{para_idx}"),
        None => format!("{part_path}#shape:{shape_id}/p:{para_idx}"),
    };
    let norm_hash = ir.normalized_hash();
    let seg = Segment {
        id: format!("{part_path}:sp:{shape_id}:p:{para_idx}"),
        locator: Locator {
            part_path: part_path.to_string(),
            slide_index,
            shape_id: Some(shape_id.to_string()),
            paragraph_index: Some(para_idx),
            native_anchor,
            display,
            ..Default::default()
        },
        container_role: role,
        source_plain,
        source_norm_hash: norm_hash.clone(),
        prev_seg_hash: None,
        next_seg_hash: None,
        ice_double_hash: norm_hash,
        ir,
        layout_box: box_spec,
    };

    Some(PptxParaPlan {
        segment: seg,
        xml_range: p_range,
        p_pr_xml,
        end_para_rpr_xml,
        base_rpr_xml,
    })
}

fn rebuild_pptx_paragraph(
    plan: &PptxParaPlan,
    target: &SegmentIr,
    target_lang: &str,
    rtl: bool,
) -> String {
    let bcp47 = crate::patch::escape_xml_attr(&normalize_ooxml_locale(target_lang));
    let mut out = String::from("<a:p>");

    // Preserve a:pPr and set rtl="1" ONLY on the opening <a:pPr ...> tag (never inside children like <a:buChar/>!)
    match &plan.p_pr_xml {
        Some(ppr) => {
            if rtl {
                out.push_str(&upsert_opening_tag_attr(ppr, "rtl", "1"));
            } else {
                out.push_str(ppr);
            }
        }
        None if rtl => out.push_str("<a:pPr rtl=\"1\"/>"),
        None => {}
    }

    let base_rpr = update_pptx_rpr_lang(plan.base_rpr_xml.as_deref(), &bcp47);
    let mut open_stack: Vec<u32> = Vec::new();

    for tok in &target.tokens {
        match tok {
            InlineToken::Open(id) => open_stack.push(*id),
            InlineToken::Close(_) => {
                open_stack.pop();
            }
            InlineToken::Placeholder(id) => {
                if let Some(tag) = target.tags.get(id) {
                    if let Some(raw) = target.original_data.get(&tag.original_data_ref) {
                        out.push_str(raw);
                    }
                }
            }
            InlineToken::Text(text) => {
                if text.is_empty() {
                    continue;
                }
                let run_rpr = if let Some(top_id) = open_stack.last() {
                    let raw = target
                        .tags
                        .get(top_id)
                        .and_then(|t| target.original_data.get(&t.original_data_ref))
                        .map(String::as_str)
                        .filter(|s| !s.is_empty());
                    update_pptx_rpr_lang(raw.or(plan.base_rpr_xml.as_deref()), &bcp47)
                } else {
                    base_rpr.clone()
                };
                out.push_str("<a:r>");
                out.push_str(&run_rpr);
                out.push_str("<a:t>");
                out.push_str(&escape_xml_text(text));
                out.push_str("</a:t></a:r>");
            }
        }
    }

    if let Some(end_rpr) = &plan.end_para_rpr_xml {
        out.push_str(&update_pptx_rpr_lang(Some(end_rpr), &bcp47));
    } else {
        out.push_str(&format!("<a:endParaRPr lang=\"{bcp47}\"/>"));
    }

    out.push_str("</a:p>");
    out
}

/// Safely update or insert an attribute strictly inside the OPENING tag of an XML snippet,
/// preserving all child elements (e.g. `<a:solidFill>`, `<a:buChar>`) and closing tags intact!
fn upsert_opening_tag_attr(elem_xml: &str, attr_name: &str, new_val_escaped: &str) -> String {
    let Some(open_end) = crate::patch::find_opening_tag_end(elem_xml) else {
        return elem_xml.to_string();
    };
    let open_tag = &elem_xml[..=open_end];
    let rest = &elem_xml[open_end + 1..];
    let bytes = open_tag.as_bytes();

    // Scan attributes quote-aware strictly within `open_tag`
    let mut i = 1usize;
    while i < open_end && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }
    while i < open_end {
        while i < open_end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= open_end || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < open_end
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &open_tag[name_start..i];
        while i < open_end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= open_end || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < open_end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= open_end || !(bytes[i] == b'"' || bytes[i] == b'\'') {
            continue;
        }
        let q = bytes[i];
        i += 1;
        let val_start = i;
        while i < open_end && bytes[i] != q {
            i += 1;
        }
        let val_end = i;
        if i < open_end {
            i += 1;
        }
        if name == attr_name {
            let mut out = String::with_capacity(elem_xml.len() + new_val_escaped.len());
            out.push_str(&elem_xml[..val_start]);
            out.push_str(new_val_escaped);
            out.push_str(&elem_xml[val_end..]);
            return out;
        }
    }

    let insert_at = if open_end > 0 && bytes[open_end - 1] == b'/' {
        open_end - 1
    } else {
        open_end
    };
    let mut out =
        String::with_capacity(elem_xml.len() + attr_name.len() + new_val_escaped.len() + 4);
    out.push_str(&elem_xml[..insert_at]);
    out.push_str(&format!(" {attr_name}=\"{new_val_escaped}\""));
    out.push_str(&elem_xml[insert_at..=open_end]);
    out.push_str(rest);
    out
}

fn update_pptx_rpr_lang(existing: Option<&str>, bcp47: &str) -> String {
    match existing {
        None | Some("") => format!("<a:rPr lang=\"{bcp47}\" dirty=\"0\"/>"),
        Some(rpr) => upsert_opening_tag_attr(rpr, "lang", bcp47),
    }
}

fn normalize_pptx_rpr(rpr: &str) -> String {
    let mut cleaned = rpr.to_string();
    for attr in [
        "dirty=\"0\"",
        "dirty=\"1\"",
        "smtClean=\"0\"",
        "smtClean=\"1\"",
        "err=\"1\"",
    ] {
        cleaned = cleaned.replace(attr, "");
    }
    cleaned.retain(|c| !c.is_whitespace());
    cleaned
}

fn collect_pptx_run_text(run: Node<'_, '_>) -> String {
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
