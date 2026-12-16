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

/// Quote-aware finder for the closing `>` of an XML opening tag (ignoring `>` inside attribute quotes).
pub fn find_opening_tag_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut quote: Option<u8> = None;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
    }
    None
}

/// Replace or insert an attribute value inside an existing XML opening tag slice (quote- & boundary-aware).
pub fn patch_opening_tag_attr(
    xml: &str,
    elem: roxmltree::Node<'_, '_>,
    attr_name: &str,
    new_value: &str,
) -> Option<BytePatch> {
    let range = elem.range();
    let elem_slice = &xml[range.clone()];
    let open_end_rel = find_opening_tag_end(elem_slice)?;
    let open_tag = &elem_slice[..=open_end_rel];
    let escaped = escape_xml_attr(new_value);

    // Walk attributes quote-aware inside the opening tag so substring names (`xdescr`) or quoted text never collide!
    let bytes = open_tag.as_bytes();
    let mut i = 1usize; // skip '<'
    // Skip tag name
    while i < open_end_rel && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }
    while i < open_end_rel {
        while i < open_end_rel && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= open_end_rel || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < open_end_rel
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &open_tag[name_start..i];
        while i < open_end_rel && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= open_end_rel || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < open_end_rel && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= open_end_rel || !(bytes[i] == b'"' || bytes[i] == b'\'') {
            continue;
        }
        let q = bytes[i];
        i += 1;
        let val_start = i;
        while i < open_end_rel && bytes[i] != q {
            i += 1;
        }
        let val_end = i;
        if i < open_end_rel {
            i += 1; // skip closing quote
        }
        if name == attr_name {
            return Some(BytePatch {
                start: range.start + val_start,
                end: range.start + val_end,
                replacement: escaped,
            });
        }
    }

    // Insert before closing `/>` or `>`
    let insert_rel = if open_end_rel > 0 && bytes[open_end_rel - 1] == b'/' {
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
