use quick_xml::escape::escape;
use ut_core::{UtError, UtResult};

use crate::security::{OoxmlLimits, parse_xml_strict};

/// A single exact byte-span splice inside an XML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BytePatch {
    pub start: usize,
    pub end: usize,
    pub replacement: String,
}

/// Apply non-overlapping UTF-8 byte-span patches without re-serializing untouched XML,
/// then strictly re-parse with `roxmltree` to guarantee well-formedness.
pub fn apply_byte_patches(
    original: &str,
    mut patches: Vec<BytePatch>,
    part_name: &str,
    limits: &OoxmlLimits,
) -> UtResult<String> {
    if patches.is_empty() {
        return Ok(original.to_string());
    }

    patches.sort_by_key(|p| (p.start, p.end));
    for pair in patches.windows(2) {
        if pair[0].end > pair[1].start {
            return Err(UtError::Internal(format!(
                "overlapping XML byte patches in '{part_name}': {}..{} vs {}..{}",
                pair[0].start, pair[0].end, pair[1].start, pair[1].end
            )));
        }
    }

    let mut out = String::with_capacity(original.len() + 256);
    let mut cursor = 0usize;
    for p in &patches {
        if p.end > original.len() || p.start > p.end {
            return Err(UtError::Internal(format!(
                "out-of-bounds XML byte patch in '{part_name}': {}..{} (len {})",
                p.start,
                p.end,
                original.len()
            )));
        }
        out.push_str(&original[cursor..p.start]);
        out.push_str(&p.replacement);
        cursor = p.end;
    }
    out.push_str(&original[cursor..]);

    // Proof of XML well-formedness after patching!
    let _ = parse_xml_strict(&out, part_name, limits)?;
    Ok(out)
}

pub fn escape_xml_text(s: &str) -> String {
    escape(s).into_owned()
}

pub fn escape_xml_attr(s: &str) -> String {
    escape(s).replace('"', "&quot;").replace('\'', "&apos;")
}

pub fn needs_xml_space_preserve(text: &str) -> bool {
    text.starts_with(char::is_whitespace)
        || text.ends_with(char::is_whitespace)
        || text.contains("  ")
        || text.contains('\t')
}

/// Emit `<w:t>` (or `<t>` for XLSX) with `xml:space="preserve"` whenever whitespace could collapse.
pub fn format_text_element(tag_name: &str, text: &str) -> String {
    let escaped = escape_xml_text(text);
    if needs_xml_space_preserve(text) {
        format!("<{tag_name} xml:space=\"preserve\">{escaped}</{tag_name}>")
    } else {
        format!("<{tag_name}>{escaped}</{tag_name}>")
    }
}

/// Replace or insert an attribute value inside an existing XML opening tag slice.
pub fn patch_opening_tag_attr(
    xml: &str,
    elem: roxmltree::Node<'_, '_>,
    attr_name: &str,
    new_value: &str,
) -> Option<BytePatch> {
    let range = elem.range();
    let elem_slice = &xml[range.clone()];
    let open_end_rel = elem_slice.find('>')?;
    let open_tag = &elem_slice[..=open_end_rel];

    // Look for existing attribute `attr_name="..."` or `attr_name='...'`
    let escaped = escape_xml_attr(new_value);
    for quote in ['"', '\''] {
        let needle = format!("{attr_name}={quote}");
        if let Some(attr_pos) = open_tag.find(&needle) {
            let val_start = attr_pos + needle.len();
            if let Some(val_len) = open_tag[val_start..].find(quote) {
                return Some(BytePatch {
                    start: range.start + val_start,
                    end: range.start + val_start + val_len,
                    replacement: escaped,
                });
            }
        }
    }

    // Insert before closing `/>` or `>`
    let insert_rel = if open_tag.ends_with("/>") {
        open_end_rel - 1
    } else {
        open_end_rel
    };
    Some(BytePatch {
        start: range.start + insert_rel,
        end: range.start + insert_rel,
        replacement: format!(" {attr_name}=\"{escaped}\""),
    })
}
