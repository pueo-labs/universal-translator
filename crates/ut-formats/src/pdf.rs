use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult};

/// Pure-Rust structural inspection summary for PDF files (separate reading/OCR fidelity tier).
/// Intentionally does NOT claim editable-OOXML round-trip parity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PdfInspection {
    pub pdf_version: String,
    pub page_count: usize,
    pub encrypted: bool,
    pub has_text_layer: bool,
    pub has_images: bool,
    pub has_signatures: bool,
}

/// Inspect raw PDF bytes with zero external crates to report honest page count, encryption,
/// text-layer vs. scanned-image-only OCR requirement, and digital signatures.
pub fn inspect_pdf_bytes(bytes: &[u8]) -> UtResult<PdfInspection> {
    let header_window = &bytes[..bytes.len().min(1024)];
    let Some(hdr_pos) = find_subslice(header_window, b"%PDF-") else {
        return Err(UtError::UnsupportedInput {
            code: "INVALID_PDF_HEADER".into(),
            message: "File has .pdf extension but does not start with a valid %PDF- header".into(),
        });
    };

    let ver_start = hdr_pos + 5;
    let ver_slice = &header_window[ver_start..header_window.len().min(ver_start + 8)];
    let pdf_version: String = ver_slice
        .iter()
        .take_while(|&&b| b.is_ascii_digit() || b == b'.')
        .map(|&b| b as char)
        .collect();
    let pdf_version = if pdf_version.is_empty() {
        "unknown".into()
    } else {
        pdf_version
    };

    // Count `/Type /Page` (excluding `/Type /Pages` parent tree nodes)
    let page_count = count_pdf_leaf_pages(bytes);
    let encrypted = contains_pdf_name(bytes, b"/Encrypt");
    let has_fonts = contains_pdf_name(bytes, b"/Font") || contains_pdf_name(bytes, b"/BaseFont");
    let has_text_ops = contains_pdf_text_operator(bytes);
    let has_text_layer = has_fonts || has_text_ops;
    let has_images = contains_pdf_name(bytes, b"/Image") || contains_pdf_name(bytes, b"/XObject");
    let has_signatures =
        contains_pdf_name(bytes, b"/ByteRange") || contains_pdf_name(bytes, b"/Sig");

    Ok(PdfInspection {
        pdf_version,
        page_count,
        encrypted,
        has_text_layer,
        has_images,
        has_signatures,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn is_pdf_delim_or_ws(b: u8) -> bool {
    b.is_ascii_whitespace()
        || matches!(
            b,
            b'/' | b'<' | b'>' | b'[' | b']' | b'(' | b')' | b'{' | b'}' | b'%'
        )
}

fn contains_pdf_name(bytes: &[u8], name: &[u8]) -> bool {
    let mut i = 0usize;
    while i + name.len() <= bytes.len() {
        if let Some(rel) = find_subslice(&bytes[i..], name) {
            let pos = i + rel;
            let after = bytes.get(pos + name.len()).copied();
            if after.is_none_or(is_pdf_delim_or_ws) {
                return true;
            }
            i = pos + name.len();
        } else {
            break;
        }
    }
    false
}

fn contains_pdf_text_operator(bytes: &[u8]) -> bool {
    // Look for standalone `BT` text-object markers bounded by whitespace/newlines
    let mut i = 0usize;
    while i + 2 <= bytes.len() {
        if let Some(rel) = find_subslice(&bytes[i..], b"BT") {
            let pos = i + rel;
            let before_ok = pos == 0 || bytes[pos - 1].is_ascii_whitespace();
            let after_ok = bytes
                .get(pos + 2)
                .is_none_or(|b| b.is_ascii_whitespace());
            if before_ok && after_ok {
                return true;
            }
            i = pos + 2;
        } else {
            break;
        }
    }
    false
}

fn count_pdf_leaf_pages(bytes: &[u8]) -> usize {
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 5 <= bytes.len() {
        if let Some(rel) = find_subslice(&bytes[i..], b"/Type") {
            let mut cur = i + rel + 5;
            while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                cur += 1;
            }
            if bytes[cur..].starts_with(b"/Page") {
                let after = bytes.get(cur + 5).copied();
                // Distinguish `/Type /Page` from `/Type /Pages` or `/Type /PageLabel`
                if after.is_none_or(is_pdf_delim_or_ws) {
                    count += 1;
                }
            }
            i = cur.max(i + rel + 5);
        } else {
            break;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspects_text_scanned_encrypted_and_invalid_pdfs_honestly() {
        let text_pdf = b"%PDF-1.7\n1 0 obj << /Type /Pages /Count 2 >> endobj\n\
            2 0 obj << /Type /Page /Resources << /Font << /F1 4 0 R >> >> >> endobj\n\
            3 0 obj << /Type /Page >> stream\nBT /F1 12 Tf (Hello) Tj ET\nendstream endobj\n";
        let rep = inspect_pdf_bytes(text_pdf).expect("text pdf");
        assert_eq!(rep.pdf_version, "1.7");
        assert_eq!(rep.page_count, 2);
        assert!(rep.has_text_layer);
        assert!(!rep.encrypted);

        let scanned_pdf = b"%PDF-1.4\n1 0 obj << /Type /Page /Resources << /XObject << /Im0 2 0 R >> >> >> endobj\n\
            2 0 obj << /Subtype /Image /Width 100 /Height 100 >> endobj\n";
        let srep = inspect_pdf_bytes(scanned_pdf).expect("scanned pdf");
        assert_eq!(srep.page_count, 1);
        assert!(!srep.has_text_layer);
        assert!(srep.has_images);

        let enc_pdf = b"%PDF-2.0\n1 0 obj << /Type /Page >> endobj\ntrailer << /Encrypt 5 0 R >>\n";
        let erep = inspect_pdf_bytes(enc_pdf).expect("enc pdf");
        assert_eq!(erep.pdf_version, "2.0");
        assert!(erep.encrypted);

        let fake_pdf = b"NOT A REAL PDF FILE";
        assert!(inspect_pdf_bytes(fake_pdf).is_err());
    }
}
