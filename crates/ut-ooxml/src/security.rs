use std::collections::HashSet;
use std::io::{Read, Seek};

use roxmltree::{Document, ParsingOptions};
use ut_core::{Locator, Severity, UtError, UtResult, Warning, WarningCode};
use zip::ZipArchive;

use crate::{OoxmlKind, OoxmlPolicy};

const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const ZIP_MAGIC_LOCAL: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];
const ZIP_MAGIC_EMPTY: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OoxmlLimits {
    pub max_archive_bytes: u64,
    pub max_entries: usize,
    pub max_part_bytes: u64,
    pub max_total_uncompressed_bytes: u64,
    pub max_compression_ratio: f64,
    pub ratio_check_min_bytes: u64,
    pub max_xml_depth: usize,
    pub max_attrs_per_elem: usize,
}

impl Default for OoxmlLimits {
    fn default() -> Self {
        Self {
            max_archive_bytes: 250 * 1024 * 1024,
            max_entries: 10_000,
            max_part_bytes: 50 * 1024 * 1024,
            max_total_uncompressed_bytes: 250 * 1024 * 1024,
            max_compression_ratio: 100.0,
            ratio_check_min_bytes: 64 * 1024,
            max_xml_depth: 128,
            max_attrs_per_elem: 256,
        }
    }
}

/// Sniff magic bytes BEFORE passing bytes to `zip::ZipArchive` so password-encrypted OOXML
/// and legacy `.doc/.ppt/.xls` produce exact actionable diagnostics rather than "corrupt zip".
pub fn sniff_container(bytes: &[u8]) -> UtResult<()> {
    if bytes.len() >= 8 && bytes[..8] == OLE2_MAGIC {
        // UTF-16LE "EncryptedPackage" signature inside OLE2 Compound File directory
        let encrypted_marker: Vec<u8> = "EncryptedPackage"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let info_marker: Vec<u8> = "EncryptionInfo"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        if bytes
            .windows(encrypted_marker.len())
            .any(|w| w == encrypted_marker)
            || bytes.windows(info_marker.len()).any(|w| w == info_marker)
        {
            return Err(UtError::UnsupportedInput {
                code: "ENCRYPTED_OOXML".into(),
                message: "File is a password-protected / encrypted Office document (OLE2 EncryptedPackage). Remove password protection before translating.".into(),
            });
        }
        return Err(UtError::UnsupportedInput {
            code: "LEGACY_OLE2_OFFICE".into(),
            message: "File is a legacy binary Office format (.doc/.ppt/.xls). Save as modern OOXML (.docx/.pptx/.xlsx) first.".into(),
        });
    }

    if bytes.len() < 4 || (bytes[..4] != ZIP_MAGIC_LOCAL && bytes[..4] != ZIP_MAGIC_EMPTY) {
        return Err(UtError::UnsupportedInput {
            code: "NOT_AN_OOXML_ARCHIVE".into(),
            message: "Input does not start with a valid ZIP/OPC header".into(),
        });
    }

    Ok(())
}

/// Open ZIP strictly checking entry count, zip-slip path containment, symlinks, and duplicate case-insensitive OPC names.
pub fn open_zip_strict<R: Read + Seek>(reader: R, limits: &OoxmlLimits) -> UtResult<ZipArchive<R>> {
    let mut archive = ZipArchive::new(reader).map_err(|e| UtError::UnsupportedInput {
        code: "INVALID_ZIP".into(),
        message: format!("Failed to read ZIP container: {e}"),
    })?;

    if archive.has_duplicate_names() {
        return Err(UtError::SecurityRefusal {
            code: "ZIP_DUPLICATE_ENTRY".into(),
            message: "Archive contains exact duplicate ZIP central-directory entry names (shadowing risk)".into(),
        });
    }

    if archive.has_overlapping_entries().unwrap_or(true) {
        return Err(UtError::SecurityRefusal {
            code: "ZIP_OVERLAPPING_ENTRIES".into(),
            message: "Archive contains overlapping compressed byte ranges (ZIP bomb risk)".into(),
        });
    }

    if archive.len() > limits.max_entries {
        return Err(UtError::SecurityRefusal {
            code: "ZIP_TOO_MANY_ENTRIES".into(),
            message: format!(
                "Archive has {} entries (limit: {})",
                archive.len(),
                limits.max_entries
            ),
        });
    }

    let mut seen_lower = HashSet::with_capacity(archive.len());
    let mut declared_total: u64 = 0;

    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| UtError::UnsupportedInput {
            code: "INVALID_ZIP_ENTRY".into(),
            message: format!("Failed to inspect ZIP entry #{i}: {e}"),
        })?;

        if entry.is_symlink() {
            return Err(UtError::SecurityRefusal {
                code: "ZIP_SYMLINK_REJECTED".into(),
                message: format!("Archive contains symlink entry '{:?}'", entry.name()),
            });
        }

        let raw_name = entry.name().map_err(|e| UtError::SecurityRefusal {
            code: "ZIP_SLIP_REJECTED".into(),
            message: format!("Invalid ZIP entry filename: {e}"),
        })?;
        if raw_name.contains('\\')
            || raw_name.starts_with('/')
            || raw_name.contains(':')
            || raw_name.bytes().any(|b| b < 0x20 || b == 0x7F)
        {
            return Err(UtError::SecurityRefusal {
                code: "ZIP_SLIP_REJECTED".into(),
                message: format!("Unsafe archive entry path '{raw_name}' rejected"),
            });
        }

        let Some(enclosed) = entry.enclosed_name() else {
            return Err(UtError::SecurityRefusal {
                code: "ZIP_SLIP_REJECTED".into(),
                message: format!("Unsafe archive path '{raw_name}' rejected"),
            });
        };

        let norm_lower = enclosed
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if !seen_lower.insert(norm_lower.clone()) {
            return Err(UtError::SecurityRefusal {
                code: "ZIP_DUPLICATE_ENTRY".into(),
                message: format!(
                    "Archive contains duplicate case-insensitive OPC part '{norm_lower}'"
                ),
            });
        }

        declared_total = declared_total.saturating_add(entry.size());
        if declared_total > limits.max_total_uncompressed_bytes {
            return Err(UtError::SecurityRefusal {
                code: "ZIP_BOMB_TOTAL_SIZE".into(),
                message: format!(
                    "Declared uncompressed archive size exceeds safety cap ({} bytes)",
                    limits.max_total_uncompressed_bytes
                ),
            });
        }
    }

    Ok(archive)
}

/// Read a single ZIP part with real stream byte caps (`.take(limit + 1)`) and compression ratio guards.
pub fn read_part_bounded<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limits: &OoxmlLimits,
    running_total: &mut u64,
) -> UtResult<Vec<u8>> {
    let entry = archive
        .by_name(name)
        .map_err(|e| UtError::UnsupportedInput {
            code: "MISSING_OPC_PART".into(),
            message: format!("Missing expected OPC part '{name}': {e}"),
        })?;
    let compressed = entry.compressed_size().max(1);
    let mut buf = Vec::new();
    let cap = limits.max_part_bytes.saturating_add(1);
    let mut limited = entry.take(cap);
    limited.read_to_end(&mut buf)?;

    if buf.len() as u64 > limits.max_part_bytes {
        return Err(UtError::SecurityRefusal {
            code: "ZIP_PART_SIZE_EXCEEDED".into(),
            message: format!(
                "Part '{name}' exceeded uncompressed limit ({} bytes)",
                limits.max_part_bytes
            ),
        });
    }

    *running_total = running_total.saturating_add(buf.len() as u64);
    if *running_total > limits.max_total_uncompressed_bytes {
        return Err(UtError::SecurityRefusal {
            code: "ZIP_BOMB_TOTAL_READ".into(),
            message: format!(
                "Cumulative decompressed bytes exceeded limit ({} bytes)",
                limits.max_total_uncompressed_bytes
            ),
        });
    }

    if buf.len() as u64 >= limits.ratio_check_min_bytes {
        let ratio = buf.len() as f64 / compressed as f64;
        if ratio > limits.max_compression_ratio {
            return Err(UtError::SecurityRefusal {
                code: "ZIP_BOMB_RATIO".into(),
                message: format!(
                    "Part '{name}' has suspicious compression ratio {ratio:.1}:1 (limit {:.1}:1)",
                    limits.max_compression_ratio
                ),
            });
        }
    }

    Ok(buf)
}

pub fn decode_xml_utf8(bytes: &[u8], part_name: &str) -> UtResult<String> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8(bytes[3..].to_vec()).map_err(|e| UtError::UnsupportedInput {
            code: "INVALID_XML_UTF8".into(),
            message: format!("Part '{part_name}' is not valid UTF-8: {e}"),
        });
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let payload = &bytes[2..];
        if !payload.len().is_multiple_of(2) {
            return Err(UtError::UnsupportedInput {
                code: "INVALID_XML_UTF16".into(),
                message: format!("Part '{part_name}' has truncated UTF-16LE byte length"),
            });
        }
        let units: Vec<u16> = payload
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let decoded = String::from_utf16(&units).map_err(|e| UtError::UnsupportedInput {
            code: "INVALID_XML_UTF16".into(),
            message: format!("Part '{part_name}' is not valid UTF-16LE: {e}"),
        })?;
        return Ok(rewrite_utf16_xml_decl(&decoded));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
        let payload = &bytes[2..];
        if !payload.len().is_multiple_of(2) {
            return Err(UtError::UnsupportedInput {
                code: "INVALID_XML_UTF16".into(),
                message: format!("Part '{part_name}' has truncated UTF-16BE byte length"),
            });
        }
        let units: Vec<u16> = payload
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        let decoded = String::from_utf16(&units).map_err(|e| UtError::UnsupportedInput {
            code: "INVALID_XML_UTF16".into(),
            message: format!("Part '{part_name}' is not valid UTF-16BE: {e}"),
        })?;
        return Ok(rewrite_utf16_xml_decl(&decoded));
    }
    String::from_utf8(bytes.to_vec()).map_err(|e| UtError::UnsupportedInput {
        code: "INVALID_XML_UTF8".into(),
        message: format!("Part '{part_name}' is not valid UTF-8: {e}"),
    })
}

fn rewrite_utf16_xml_decl(xml: &str) -> String {
    let trimmed = xml.trim_start();
    let offset = xml.len() - trimmed.len();
    if !trimmed.starts_with("<?xml") {
        return xml.to_string();
    }
    let Some(end_rel) = trimmed.find("?>") else {
        return xml.to_string();
    };
    let decl = &trimmed[..end_rel + 2];
    let lower = decl.to_ascii_lowercase();
    for pat in [
        "encoding=\"utf-16le\"",
        "encoding=\"utf-16be\"",
        "encoding=\"utf-16\"",
        "encoding='utf-16le'",
        "encoding='utf-16be'",
        "encoding='utf-16'",
    ] {
        if let Some(pos) = lower.find(pat) {
            let mut out = String::with_capacity(xml.len());
            out.push_str(&xml[..offset + pos]);
            out.push_str("encoding=\"UTF-8\"");
            out.push_str(&xml[offset + pos + pat.len()..]);
            return out;
        }
    }
    xml.to_string()
}

/// Streaming O(N)-time, O(1)-memory XML pre-validator run BEFORE `roxmltree` DOM construction
/// to prevent quadratic attribute resolution, namespace-depth blowups, and DTD/XXE attacks.
fn prevalidate_xml_streaming(xml: &str, part_name: &str, limits: &OoxmlLimits) -> UtResult<()> {
    use quick_xml::Reader;
    use quick_xml::events::Event;

    let mut reader = Reader::from_str(xml);
    let mut depth: usize = 0;
    let mut total_elems: usize = 0;
    let mut total_attrs: usize = 0;

    loop {
        match reader.read_event() {
            Ok(Event::DocType(_)) => {
                return Err(UtError::SecurityRefusal {
                    code: "XML_DTD_REJECTED".into(),
                    message: format!("XML DTD/DOCTYPE declaration rejected in '{part_name}'"),
                });
            }
            Ok(Event::Start(e)) => {
                depth += 1;
                total_elems += 1;
                if depth > limits.max_xml_depth {
                    return Err(UtError::SecurityRefusal {
                        code: "XML_DEPTH_EXCEEDED".into(),
                        message: format!(
                            "XML nesting depth in '{part_name}' exceeded limit ({})",
                            limits.max_xml_depth
                        ),
                    });
                }
                if total_elems > 500_000 {
                    return Err(UtError::SecurityRefusal {
                        code: "XML_NODE_LIMIT_EXCEEDED".into(),
                        message: format!(
                            "XML element count in '{part_name}' exceeded 500,000 limit"
                        ),
                    });
                }
                let mut attr_count = 0usize;
                for attr in e.attributes() {
                    let _ = attr.map_err(|err| UtError::UnsupportedInput {
                        code: "MALFORMED_XML".into(),
                        message: format!("Malformed XML attribute in '{part_name}': {err}"),
                    })?;
                    attr_count += 1;
                    total_attrs += 1;
                    if attr_count > limits.max_attrs_per_elem {
                        return Err(UtError::SecurityRefusal {
                            code: "XML_ATTR_LIMIT_EXCEEDED".into(),
                            message: format!(
                                "Element in '{part_name}' exceeded attribute limit ({})",
                                limits.max_attrs_per_elem
                            ),
                        });
                    }
                    if total_attrs > 2_000_000 {
                        return Err(UtError::SecurityRefusal {
                            code: "XML_ATTR_LIMIT_EXCEEDED".into(),
                            message: format!(
                                "Total XML attributes in '{part_name}' exceeded limit"
                            ),
                        });
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                total_elems += 1;
                if depth + 1 > limits.max_xml_depth {
                    return Err(UtError::SecurityRefusal {
                        code: "XML_DEPTH_EXCEEDED".into(),
                        message: format!(
                            "XML nesting depth in '{part_name}' exceeded limit ({})",
                            limits.max_xml_depth
                        ),
                    });
                }
                if total_elems > 500_000 {
                    return Err(UtError::SecurityRefusal {
                        code: "XML_NODE_LIMIT_EXCEEDED".into(),
                        message: format!(
                            "XML element count in '{part_name}' exceeded 500,000 limit"
                        ),
                    });
                }
                let mut attr_count = 0usize;
                for attr in e.attributes() {
                    let _ = attr.map_err(|err| UtError::UnsupportedInput {
                        code: "MALFORMED_XML".into(),
                        message: format!("Malformed XML attribute in '{part_name}': {err}"),
                    })?;
                    attr_count += 1;
                    total_attrs += 1;
                    if attr_count > limits.max_attrs_per_elem || total_attrs > 2_000_000 {
                        return Err(UtError::SecurityRefusal {
                            code: "XML_ATTR_LIMIT_EXCEEDED".into(),
                            message: format!(
                                "Element in '{part_name}' exceeded attribute limit ({})",
                                limits.max_attrs_per_elem
                            ),
                        });
                    }
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(UtError::UnsupportedInput {
                    code: "MALFORMED_XML".into(),
                    message: format!("Malformed XML in '{part_name}': {e}"),
                });
            }
            _ => {}
        }
    }
    Ok(())
}

/// Parse XML strictly rejecting DTD/XXE (`allow_dtd: false`) and checking nesting depth & attribute caps
/// via an O(N) streaming pre-scan before DOM allocation.
pub fn parse_xml_strict<'a>(
    xml: &'a str,
    part_name: &str,
    limits: &OoxmlLimits,
) -> UtResult<Document<'a>> {
    prevalidate_xml_streaming(xml, part_name, limits)?;
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 500_000,
            ..ParsingOptions::default()
        },
    )
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("DTD") {
            UtError::SecurityRefusal {
                code: "XML_DTD_REJECTED".into(),
                message: format!("XML DTD/entity declaration rejected in '{part_name}': {msg}"),
            }
        } else {
            UtError::UnsupportedInput {
                code: "MALFORMED_XML".into(),
                message: format!("Malformed XML in '{part_name}': {msg}"),
            }
        }
    })?;

    // Check nesting depth & attribute count bounds
    fn walk(
        node: roxmltree::Node<'_, '_>,
        depth: usize,
        part_name: &str,
        limits: &OoxmlLimits,
    ) -> UtResult<()> {
        if depth > limits.max_xml_depth {
            return Err(UtError::SecurityRefusal {
                code: "XML_DEPTH_EXCEEDED".into(),
                message: format!(
                    "XML nesting depth in '{part_name}' exceeded limit ({})",
                    limits.max_xml_depth
                ),
            });
        }
        if node.is_element() && node.attributes().len() > limits.max_attrs_per_elem {
            return Err(UtError::SecurityRefusal {
                code: "XML_ATTR_LIMIT_EXCEEDED".into(),
                message: format!(
                    "Element <{}> in '{part_name}' exceeded attribute limit ({})",
                    node.tag_name().name(),
                    limits.max_attrs_per_elem
                ),
            });
        }
        for child in node.children() {
            if child.is_element() {
                walk(child, depth + 1, part_name, limits)?;
            }
        }
        Ok(())
    }

    walk(doc.root_element(), 1, part_name, limits)?;
    Ok(doc)
}

pub fn list_archive_names<R: Read + Seek>(archive: &ZipArchive<R>) -> UtResult<Vec<String>> {
    let mut out = Vec::with_capacity(archive.len());
    for res in archive.file_names() {
        let name = res.map_err(|e| UtError::UnsupportedInput {
            code: "INVALID_ZIP_FILENAME".into(),
            message: format!("Invalid ZIP entry filename: {e}"),
        })?;
        out.push(name.into_owned());
    }
    Ok(out)
}

pub fn archive_has_name<R: Read + Seek>(archive: &ZipArchive<R>, target: &str) -> bool {
    archive
        .file_names()
        .any(|r| r.map(|n| n.as_ref() == target).unwrap_or(false))
}

pub fn detect_ooxml_kind<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    limits: &OoxmlLimits,
) -> UtResult<OoxmlKind> {
    let mut total = 0u64;
    let ct_bytes = read_part_bounded(archive, "[Content_Types].xml", limits, &mut total)?;
    let ct_xml = decode_xml_utf8(&ct_bytes, "[Content_Types].xml")?;
    let _ = parse_xml_strict(&ct_xml, "[Content_Types].xml", limits)?;

    if ct_xml.contains("wordprocessingml.document.main")
        || ct_xml.contains("wordprocessingml.document.macroEnabled")
        || archive_has_name(archive, "word/document.xml")
    {
        Ok(OoxmlKind::Docx)
    } else if ct_xml.contains("presentationml.presentation.main")
        || ct_xml.contains("presentationml.presentation.macroEnabled")
        || archive_has_name(archive, "ppt/presentation.xml")
    {
        Ok(OoxmlKind::Pptx)
    } else if ct_xml.contains("spreadsheetml.sheet.main")
        || ct_xml.contains("spreadsheetml.sheet.macroEnabled")
        || archive_has_name(archive, "xl/workbook.xml")
    {
        Ok(OoxmlKind::Xlsx)
    } else {
        Err(UtError::UnsupportedInput {
            code: "UNSUPPORTED_OPC_PACKAGE".into(),
            message: "ZIP archive is not a recognized DOCX, PPTX, or XLSX package".into(),
        })
    }
}

/// Package-wide security & structural hazard scan (macros, signatures, external rels, SmartArt, charts, media).
pub fn scan_package_hazards<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    policy: &OoxmlPolicy,
) -> UtResult<(Vec<Warning>, Vec<Warning>, Vec<String>)> {
    let mut blockers = Vec::new();
    let mut warnings = Vec::new();
    let mut skipped_parts = Vec::new();
    let mut running_total = 0u64;

    let names = list_archive_names(archive)?;

    // Check [Content_Types].xml via parsed XML attributes (defeats numeric character entity bypasses like &#109;acroEnabled!)
    let ct_bytes = read_part_bounded(
        archive,
        "[Content_Types].xml",
        &policy.limits,
        &mut running_total,
    )?;
    let ct_xml = decode_xml_utf8(&ct_bytes, "[Content_Types].xml")?;
    let ct_doc = parse_xml_strict(&ct_xml, "[Content_Types].xml", &policy.limits)?;
    let mut macro_found = ct_doc.descendants().any(|n| {
        n.is_element()
            && n.attribute("ContentType").is_some_and(|ct| {
                let lc = ct.to_ascii_lowercase();
                lc.contains("macroenabled") || lc.contains("vbaproject") || lc.contains("activex")
            })
    });

    for name in &names {
        let lower = name.replace('\\', "/").to_ascii_lowercase();
        if lower.contains("vbaproject.bin")
            || lower.contains("vbadata.xml")
            || lower.contains("/activex/")
            || lower.starts_with("xl/macrosheets/")
        {
            macro_found = true;
            skipped_parts.push(name.clone());
        } else if lower.starts_with("_xmlsignatures/") {
            let w = Warning {
                code: WarningCode::DigitalSignature,
                severity: if policy.allow_digital_signatures {
                    Severity::Warning
                } else {
                    Severity::Blocking
                },
                locator: Some(simple_locator(name)),
                message: format!(
                    "Digital signature part '{name}' detected; modifying XML invalidates signatures"
                ),
                detail: None,
            };
            if policy.allow_digital_signatures {
                warnings.push(w);
            } else {
                blockers.push(w);
            }
            skipped_parts.push(name.clone());
        } else if lower.contains("/diagrams/data") && lower.ends_with(".xml") {
            warnings.push(Warning {
                code: WarningCode::SmartArtSkipped,
                severity: Severity::Warning,
                locator: Some(simple_locator(name)),
                message: format!(
                    "SmartArt diagram '{name}' skipped (dual data/drawing sync not yet enabled)"
                ),
                detail: None,
            });
            skipped_parts.push(name.clone());
        } else if lower.contains("/charts/chart") && lower.ends_with(".xml") {
            warnings.push(Warning {
                code: WarningCode::ChartSkipped,
                severity: Severity::Warning,
                locator: Some(simple_locator(name)),
                message: format!("Embedded chart '{name}' skipped (cached strings revert without linked embeddings/*.xlsx)"),
                detail: None,
            });
            skipped_parts.push(name.clone());
        } else if (lower.starts_with("word/media/") || lower.starts_with("ppt/media/"))
            && (lower.ends_with(".png")
                || lower.ends_with(".jpg")
                || lower.ends_with(".jpeg")
                || lower.ends_with(".webp")
                || lower.ends_with(".bmp"))
        {
            warnings.push(Warning {
                code: WarningCode::ImageTextUnhandled,
                severity: Severity::Info,
                locator: Some(simple_locator(name)),
                message: format!("Embedded raster image '{name}' was not OCR-inspected for text"),
                detail: None,
            });
        }

        // Always inspect .rels files independently of earlier path checks!
        if lower.ends_with(".rels") {
            let rel_bytes = read_part_bounded(archive, name, &policy.limits, &mut running_total)?;
            let rel_xml = decode_xml_utf8(&rel_bytes, name)?;
            let doc = parse_xml_strict(&rel_xml, name, &policy.limits)?;
            for node in doc.descendants().filter(|n| n.has_tag_name("Relationship")) {
                let target_mode = node.attribute("TargetMode").unwrap_or("");
                if target_mode.eq_ignore_ascii_case("External") {
                    let rel_type = node.attribute("Type").unwrap_or("");
                    let rel_type_lc = rel_type.to_ascii_lowercase();
                    let target = node.attribute("Target").unwrap_or("").trim();
                    let target_lc = target.to_ascii_lowercase();
                    let is_benign_hyperlink = rel_type_lc.ends_with("/hyperlink")
                        && (target_lc.starts_with("http://")
                            || target_lc.starts_with("https://")
                            || target_lc.starts_with("mailto:"));
                    if !is_benign_hyperlink {
                        let is_high_risk = rel_type_lc.ends_with("/attachedtemplate")
                            || rel_type_lc.ends_with("/oleobject")
                            || rel_type_lc.ends_with("/frame")
                            || rel_type_lc.ends_with("/subdocument")
                            || rel_type_lc.ends_with("/externallinkpath")
                            || target_lc.starts_with("file:")
                            || target_lc.starts_with("ms-msdt:")
                            || target_lc.starts_with("search-ms:")
                            || target.starts_with("\\\\");
                        let w = Warning {
                            code: WarningCode::ExternalRelationship,
                            severity: if is_high_risk {
                                Severity::Blocking
                            } else {
                                Severity::Warning
                            },
                            locator: Some(simple_locator(name)),
                            message: format!(
                                "External relationship ({rel_type}) targeting '{target}' will never be followed"
                            ),
                            detail: None,
                        };
                        if is_high_risk {
                            blockers.push(w);
                        } else {
                            warnings.push(w);
                        }
                    }
                }
            }
        }
    }

    if macro_found {
        let w = Warning {
            code: WarningCode::MacroDetected,
            severity: if policy.allow_macros {
                Severity::Warning
            } else {
                Severity::Blocking
            },
            locator: Some(simple_locator("[Content_Types].xml")),
            message:
                "Macro-enabled package or VBA/ActiveX content detected; refused by default policy"
                    .into(),
            detail: None,
        };
        if policy.allow_macros {
            warnings.push(w);
        } else {
            blockers.push(w);
        }
    }

    Ok((blockers, warnings, skipped_parts))
}

pub fn simple_locator(part_path: &str) -> Locator {
    Locator {
        part_path: part_path.to_string(),
        display: part_path.to_string(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_xml_handles_utf8_utf16le_and_utf16be_boms() {
        let xml = "<?xml version=\"1.0\" encoding=\"utf-16\"?><root>Hi</root>";
        let mut utf16be = vec![0xFE, 0xFF];
        for unit in xml.encode_utf16() {
            utf16be.extend_from_slice(&unit.to_be_bytes());
        }
        let decoded = decode_xml_utf8(&utf16be, "test.xml").expect("utf16be");
        assert!(decoded.contains("encoding=\"UTF-8\""));
        assert!(decoded.contains("<root>Hi</root>"));

        let mut truncated = utf16be;
        truncated.pop();
        assert!(matches!(
            decode_xml_utf8(&truncated, "test.xml"),
            Err(UtError::UnsupportedInput { code, .. }) if code == "INVALID_XML_UTF16"
        ));
    }
}
