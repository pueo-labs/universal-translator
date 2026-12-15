use std::collections::HashMap;
use std::io::{Read, Seek, Write};

use ut_core::glossary::starts_with_formula_trigger;
use ut_core::{
    ContainerRole, Glossary, InspectReport, Locator, QaConfig, Segment, SegmentIr, Severity,
    UtError, UtResult, Warning, WarningCode,
};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::patch::{BytePatch, apply_byte_patches, format_text_element};
use crate::security::{
    archive_has_name, decode_xml_utf8, list_archive_names, parse_xml_strict, read_part_bounded,
    scan_package_hazards, simple_locator,
};
use crate::{OoxmlPolicy, SegmentTranslator, TranslateOutcome, translate_with_validation};

#[derive(Debug, Clone)]
struct SharedStringItem {
    plain: String,
}

#[derive(Debug, Clone)]
enum XlsxCellSource {
    SharedIndex {
        _old_index: usize,
        v_range: std::ops::Range<usize>,
    },
    InlineString {
        is_range: std::ops::Range<usize>,
    },
}

struct XlsxCellPlan {
    segment: Segment,
    source: XlsxCellSource,
}

struct XlsxSheetPlan {
    part_path: String,
    original_xml: String,
    cells: Vec<XlsxCellPlan>,
    formula_skipped: usize,
    warnings: Vec<Warning>,
}

fn discover_sheet_parts<R: Read + Seek>(archive: &ZipArchive<R>) -> UtResult<Vec<String>> {
    let mut sheets: Vec<String> = list_archive_names(archive)?
        .into_iter()
        .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .collect();
    sheets.sort();
    Ok(sheets)
}

fn load_shared_strings<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    policy: &OoxmlPolicy,
    running_total: &mut u64,
) -> UtResult<(Option<String>, Vec<SharedStringItem>)> {
    if !archive_has_name(archive, "xl/sharedStrings.xml") {
        return Ok((None, Vec::new()));
    }
    let bytes = read_part_bounded(archive, "xl/sharedStrings.xml", &policy.limits, running_total)?;
    let xml = decode_xml_utf8(&bytes, "xl/sharedStrings.xml")?;
    let doc = parse_xml_strict(&xml, "xl/sharedStrings.xml", &policy.limits)?;

    let mut items = Vec::new();
    for si in doc
        .root_element()
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "si")
    {
        let mut text = String::new();
        for d in si.descendants() {
            if d.is_element() && d.tag_name().name() == "t" {
                if let Some(t) = d.text() {
                    text.push_str(t);
                }
            }
        }
        items.push(SharedStringItem { plain: text });
    }
    Ok((Some(xml), items))
}

pub fn inspect_xlsx<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    source_path: &str,
    source_sha256: ut_core::ContentHash,
    policy: &OoxmlPolicy,
) -> UtResult<InspectReport> {
    let (blockers, mut warnings, skipped_parts) = scan_package_hazards(archive, policy)?;
    let mut running_total = 0u64;
    let (_, shared) = load_shared_strings(archive, policy, &mut running_total)?;
    let sheets = discover_sheet_parts(archive)?;

    let mut total_segments = 0usize;
    let mut total_formulas = 0usize;
    for sheet in &sheets {
        let plan = plan_xlsx_sheet(archive, sheet, &shared, policy, &mut running_total)?;
        total_segments += plan.cells.len();
        total_formulas += plan.formula_skipped;
        warnings.extend(plan.warnings);
    }

    if total_formulas > 0 {
        warnings.push(Warning {
            code: WarningCode::FormulaSkipped,
            severity: Severity::Info,
            locator: None,
            message: format!("{total_formulas} formula cell(s) preserved untouched"),
            detail: None,
        });
    }
    warnings.push(Warning {
        code: WarningCode::SheetTabPreserved,
        severity: Severity::Info,
        locator: Some(simple_locator("xl/workbook.xml")),
        message: "Sheet tab names kept untranslated by default to prevent cross-sheet #REF! formula breaks".into(),
        detail: None,
    });

    Ok(InspectReport {
        schema_version: ut_core::SCHEMA_VERSION,
        source_path: source_path.to_string(),
        source_sha256,
        format: "xlsx".into(),
        supported: blockers.is_empty(),
        translatable_segments: total_segments,
        parts_inspected: sheets.len(),
        skipped_parts,
        blockers,
        warnings,
    })
}

pub fn extract_xlsx_segments<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    policy: &OoxmlPolicy,
) -> UtResult<(Vec<Segment>, Vec<Warning>)> {
    let (blockers, mut warnings, _) = scan_package_hazards(archive, policy)?;
    warnings.extend(blockers);
    let mut running_total = 0u64;
    let (_, shared) = load_shared_strings(archive, policy, &mut running_total)?;
    let sheets = discover_sheet_parts(archive)?;
    let mut out = Vec::new();
    for sheet in &sheets {
        let plan = plan_xlsx_sheet(archive, sheet, &shared, policy, &mut running_total)?;
        warnings.extend(plan.warnings);
        for c in plan.cells {
            out.push(c.segment);
        }
    }
    Ok((out, warnings))
}

#[allow(clippy::too_many_arguments)]
pub fn translate_xlsx<R: Read + Seek, W: Write + Seek, T: SegmentTranslator>(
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
    let (shared_xml_opt, shared_items) = load_shared_strings(archive, policy, &mut running_total)?;
    let sheets = discover_sheet_parts(archive)?;

    let mut plans = Vec::new();
    let mut total_formulas = 0usize;
    for sheet in &sheets {
        let plan = plan_xlsx_sheet(archive, sheet, &shared_items, policy, &mut running_total)?;
        total_formulas += plan.formula_skipped;
        warnings.extend(plan.warnings.clone());
        plans.push(plan);
    }
    if total_formulas > 0 {
        warnings.push(Warning {
            code: WarningCode::FormulaSkipped,
            severity: Severity::Info,
            locator: None,
            message: format!("{total_formulas} formula cell(s) preserved untouched"),
            detail: None,
        });
    }
    warnings.push(Warning {
        code: WarningCode::SheetTabPreserved,
        severity: Severity::Info,
        locator: Some(simple_locator("xl/workbook.xml")),
        message: "Sheet tab names kept untranslated by default to prevent cross-sheet #REF! formula breaks".into(),
        detail: None,
    });

    // Compute context hashes
    let mut all_segments: Vec<Segment> = Vec::new();
    for plan in &plans {
        for c in &plan.cells {
            all_segments.push(c.segment.clone());
        }
    }
    Segment::compute_context_hashes(&mut all_segments);
    let mut seg_lookup: HashMap<String, Segment> = all_segments
        .into_iter()
        .map(|s| (s.id.clone(), s))
        .collect();

    // Cell-scoped allocation in sharedStrings.xml prevents mutating unrelated cells that shared an index!
    let mut appended_shared: Vec<String> = Vec::new();
    let orig_shared_len = shared_items.len();

    let mut translated = 0usize;
    let mut unchanged = 0usize;
    let mut suspicious = 0usize;
    let mut total_segments = 0usize;
    let mut patched_parts: HashMap<String, String> = HashMap::new();

    for plan in plans {
        let mut patches = Vec::new();
        for cell in &plan.cells {
            total_segments += 1;
            let seg = seg_lookup
                .remove(&cell.segment.id)
                .unwrap_or_else(|| cell.segment.clone());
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
                let target_text = target_ir.plain_text();
                if starts_with_formula_trigger(&target_text)
                    && !starts_with_formula_trigger(&seg.source_plain)
                {
                    warnings.push(Warning {
                        code: WarningCode::FormulaInjectionRisk,
                        severity: Severity::Warning,
                        locator: Some(seg.locator.clone()),
                        message: "Translated cell text starts with a spreadsheet formula trigger (=, +, -, @)".into(),
                        detail: Some(target_text.clone()),
                    });
                }

                match &cell.source {
                    XlsxCellSource::SharedIndex { v_range, .. } => {
                        let new_idx = orig_shared_len + appended_shared.len();
                        appended_shared.push(target_text);
                        patches.push(BytePatch {
                            start: v_range.start,
                            end: v_range.end,
                            replacement: format!("<v>{new_idx}</v>"),
                        });
                    }
                    XlsxCellSource::InlineString { is_range } => {
                        patches.push(BytePatch {
                            start: is_range.start,
                            end: is_range.end,
                            replacement: format!("<is>{}</is>", format_text_element("t", &target_text)),
                        });
                    }
                }
                translated += 1;
            } else {
                unchanged += 1;
            }
        }

        if !patches.is_empty() {
            let patched = apply_byte_patches(&plan.original_xml, patches, &plan.part_path, &policy.limits)?;
            patched_parts.insert(plan.part_path, patched);
        }
    }

    // Patch xl/sharedStrings.xml if we allocated new cell-scoped <si> entries, updating exact count & uniqueCount!
    if !appended_shared.is_empty() {
        if let Some(orig_ss) = shared_xml_opt {
            let updated_ss = append_shared_strings_xml(
                &orig_ss,
                orig_shared_len,
                &appended_shared,
                &policy.limits,
            )?;
            patched_parts.insert("xl/sharedStrings.xml".into(), updated_ss);
        }
    }

    let mut zip_writer = ZipWriter::new(writer);
    let names = list_archive_names(archive)?;
    for name in names {
        if let Some(new_xml) = patched_parts.remove(&name) {
            let options = SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zip_writer
                .start_file(&name, options)
                .map_err(|e| UtError::Internal(format!("zip write error: {e}")))?;
            zip_writer.write_all(new_xml.as_bytes())?;
        } else {
            let raw_entry = archive
                .by_name(&name)
                .map_err(|e| UtError::Internal(format!("zip copy error for '{name}': {e}")))?;
            zip_writer
                .raw_copy_file(raw_entry)
                .map_err(|e| UtError::Internal(format!("zip raw_copy_file error for '{name}': {e}")))?;
        }
    }
    zip_writer
        .finish()
        .map_err(|e| UtError::Internal(format!("zip finish error: {e}")))?;

    Ok(TranslateOutcome {
        warnings,
        translated,
        unchanged,
        skipped: total_formulas,
        suspicious,
        inaccessible: 0,
        total_segments,
    })
}

fn plan_xlsx_sheet<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    part_path: &str,
    shared: &[SharedStringItem],
    policy: &OoxmlPolicy,
    running_total: &mut u64,
) -> UtResult<XlsxSheetPlan> {
    let bytes = read_part_bounded(archive, part_path, &policy.limits, running_total)?;
    let xml = decode_xml_utf8(&bytes, part_path)?;
    let doc = parse_xml_strict(&xml, part_path, &policy.limits)?;

    let mut cells = Vec::new();
    let mut warnings = Vec::new();
    let mut formula_skipped = 0usize;

    if doc
        .descendants()
        .any(|n| n.is_element() && n.tag_name().name() == "sheetProtection")
    {
        warnings.push(Warning {
            code: WarningCode::WriteProtected,
            severity: Severity::Warning,
            locator: Some(simple_locator(part_path)),
            message: format!("Worksheet '{part_path}' has sheetProtection enabled"),
            detail: None,
        });
    }

    for c in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "c")
    {
        // NEVER touch formula cells or cached formula strings (t="str")
        let has_formula = c
            .children()
            .any(|ch| ch.is_element() && ch.tag_name().name() == "f");
        let cell_type = c.attribute("t").unwrap_or("");
        if has_formula || cell_type == "str" {
            formula_skipped += 1;
            continue;
        }

        let cell_ref = c.attribute("r").unwrap_or("A1").to_string();
        match cell_type {
            "s" => {
                if let Some(v_node) = c
                    .children()
                    .find(|ch| ch.is_element() && ch.tag_name().name() == "v")
                {
                    if let Ok(idx) = v_node.text().unwrap_or("").trim().parse::<usize>() {
                        if let Some(item) = shared.get(idx) {
                            if !item.plain.trim().is_empty() {
                                let ir = SegmentIr::plain(item.plain.clone());
                                let norm = ir.normalized_hash();
                                cells.push(XlsxCellPlan {
                                    segment: Segment {
                                        id: format!("{part_path}:{cell_ref}"),
                                        locator: Locator {
                                            part_path: part_path.to_string(),
                                            cell_ref: Some(cell_ref.clone()),
                                            native_anchor: Some(cell_ref.clone()),
                                            display: format!("{part_path}!{cell_ref}"),
                                            ..Default::default()
                                        },
                                        container_role: ContainerRole::SpreadsheetCell,
                                        source_plain: item.plain.clone(),
                                        source_norm_hash: norm.clone(),
                                        prev_seg_hash: None,
                                        next_seg_hash: None,
                                        ice_double_hash: norm,
                                        ir,
                                        layout_box: None,
                                    },
                                    source: XlsxCellSource::SharedIndex {
                                        _old_index: idx,
                                        v_range: v_node.range(),
                                    },
                                });
                            }
                        }
                    }
                }
            }
            "inlineStr" => {
                if let Some(is_node) = c
                    .children()
                    .find(|ch| ch.is_element() && ch.tag_name().name() == "is")
                {
                    let mut text = String::new();
                    for d in is_node.descendants() {
                        if d.is_element() && d.tag_name().name() == "t" {
                            if let Some(t) = d.text() {
                                text.push_str(t);
                            }
                        }
                    }
                    if !text.trim().is_empty() {
                        let ir = SegmentIr::plain(text.clone());
                        let norm = ir.normalized_hash();
                        cells.push(XlsxCellPlan {
                            segment: Segment {
                                id: format!("{part_path}:{cell_ref}"),
                                locator: Locator {
                                    part_path: part_path.to_string(),
                                    cell_ref: Some(cell_ref.clone()),
                                    native_anchor: Some(cell_ref.clone()),
                                    display: format!("{part_path}!{cell_ref}"),
                                    ..Default::default()
                                },
                                container_role: ContainerRole::SpreadsheetCell,
                                source_plain: text,
                                source_norm_hash: norm.clone(),
                                prev_seg_hash: None,
                                next_seg_hash: None,
                                ice_double_hash: norm,
                                ir,
                                layout_box: None,
                            },
                            source: XlsxCellSource::InlineString {
                                is_range: is_node.range(),
                            },
                        });
                    }
                }
            }
            _ => {}
        }
    }

    Ok(XlsxSheetPlan {
        part_path: part_path.to_string(),
        original_xml: xml,
        cells,
        formula_skipped,
        warnings,
    })
}

fn append_shared_strings_xml(
    orig_xml: &str,
    orig_len: usize,
    appended: &[String],
    limits: &crate::security::OoxmlLimits,
) -> UtResult<String> {
    let close_pos = orig_xml.rfind("</sst>").ok_or_else(|| {
        UtError::UnsupportedInput {
            code: "INVALID_SHARED_STRINGS".into(),
            message: "xl/sharedStrings.xml missing </sst>".into(),
        }
    })?;

    let new_unique = orig_len + appended.len();
    let mut additions = String::new();
    for text in appended {
        additions.push_str("<si>");
        additions.push_str(&format_text_element("t", text));
        additions.push_str("</si>");
    }

    let mut out = String::with_capacity(orig_xml.len() + additions.len() + 64);
    out.push_str(&orig_xml[..close_pos]);
    out.push_str(&additions);
    out.push_str(&orig_xml[close_pos..]);

    // Update `uniqueCount="..."` and `count="..."` attributes on `<sst ...>`
    out = replace_sst_attr(&out, "uniqueCount", new_unique);
    out = replace_sst_attr(&out, "count", new_unique);

    let _ = parse_xml_strict(&out, "xl/sharedStrings.xml", limits)?;
    Ok(out)
}

fn replace_sst_attr(xml: &str, attr: &str, new_val: usize) -> String {
    let needle = format!("{attr}=\"");
    if let Some(sst_start) = xml.find("<sst") {
        if let Some(sst_end_rel) = xml[sst_start..].find('>') {
            let open_tag = &xml[sst_start..sst_start + sst_end_rel];
            if let Some(pos) = open_tag.find(&needle) {
                let val_start = sst_start + pos + needle.len();
                if let Some(end_rel) = xml[val_start..].find('"') {
                    let mut out = String::with_capacity(xml.len() + 8);
                    out.push_str(&xml[..val_start]);
                    out.push_str(&new_val.to_string());
                    out.push_str(&xml[val_start + end_rel..]);
                    return out;
                }
            }
        }
    }
    xml.to_string()
}
