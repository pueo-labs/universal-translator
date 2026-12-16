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
        .filter(|n| {
            let lower = n.to_ascii_lowercase();
            lower.starts_with("xl/worksheets/") && lower.ends_with(".xml")
        })
        .collect();
    // Sort numerically by trailing sheet number (sheet1, sheet2, ..., sheet10) instead of lexicographically!
    sheets.sort_by(|a, b| {
        let num = |s: &str| -> u64 {
            s.trim_end_matches(".xml")
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .chars()
                .rev()
                .collect::<String>()
                .parse::<u64>()
                .unwrap_or(u64::MAX)
        };
        num(a).cmp(&num(b)).then_with(|| a.cmp(b))
    });
    Ok(sheets)
}

/// Collect visible cell text inside `<si>` or `<is>`, strictly excluding East Asian `<rPh>` phonetic furigana runs!
fn collect_xlsx_visible_text(node: roxmltree::Node<'_, '_>) -> String {
    let mut text = String::new();
    for child in node.children().filter(|c| c.is_element()) {
        match child.tag_name().name() {
            "t" => {
                if let Some(t) = child.text() {
                    text.push_str(t);
                }
            }
            "r" => {
                for rch in child
                    .children()
                    .filter(|c| c.is_element() && c.tag_name().name() == "t")
                {
                    if let Some(t) = rch.text() {
                        text.push_str(t);
                    }
                }
            }
            // Deliberately ignore `<rPh>` phonetic runs & `<phoneticPr>` metadata!
            _ => {}
        }
    }
    text
}

fn load_shared_strings<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    policy: &OoxmlPolicy,
    running_total: &mut u64,
) -> UtResult<(Option<String>, Vec<SharedStringItem>)> {
    if !archive_has_name(archive, "xl/sharedStrings.xml") {
        return Ok((None, Vec::new()));
    }
    let bytes = read_part_bounded(
        archive,
        "xl/sharedStrings.xml",
        &policy.limits,
        running_total,
    )?;
    let xml = decode_xml_utf8(&bytes, "xl/sharedStrings.xml")?;
    let doc = parse_xml_strict(&xml, "xl/sharedStrings.xml", &policy.limits)?;

    let mut items = Vec::new();
    for si in doc
        .root_element()
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "si")
    {
        items.push(SharedStringItem {
            plain: collect_xlsx_visible_text(si),
        });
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
                let mut target_text = target_ir.plain_text();
                if starts_with_formula_trigger(&target_text)
                    && !starts_with_formula_trigger(&seg.source_plain)
                {
                    warnings.push(Warning {
                        code: WarningCode::FormulaInjectionRisk,
                        severity: Severity::Warning,
                        locator: Some(seg.locator.clone()),
                        message: "Translated cell text introduced a spreadsheet formula trigger (=, +, -, @); neutralized with leading quote".into(),
                        detail: Some(target_text.clone()),
                    });
                    // Neutralize newly introduced formula/DDE trigger so downstream Excel edit/CSV export cannot execute it!
                    target_text = format!("'{target_text}");
                }

                match &cell.source {
                    XlsxCellSource::SharedIndex { v_range, .. } => {
                        let new_idx = orig_shared_len + appended_shared.len();
                        appended_shared.push(target_text);
                        let v_tag = extract_tag_qname(&plan.original_xml[v_range.clone()], "v");
                        patches.push(BytePatch {
                            start: v_range.start,
                            end: v_range.end,
                            replacement: format!("<{v_tag}>{new_idx}</{v_tag}>"),
                        });
                    }
                    XlsxCellSource::InlineString { is_range } => {
                        let is_tag = extract_tag_qname(&plan.original_xml[is_range.clone()], "is");
                        let t_tag = match is_tag.split_once(':') {
                            Some((pfx, _)) => format!("{pfx}:t"),
                            None => "t".to_string(),
                        };
                        patches.push(BytePatch {
                            start: is_range.start,
                            end: is_range.end,
                            replacement: format!(
                                "<{is_tag}>{}</{is_tag}>",
                                format_text_element(&t_tag, &target_text)
                            ),
                        });
                    }
                }
                translated += 1;
            } else {
                unchanged += 1;
            }
        }

        if !patches.is_empty() {
            let patched =
                apply_byte_patches(&plan.original_xml, patches, &plan.part_path, &policy.limits)?;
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

    let mut cell_seq = 0usize;
    for c in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "c")
    {
        cell_seq += 1;
        // NEVER touch formula cells or cached formula strings (t="str")
        let has_formula = c
            .children()
            .any(|ch| ch.is_element() && ch.tag_name().name() == "f");
        let cell_type = c.attribute("t").unwrap_or("");
        if has_formula || cell_type == "str" {
            formula_skipped += 1;
            continue;
        }

        let cell_ref = c
            .attribute("r")
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("cell_{cell_seq}"));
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
                                        id: format!("{part_path}:{cell_ref}:{cell_seq}"),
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
                    let text = collect_xlsx_visible_text(is_node);
                    if !text.trim().is_empty() {
                        let ir = SegmentIr::plain(text.clone());
                        let norm = ir.normalized_hash();
                        cells.push(XlsxCellPlan {
                            segment: Segment {
                                id: format!("{part_path}:{cell_ref}:{cell_seq}"),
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
    let doc = parse_xml_strict(orig_xml, "xl/sharedStrings.xml", limits)?;
    let root = doc.root_element();
    let root_slice = &orig_xml[root.range()];
    // Preserve optional namespace prefix (e.g. `<x:sst>` vs `<sst>`)!
    let open_end = crate::patch::find_opening_tag_end(root_slice).ok_or_else(|| {
        UtError::UnsupportedInput {
            code: "INVALID_SHARED_STRINGS".into(),
            message: "xl/sharedStrings.xml malformed root element".into(),
        }
    })?;
    let raw_tag = root_slice[1..open_end]
        .split(|c: char| c.is_whitespace() || c == '/')
        .next()
        .unwrap_or("sst");
    let ns_prefix = raw_tag
        .split_once(':')
        .map(|(p, _)| format!("{p}:"))
        .unwrap_or_default();
    let close_tag = format!("</{raw_tag}>");
    let close_pos = orig_xml
        .rfind(&close_tag)
        .ok_or_else(|| UtError::UnsupportedInput {
            code: "INVALID_SHARED_STRINGS".into(),
            message: format!("xl/sharedStrings.xml missing {close_tag}"),
        })?;

    let new_unique = orig_len + appended.len();
    let mut additions = String::new();
    for text in appended {
        additions.push_str(&format!("<{ns_prefix}si>"));
        additions.push_str(&format_text_element(&format!("{ns_prefix}t"), text));
        additions.push_str(&format!("</{ns_prefix}si>"));
    }

    let mut out = String::with_capacity(orig_xml.len() + additions.len() + 64);
    out.push_str(&orig_xml[..close_pos]);
    out.push_str(&additions);
    out.push_str(&orig_xml[close_pos..]);

    // Update ONLY `uniqueCount` (never shrink `count`, which tracks total workbook cell references!)
    if let Ok(new_doc) = parse_xml_strict(&out, "xl/sharedStrings.xml", limits)
        && let Some(patch) = crate::patch::patch_opening_tag_attr(
            &out,
            new_doc.root_element(),
            "uniqueCount",
            &new_unique.to_string(),
        )
    {
        out = apply_byte_patches(&out, vec![patch], "xl/sharedStrings.xml", limits)?;
    }

    let _ = parse_xml_strict(&out, "xl/sharedStrings.xml", limits)?;
    Ok(out)
}

fn extract_tag_qname(slice: &str, fallback: &str) -> String {
    let Some(rest) = slice.strip_prefix('<') else {
        return fallback.to_string();
    };
    let name: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
        .collect();
    if name.is_empty() {
        fallback.to_string()
    } else {
        name
    }
}
