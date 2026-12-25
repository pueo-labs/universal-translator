use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use ut_core::{SCHEMA_VERSION, UtError, UtResult, sha256_bytes};

const MAX_PDF_EXTRACT_BYTES: usize = 32 * 1024 * 1024;
const MAX_PDF_OBJECTS: usize = 25_000;
const MAX_STREAM_DECODED_BYTES: usize = 4 * 1024 * 1024;
const MAX_CUMULATIVE_DECODED_BYTES: usize = 32 * 1024 * 1024;
const MAX_PDF_SPANS: usize = 20_000;
const MAX_CMAP_ENTRIES: usize = 8_192;
const MAX_PAGE_FONTS: usize = 32;
const MAX_FORM_XOBJECT_DEPTH: usize = 4;
const IDENTITY_CTM: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct PdfBBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PdfSpanKind {
    Prose,
    Heading,
    MathOrCode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PdfTextSpan {
    pub span_id: String,
    pub page: usize,
    pub reading_order: usize,
    pub column: usize,
    pub bbox: PdfBBox,
    pub font_size: f64,
    pub kind: PdfSpanKind,
    pub text: String,
    pub protected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PdfPageSummary {
    pub page: usize,
    pub width: f64,
    pub height: f64,
    pub selectable_spans: usize,
    pub protected_spans: usize,
    pub has_images: bool,
    pub requires_ocr: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PdfDocumentIr {
    pub schema_version: u32,
    pub source_sha256: String,
    pub pdf_version: String,
    pub encrypted: bool,
    pub has_signatures: bool,
    pub pages: Vec<PdfPageSummary>,
    pub spans: Vec<PdfTextSpan>,
    pub warnings: Vec<String>,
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
    let mut i = 0usize;
    while i + 2 <= bytes.len() {
        if let Some(rel) = find_subslice(&bytes[i..], b"BT") {
            let pos = i + rel;
            let before_ok = pos == 0 || bytes[pos - 1].is_ascii_whitespace();
            let after_ok = bytes.get(pos + 2).is_none_or(|b| b.is_ascii_whitespace());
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

#[derive(Debug, Clone)]
struct PdfIndirectObj<'a> {
    dict: &'a [u8],
    stream: Option<&'a [u8]>,
}

fn parse_indirect_objects(bytes: &[u8]) -> UtResult<BTreeMap<(u32, u16), PdfIndirectObj<'_>>> {
    let mut objects = BTreeMap::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(rel_obj) = find_subslice(&bytes[i..], b"obj") else {
            break;
        };
        let obj_pos = i + rel_obj;
        let after_obj = bytes.get(obj_pos + 3);
        if !after_obj.is_some_and(u8::is_ascii_whitespace) {
            i = obj_pos + 3;
            continue;
        }
        // Scan backward on the current line/header for `<num> <gen> obj`
        let line_start = bytes[..obj_pos]
            .iter()
            .rposition(|&b| b == b'\n' || b == b'\r')
            .map_or(0, |p| p + 1);
        let hdr = String::from_utf8_lossy(&bytes[line_start..obj_pos]);
        let parts: Vec<&str> = hdr.split_whitespace().collect();
        if parts.len() != 2 {
            i = obj_pos + 3;
            continue;
        }
        let (Ok(obj_num), Ok(gen_num)) = (parts[0].parse::<u32>(), parts[1].parse::<u16>()) else {
            i = obj_pos + 3;
            continue;
        };
        if objects.len() >= MAX_PDF_OBJECTS {
            return Err(UtError::SecurityRefusal {
                code: "PDF_TOO_MANY_OBJECTS".into(),
                message: format!("PDF object count exceeded {MAX_PDF_OBJECTS} safety limit."),
            });
        }

        let body_start = obj_pos + 3;
        let Some(rel_endobj) = find_subslice(&bytes[body_start..], b"endobj") else {
            break;
        };
        let mut body_end = body_start + rel_endobj;
        let mut dict_slice = &bytes[body_start..body_end];
        let mut stream_slice = None;

        if let Some(rel_stream) = find_subslice(dict_slice, b"stream") {
            let stream_kw = body_start + rel_stream;
            let before_ok = stream_kw == body_start
                || bytes[stream_kw - 1].is_ascii_whitespace()
                || bytes[stream_kw - 1] == b'>';
            let after_kw = stream_kw + 6;
            if before_ok
                && bytes
                    .get(after_kw)
                    .is_some_and(|&b| b == b'\r' || b == b'\n')
            {
                let mut data_start = after_kw;
                if bytes.get(data_start) == Some(&b'\r') {
                    data_start += 1;
                }
                if bytes.get(data_start) == Some(&b'\n') {
                    data_start += 1;
                }
                if let Some(rel_es) = find_subslice(&bytes[data_start..], b"endstream") {
                    let mut data_end = data_start + rel_es;
                    if data_end > data_start && bytes[data_end - 1] == b'\n' {
                        data_end -= 1;
                    }
                    if data_end > data_start && bytes[data_end - 1] == b'\r' {
                        data_end -= 1;
                    }
                    dict_slice = &bytes[body_start..stream_kw];
                    stream_slice = Some(&bytes[data_start..data_end]);
                    if let Some(rel_eo) = find_subslice(&bytes[data_start + rel_es..], b"endobj") {
                        body_end = data_start + rel_es + rel_eo;
                    }
                }
            }
        }

        objects.insert(
            (obj_num, gen_num),
            PdfIndirectObj {
                dict: dict_slice,
                stream: stream_slice,
            },
        );
        i = body_end + 6;
    }
    Ok(objects)
}

fn parse_pdf_refs(slice: &[u8]) -> Vec<(u32, u16)> {
    let text = String::from_utf8_lossy(slice);
    let tokens: Vec<&str> = text
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, '[' | ']' | '<' | '>' | '/'))
        .filter(|s| !s.is_empty())
        .collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 2 < tokens.len() {
        if tokens[i + 2] == "R"
            && let (Ok(n), Ok(g)) = (tokens[i].parse::<u32>(), tokens[i + 1].parse::<u16>())
        {
            out.push((n, g));
            i += 3;
            continue;
        }
        i += 1;
    }
    out
}

fn find_dict_value_slice<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0usize;
    while i + key.len() <= dict.len() {
        let rel = find_subslice(&dict[i..], key)?;
        let pos = i + rel;
        let after = dict.get(pos + key.len()).copied();
        if !after.is_none_or(is_pdf_delim_or_ws) {
            i = pos + key.len();
            continue;
        }
        let mut start = pos + key.len();
        while start < dict.len() && dict[start].is_ascii_whitespace() {
            start += 1;
        }
        if dict.get(start) == Some(&b'[') {
            let mut end = start + 1;
            while end < dict.len() && dict[end] != b']' {
                end += 1;
            }
            return Some(&dict[start..=(end.min(dict.len().saturating_sub(1)))]);
        }
        if dict[start..].starts_with(b"<<") {
            let mut end = start + 2;
            let mut depth = 1usize;
            while end + 1 < dict.len() && depth > 0 {
                if &dict[end..end + 2] == b"<<" {
                    depth += 1;
                    end += 2;
                } else if &dict[end..end + 2] == b">>" {
                    depth -= 1;
                    end += 2;
                } else {
                    end += 1;
                }
            }
            return Some(&dict[start..end.min(dict.len())]);
        }
        if dict.get(start) == Some(&b'/') {
            let mut end = start + 1;
            while end < dict.len()
                && !dict[end].is_ascii_whitespace()
                && !matches!(dict[end], b'/' | b'>' | b']' | b'<' | b'[' | b'(' | b')')
            {
                end += 1;
            }
            return Some(&dict[start..end]);
        }
        let mut end = start;
        while end < dict.len() && !matches!(dict[end], b'/' | b'>' | b']' | b'<') {
            end += 1;
        }
        return Some(&dict[start..end]);
    }
    None
}

fn parse_mediabox(dict: &[u8]) -> [f64; 4] {
    if let Some(slice) = find_dict_value_slice(dict, b"/MediaBox") {
        let s = String::from_utf8_lossy(slice);
        let nums: Vec<f64> = s
            .trim_matches(|c| matches!(c, '[' | ']' | ' '))
            .split_whitespace()
            .filter_map(|t| t.parse::<f64>().ok())
            .collect();
        if nums.len() == 4 {
            return [nums[0], nums[1], nums[2], nums[3]];
        }
    }
    [0.0, 0.0, 612.0, 792.0]
}

fn decode_pdf_stream(obj: &PdfIndirectObj<'_>, total_decoded: &mut usize) -> UtResult<Vec<u8>> {
    let Some(raw) = obj.stream else {
        return Ok(Vec::new());
    };
    let is_flate = find_dict_value_slice(obj.dict, b"/Filter")
        .is_some_and(|v| contains_pdf_name(v, b"/FlateDecode"));
    let decoded = if is_flate {
        let mut decoder = ZlibDecoder::new(raw);
        let mut out = Vec::new();
        decoder
            .by_ref()
            .take((MAX_STREAM_DECODED_BYTES + 1) as u64)
            .read_to_end(&mut out)
            .map_err(|_| UtError::UnsupportedInput {
                code: "PDF_BAD_STREAM".into(),
                message: "Could not inflate compressed PDF content stream.".into(),
            })?;
        if out.len() > MAX_STREAM_DECODED_BYTES {
            return Err(UtError::SecurityRefusal {
                code: "PDF_DECOMPRESSION_BOMB".into(),
                message: format!(
                    "Compressed PDF stream exceeded {MAX_STREAM_DECODED_BYTES}-byte limit."
                ),
            });
        }
        out
    } else {
        if raw.len() > MAX_STREAM_DECODED_BYTES {
            return Err(UtError::SecurityRefusal {
                code: "PDF_STREAM_TOO_LARGE".into(),
                message: "Uncompressed PDF content stream exceeded safety limit.".into(),
            });
        }
        raw.to_vec()
    };
    *total_decoded = total_decoded.saturating_add(decoded.len());
    if *total_decoded > MAX_CUMULATIVE_DECODED_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "PDF_DECOMPRESSION_BOMB".into(),
            message: "Cumulative decoded PDF stream bytes exceeded safety limit.".into(),
        });
    }
    Ok(decoded)
}

#[derive(Debug, Clone)]
enum ContentToken {
    Word(String),
    LiteralStr(String),
    HexBytes(Vec<u8>),
    Array(Vec<ContentToken>),
}

#[derive(Debug, Clone, Default)]
struct PdfToUnicodeMap {
    map: BTreeMap<Vec<u8>, String>,
}

fn decode_pdf_bytes_to_string(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 4 {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    bytes.iter().map(|&b| b as char).collect()
}

fn decode_utf16be_hex_bytes(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn decode_hex_nibbles(raw_ascii: &[u8]) -> Vec<u8> {
    let mut nibbles = Vec::new();
    for &b in raw_ascii {
        if b.is_ascii_hexdigit() {
            let val = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => 0,
            };
            nibbles.push(val);
        }
    }
    if !nibbles.len().is_multiple_of(2) {
        nibbles.push(0);
    }
    nibbles
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| (c[0] << 4) | c[1])
        .collect()
}

fn parse_tounicode_cmap(bytes: &[u8]) -> PdfToUnicodeMap {
    #[derive(Debug, Clone)]
    enum CmapTok {
        Hex(Vec<u8>),
        Word(String),
        LBracket,
        RBracket,
    }

    let mut toks = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < bytes.len() && !matches!(bytes[i], b'\n' | b'\r') {
                i += 1;
            }
            continue;
        }
        if b == b'[' {
            toks.push(CmapTok::LBracket);
            i += 1;
            continue;
        }
        if b == b']' {
            toks.push(CmapTok::RBracket);
            i += 1;
            continue;
        }
        if b == b'<' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'>' {
                i += 1;
            }
            toks.push(CmapTok::Hex(decode_hex_nibbles(&bytes[start..i])));
            if i < bytes.len() && bytes[i] == b'>' {
                i += 1;
            }
            continue;
        }
        let start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'<' | b'>' | b'[' | b']')
        {
            i += 1;
        }
        toks.push(CmapTok::Word(
            String::from_utf8_lossy(&bytes[start..i]).into_owned(),
        ));
    }

    let mut map = BTreeMap::new();
    let mut idx = 0usize;
    let mut mode = 0u8; // 0 = none, 1 = bfchar, 2 = bfrange
    while idx < toks.len() && map.len() < MAX_CMAP_ENTRIES {
        match &toks[idx] {
            CmapTok::Word(w) if w == "beginbfchar" => {
                mode = 1;
                idx += 1;
            }
            CmapTok::Word(w) if w == "beginbfrange" => {
                mode = 2;
                idx += 1;
            }
            CmapTok::Word(w) if w == "endbfchar" || w == "endbfrange" => {
                mode = 0;
                idx += 1;
            }
            CmapTok::Hex(src) if mode == 1 => {
                if let Some(CmapTok::Hex(dst)) = toks.get(idx + 1) {
                    if (1..=2).contains(&src.len()) && !dst.is_empty() {
                        map.insert(src.clone(), decode_utf16be_hex_bytes(dst));
                    }
                    idx += 2;
                } else {
                    idx += 1;
                }
            }
            CmapTok::Hex(lo_b) if mode == 2 => {
                let Some(CmapTok::Hex(hi_b)) = toks.get(idx + 1) else {
                    idx += 1;
                    continue;
                };
                if lo_b.len() != hi_b.len() || !(1..=2).contains(&lo_b.len()) {
                    idx += 2;
                    continue;
                }
                let lo = if lo_b.len() == 2 {
                    u16::from_be_bytes([lo_b[0], lo_b[1]])
                } else {
                    lo_b[0] as u16
                };
                let hi = if hi_b.len() == 2 {
                    u16::from_be_bytes([hi_b[0], hi_b[1]])
                } else {
                    hi_b[0] as u16
                };
                let count = hi.saturating_sub(lo).min(255);
                match toks.get(idx + 2) {
                    Some(CmapTok::Hex(dst_start)) if lo <= hi => {
                        let units: Vec<u16> = dst_start
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_be_bytes([c[0], c[1]]))
                            .collect();
                        for offset in 0..=count {
                            if map.len() >= MAX_CMAP_ENTRIES {
                                break;
                            }
                            let code = lo + offset;
                            let key = if lo_b.len() == 2 {
                                code.to_be_bytes().to_vec()
                            } else {
                                vec![code as u8]
                            };
                            let text = if units.is_empty() {
                                dst_start
                                    .first()
                                    .map(|&b| ((b as u16 + offset) as u8) as char)
                                    .into_iter()
                                    .collect()
                            } else {
                                let mut cur = units.clone();
                                if let Some(last) = cur.last_mut() {
                                    *last = last.wrapping_add(offset);
                                }
                                String::from_utf16_lossy(&cur)
                            };
                            map.insert(key, text);
                        }
                        idx += 3;
                    }
                    Some(CmapTok::LBracket) if lo <= hi => {
                        let mut cur_idx = idx + 3;
                        let mut offset = 0u16;
                        while let Some(t) = toks.get(cur_idx) {
                            match t {
                                CmapTok::RBracket => {
                                    cur_idx += 1;
                                    break;
                                }
                                CmapTok::Hex(dst)
                                    if offset <= count && map.len() < MAX_CMAP_ENTRIES =>
                                {
                                    let code = lo + offset;
                                    let key = if lo_b.len() == 2 {
                                        code.to_be_bytes().to_vec()
                                    } else {
                                        vec![code as u8]
                                    };
                                    map.insert(key, decode_utf16be_hex_bytes(dst));
                                    offset += 1;
                                    cur_idx += 1;
                                }
                                _ => {
                                    cur_idx += 1;
                                }
                            }
                        }
                        idx = cur_idx;
                    }
                    _ => {
                        idx += 2;
                    }
                }
            }
            _ => idx += 1,
        }
    }
    PdfToUnicodeMap { map }
}

fn decode_hex_bytes_with_cmap(raw: &[u8], cmap: Option<&PdfToUnicodeMap>) -> String {
    let Some(cmap) = cmap.filter(|c| !c.map.is_empty()) else {
        return decode_pdf_bytes_to_string(raw);
    };
    let mut out = String::new();
    let mut pos = 0usize;
    while pos < raw.len() {
        if pos + 2 <= raw.len()
            && let Some(s) = cmap.map.get(&raw[pos..pos + 2])
        {
            out.push_str(s);
            pos += 2;
            continue;
        }
        if let Some(s) = cmap.map.get(&raw[pos..pos + 1]) {
            out.push_str(s);
            pos += 1;
            continue;
        }
        out.push(raw[pos] as char);
        pos += 1;
    }
    out
}

fn parse_literal_string(data: &[u8], i: &mut usize) -> String {
    *i += 1; // skip '('
    let mut depth = 1usize;
    let mut out = Vec::new();
    while *i < data.len() && depth > 0 {
        let b = data[*i];
        *i += 1;
        match b {
            b'\\' if *i < data.len() => {
                let esc = data[*i];
                *i += 1;
                match esc {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0C),
                    b'(' => out.push(b'('),
                    b')' => out.push(b')'),
                    b'\\' => out.push(b'\\'),
                    b'\r' => {
                        if data.get(*i) == Some(&b'\n') {
                            *i += 1;
                        }
                    }
                    b'\n' => {}
                    b'0'..=b'7' => {
                        let mut oct = (esc - b'0') as u16;
                        for _ in 0..2 {
                            if let Some(&d) = data.get(*i)
                                && (b'0'..=b'7').contains(&d)
                            {
                                oct = oct * 8 + (d - b'0') as u16;
                                *i += 1;
                            } else {
                                break;
                            }
                        }
                        out.push((oct & 0xFF) as u8);
                    }
                    other => out.push(other),
                }
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
            }
            b')' => {
                depth -= 1;
                if depth > 0 {
                    out.push(b')');
                }
            }
            other => out.push(other),
        }
    }
    decode_pdf_bytes_to_string(&out)
}

fn parse_hex_bytes(data: &[u8], i: &mut usize) -> Vec<u8> {
    *i += 1; // skip '<'
    let start = *i;
    while *i < data.len() && data[*i] != b'>' {
        *i += 1;
    }
    let slice = &data[start..*i];
    if *i < data.len() && data[*i] == b'>' {
        *i += 1;
    }
    decode_hex_nibbles(slice)
}

fn tokenize_content_stream(data: &[u8]) -> Vec<ContentToken> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < data.len() {
        let b = data[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < data.len() && !matches!(data[i], b'\n' | b'\r') {
                i += 1;
            }
            continue;
        }
        if b == b'(' {
            out.push(ContentToken::LiteralStr(parse_literal_string(data, &mut i)));
            continue;
        }
        if b == b'<' {
            if data.get(i + 1) == Some(&b'<') {
                i += 2;
                let mut depth = 1usize;
                while i + 1 < data.len() && depth > 0 {
                    if data[i] == b'<' && data[i + 1] == b'<' {
                        depth += 1;
                        i += 2;
                    } else if data[i] == b'>' && data[i + 1] == b'>' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            } else {
                out.push(ContentToken::HexBytes(parse_hex_bytes(data, &mut i)));
            }
            continue;
        }
        if b == b'[' {
            i += 1;
            let mut items = Vec::new();
            while i < data.len() {
                if data[i].is_ascii_whitespace() {
                    i += 1;
                    continue;
                }
                if data[i] == b']' {
                    i += 1;
                    break;
                }
                if data[i] == b'(' {
                    items.push(ContentToken::LiteralStr(parse_literal_string(data, &mut i)));
                } else if data[i] == b'<' {
                    items.push(ContentToken::HexBytes(parse_hex_bytes(data, &mut i)));
                } else {
                    let start = i;
                    while i < data.len()
                        && !data[i].is_ascii_whitespace()
                        && !matches!(data[i], b']' | b'(' | b'<')
                    {
                        i += 1;
                    }
                    items.push(ContentToken::Word(
                        String::from_utf8_lossy(&data[start..i]).into_owned(),
                    ));
                }
            }
            out.push(ContentToken::Array(items));
            continue;
        }
        if b == b'/' {
            let start = i;
            i += 1;
            while i < data.len() && !is_pdf_delim_or_ws(data[i]) {
                i += 1;
            }
            out.push(ContentToken::Word(
                String::from_utf8_lossy(&data[start..i]).into_owned(),
            ));
            continue;
        }
        let start = i;
        while i < data.len() && !is_pdf_delim_or_ws(data[i]) {
            i += 1;
        }
        if start == i {
            i += 1;
        } else {
            out.push(ContentToken::Word(
                String::from_utf8_lossy(&data[start..i]).into_owned(),
            ));
        }
    }
    out
}

#[derive(Debug, Clone)]
struct RawPdfRun {
    x: f64,
    y: f64,
    font_size: f64,
    text: String,
}

fn as_num(tok: &ContentToken) -> Option<f64> {
    match tok {
        ContentToken::Word(w) => w.parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn multiply_ctm(m: &[f64; 6], cur: &[f64; 6]) -> [f64; 6] {
    [
        m[0] * cur[0] + m[1] * cur[2],
        m[0] * cur[1] + m[1] * cur[3],
        m[2] * cur[0] + m[3] * cur[2],
        m[2] * cur[1] + m[3] * cur[3],
        m[4] * cur[0] + m[5] * cur[2] + cur[4],
        m[4] * cur[1] + m[5] * cur[3] + cur[5],
    ]
}

fn parse_form_matrix(dict: &[u8]) -> [f64; 6] {
    if let Some(slice) = find_dict_value_slice(dict, b"/Matrix") {
        let s = String::from_utf8_lossy(slice);
        let nums: Vec<f64> = s
            .trim_matches(|c| matches!(c, '[' | ']' | ' '))
            .split_whitespace()
            .filter_map(|t| t.parse::<f64>().ok().filter(|v| v.is_finite()))
            .collect();
        if nums.len() == 6 {
            return [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]];
        }
    }
    IDENTITY_CTM
}

#[allow(clippy::too_many_arguments)]
fn extract_runs_from_stream_with_forms(
    stream: &[u8],
    initial_ctm: [f64; 6],
    font_cmaps: &BTreeMap<String, PdfToUnicodeMap>,
    xobjects: &BTreeMap<String, (u32, u16)>,
    objects: &BTreeMap<(u32, u16), PdfIndirectObj<'_>>,
    total_decoded: &mut usize,
    depth: usize,
    active_forms: &mut HashSet<(u32, u16)>,
) -> UtResult<Vec<RawPdfRun>> {
    let tokens = tokenize_content_stream(stream);
    let mut runs = Vec::new();
    let mut ops: Vec<ContentToken> = Vec::new();

    let mut in_text = false;
    let mut ctm_stack: Vec<[f64; 6]> = vec![initial_ctm];
    let mut tm = IDENTITY_CTM;
    let mut tlm = tm;
    let mut leading = 0.0f64;
    let mut font_size = 12.0f64;
    let mut current_font: Option<String> = None;

    let current_xy = |ctm: &[f64; 6], tm: &[f64; 6]| -> (f64, f64) {
        let x = tm[4] * ctm[0] + tm[5] * ctm[2] + ctm[4];
        let y = tm[4] * ctm[1] + tm[5] * ctm[3] + ctm[5];
        (x, y)
    };

    for tok in tokens {
        let op_name = match &tok {
            ContentToken::Word(w)
                if !w.starts_with('/')
                    && w.parse::<f64>().is_err()
                    && w != "true"
                    && w != "false" =>
            {
                Some(w.as_str())
            }
            _ => None,
        };
        let Some(op) = op_name else {
            ops.push(tok);
            if ops.len() > 64 {
                ops.drain(0..ops.len() - 64);
            }
            continue;
        };

        match op {
            "q" => {
                let top = *ctm_stack.last().unwrap_or(&IDENTITY_CTM);
                ctm_stack.push(top);
            }
            "Q" => {
                if ctm_stack.len() > 1 {
                    ctm_stack.pop();
                }
            }
            "cm" if ops.len() >= 6 => {
                let n = ops.len();
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    as_num(&ops[n - 6]),
                    as_num(&ops[n - 5]),
                    as_num(&ops[n - 4]),
                    as_num(&ops[n - 3]),
                    as_num(&ops[n - 2]),
                    as_num(&ops[n - 1]),
                ) && let Some(cur) = ctm_stack.last_mut()
                {
                    *cur = multiply_ctm(&[a, b, c, d, e, f], cur);
                }
            }
            "Do" if !ops.is_empty() && depth < MAX_FORM_XOBJECT_DEPTH => {
                if let Some(ContentToken::Word(xname)) = ops.last()
                    && let Some(&x_ref) = xobjects.get(xname)
                    && let Some(xobj) = objects.get(&x_ref)
                    && find_dict_value_slice(xobj.dict, b"/Subtype")
                        .is_some_and(|s| contains_pdf_name(s, b"/Form"))
                    && xobj.stream.is_some()
                    && active_forms.insert(x_ref)
                {
                    let decoded = decode_pdf_stream(xobj, total_decoded)?;
                    let mut nested_cmaps = font_cmaps.clone();
                    nested_cmaps.extend(extract_page_font_cmaps(
                        xobj.dict,
                        objects,
                        total_decoded,
                    )?);
                    let mut nested_xobjs = xobjects.clone();
                    nested_xobjs.extend(extract_page_xobjects(xobj.dict, objects));
                    let form_matrix = parse_form_matrix(xobj.dict);
                    let cur_ctm = *ctm_stack.last().unwrap_or(&IDENTITY_CTM);
                    let next_ctm = multiply_ctm(&form_matrix, &cur_ctm);
                    let nested_runs = extract_runs_from_stream_with_forms(
                        &decoded,
                        next_ctm,
                        &nested_cmaps,
                        &nested_xobjs,
                        objects,
                        total_decoded,
                        depth + 1,
                        active_forms,
                    )?;
                    active_forms.remove(&x_ref);
                    runs.extend(nested_runs);
                }
            }
            "BT" => {
                in_text = true;
                tm = IDENTITY_CTM;
                tlm = tm;
            }
            "ET" => {
                in_text = false;
            }
            "Tf" if ops.len() >= 2 => {
                if let ContentToken::Word(fname) = &ops[ops.len() - 2]
                    && fname.starts_with('/')
                {
                    current_font = Some(fname.clone());
                }
                if let Some(sz) = as_num(&ops[ops.len() - 1])
                    && sz > 0.5
                {
                    font_size = sz.abs();
                }
            }
            "TL" if !ops.is_empty() => {
                if let Some(tl) = as_num(&ops[ops.len() - 1]) {
                    leading = tl;
                }
            }
            "Tm" if in_text && ops.len() >= 6 => {
                let n = ops.len();
                if let (Some(a), Some(b), Some(c), Some(d), Some(e), Some(f)) = (
                    as_num(&ops[n - 6]),
                    as_num(&ops[n - 5]),
                    as_num(&ops[n - 4]),
                    as_num(&ops[n - 3]),
                    as_num(&ops[n - 2]),
                    as_num(&ops[n - 1]),
                ) {
                    tm = [a, b, c, d, e, f];
                    tlm = tm;
                }
            }
            "Td" | "TD" if in_text && ops.len() >= 2 => {
                let n = ops.len();
                if let (Some(tx), Some(ty)) = (as_num(&ops[n - 2]), as_num(&ops[n - 1])) {
                    if op == "TD" {
                        leading = -ty;
                    }
                    tlm[4] += tx * tlm[0] + ty * tlm[2];
                    tlm[5] += tx * tlm[1] + ty * tlm[3];
                    tm = tlm;
                }
            }
            "T*" if in_text => {
                tlm[4] += -leading * tlm[2];
                tlm[5] += -leading * tlm[3];
                tm = tlm;
            }
            "Tj" | "'" | "\"" if in_text && !ops.is_empty() => {
                if op == "'" || op == "\"" {
                    tlm[4] += -leading * tlm[2];
                    tlm[5] += -leading * tlm[3];
                    tm = tlm;
                }
                let active_cmap = current_font.as_deref().and_then(|f| font_cmaps.get(f));
                let text = match ops.last() {
                    Some(ContentToken::LiteralStr(s)) => s.clone(),
                    Some(ContentToken::HexBytes(raw)) => {
                        decode_hex_bytes_with_cmap(raw, active_cmap)
                    }
                    _ => String::new(),
                };
                if !text.trim().is_empty() {
                    let ctm = ctm_stack.last().unwrap_or(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                    let (x, y) = current_xy(ctm, &tm);
                    let eff_fs = (font_size * (tm[0].hypot(tm[1])).max(0.5)).max(1.0);
                    runs.push(RawPdfRun {
                        x,
                        y,
                        font_size: eff_fs,
                        text,
                    });
                }
            }
            "TJ" if in_text && !ops.is_empty() => {
                if let Some(ContentToken::Array(items)) = ops.last() {
                    let active_cmap = current_font.as_deref().and_then(|f| font_cmaps.get(f));
                    let mut buf = String::new();
                    for item in items {
                        match item {
                            ContentToken::LiteralStr(s) => {
                                buf.push_str(s);
                            }
                            ContentToken::HexBytes(raw) => {
                                buf.push_str(&decode_hex_bytes_with_cmap(raw, active_cmap));
                            }
                            ContentToken::Word(w) => {
                                // Large negative kerning offsets encode visual word spaces in PDFs.
                                if let Ok(kern) = w.parse::<f64>()
                                    && kern < -120.0
                                    && !buf.ends_with(' ')
                                    && !buf.is_empty()
                                {
                                    buf.push(' ');
                                }
                            }
                            ContentToken::Array(_) => {}
                        }
                    }
                    if !buf.trim().is_empty() {
                        let ctm = ctm_stack.last().unwrap_or(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
                        let (x, y) = current_xy(ctm, &tm);
                        let eff_fs = (font_size * (tm[0].hypot(tm[1])).max(0.5)).max(1.0);
                        runs.push(RawPdfRun {
                            x,
                            y,
                            font_size: eff_fs,
                            text: buf,
                        });
                    }
                }
            }
            _ => {}
        }
        ops.clear();
    }
    Ok(runs)
}

fn append_wrapped_line(dest: &mut String, next_line: &str) {
    if dest.ends_with('-') {
        let without_hyphen = &dest[..dest.len() - 1];
        let trailing_word_len = without_hyphen
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        let next_starts_ascii_alpha = next_line
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic());
        if trailing_word_len >= 3 && next_starts_ascii_alpha {
            dest.pop();
            dest.push_str(next_line);
            return;
        }
    }
    if !dest.ends_with(' ') && !dest.is_empty() {
        dest.push(' ');
    }
    dest.push_str(next_line);
}

fn classify_pdf_span(text: &str, font_size: f64, median_fs: f64) -> (PdfSpanKind, bool) {
    let trimmed = text.trim();
    let math_ops = trimmed
        .chars()
        .filter(|c| matches!(c, '=' | '∑' | '∫' | '√' | '≤' | '≥' | '±' | '÷' | '×' | '^'))
        .count();
    let has_tex = trimmed.contains("\\frac")
        || trimmed.contains("\\sum")
        || trimmed.contains("\\alpha")
        || trimmed.contains("_{");
    let has_code_or_url = trimmed.starts_with("https://")
        || trimmed.starts_with("http://")
        || trimmed.contains("```")
        || (trimmed.split_whitespace().count() == 1
            && (trimmed.starts_with("--") || trimmed.contains('_')));
    if math_ops >= 1 || has_tex || has_code_or_url {
        return (PdfSpanKind::MathOrCode, true);
    }
    if median_fs > 0.0 && font_size >= median_fs * 1.32 && trimmed.chars().count() <= 120 {
        return (PdfSpanKind::Heading, false);
    }
    (PdfSpanKind::Prose, false)
}

fn merge_and_order_page_runs(
    page_num: usize,
    media_box: [f64; 4],
    mut runs: Vec<RawPdfRun>,
) -> Vec<PdfTextSpan> {
    if runs.is_empty() {
        return Vec::new();
    }
    let page_x0 = media_box[0];
    let page_w = (media_box[2] - media_box[0]).abs().max(100.0);
    let mid_x = page_x0 + page_w * 0.5;

    // Sort top-to-bottom first, then left-to-right to merge horizontally adjacent glyphs on one line.
    runs.sort_by(|a, b| b.y.total_cmp(&a.y).then_with(|| a.x.total_cmp(&b.x)));

    let mut merged: Vec<RawPdfRun> = Vec::new();
    for run in runs {
        let cleaned = run.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            continue;
        }
        if let Some(prev) = merged.last_mut()
            && (prev.y - run.y).abs() <= prev.font_size.max(run.font_size) * 0.45
            && (run.x - prev.x).abs() <= page_w * 0.42
        {
            // Keep two distinct columns unmerged across the horizontal gutter.
            let same_side =
                (prev.x < mid_x && run.x < mid_x) || (prev.x >= mid_x && run.x >= mid_x);
            let close_line = (run.x - prev.x).abs() <= prev.font_size * 18.0;
            if same_side || close_line {
                if !prev.text.ends_with('-') {
                    prev.text.push(' ');
                }
                prev.text.push_str(&cleaned);
                prev.font_size = prev.font_size.max(run.font_size);
                continue;
            }
        }
        merged.push(RawPdfRun {
            x: run.x,
            y: run.y,
            font_size: run.font_size,
            text: cleaned,
        });
    }

    // Detect clean two-column layout when spans populate both sides and stay within column halves.
    let left_count = merged
        .iter()
        .filter(|r| r.x < mid_x - page_w * 0.04)
        .count();
    let right_count = merged
        .iter()
        .filter(|r| r.x >= mid_x + page_w * 0.02)
        .count();
    let two_col = left_count >= 2 && right_count >= 2;

    let mut sizes: Vec<f64> = merged.iter().map(|r| r.font_size).collect();
    sizes.sort_by(f64::total_cmp);
    let median_fs = sizes.get(sizes.len() / 2).copied().unwrap_or(12.0);

    let mut with_col: Vec<(usize, RawPdfRun)> = merged
        .into_iter()
        .map(|r| {
            let col = usize::from(two_col && r.x >= mid_x + page_w * 0.02);
            (col, r)
        })
        .collect();
    with_col.sort_by(|(ca, a), (cb, b)| {
        ca.cmp(cb)
            .then_with(|| b.y.total_cmp(&a.y))
            .then_with(|| a.x.total_cmp(&b.x))
    });

    struct ClassifiedLine {
        col: usize,
        x: f64,
        first_y: f64,
        last_y: f64,
        font_size: f64,
        kind: PdfSpanKind,
        protected: bool,
        text: String,
    }

    let mut paragraphs: Vec<ClassifiedLine> = Vec::with_capacity(with_col.len());
    for (col, r) in with_col {
        let (kind, protected) = classify_pdf_span(&r.text, r.font_size, median_fs);
        if let Some(prev) = paragraphs.last_mut()
            && prev.col == col
            && !prev.protected
            && !protected
            && prev.kind == PdfSpanKind::Prose
            && kind == PdfSpanKind::Prose
            && (prev.font_size - r.font_size).abs() <= prev.font_size.max(r.font_size) * 0.10
            && (prev.x - r.x).abs() <= 18.0
        {
            let fs = prev.font_size.max(r.font_size);
            let dy = prev.last_y - r.y;
            if dy >= fs * 0.3 && dy <= fs * 1.65 {
                append_wrapped_line(&mut prev.text, &r.text);
                prev.last_y = r.y;
                prev.font_size = fs;
                continue;
            }
        }
        paragraphs.push(ClassifiedLine {
            col,
            x: r.x,
            first_y: r.y,
            last_y: r.y,
            font_size: r.font_size,
            kind,
            protected,
            text: r.text,
        });
    }

    paragraphs
        .into_iter()
        .enumerate()
        .map(|(order, p)| {
            let approx_w = (p.text.chars().count() as f64 * p.font_size * 0.52)
                .clamp(p.font_size, page_w * 0.9);
            let span_height = (p.first_y - p.last_y).max(0.0) + p.font_size * 1.2;
            PdfTextSpan {
                span_id: format!("p{page_num}-s{:04}", order + 1),
                page: page_num,
                reading_order: order,
                column: p.col,
                bbox: PdfBBox {
                    x: (p.x * 100.0).round() / 100.0,
                    y: (p.first_y * 100.0).round() / 100.0,
                    width: (approx_w * 100.0).round() / 100.0,
                    height: (span_height * 100.0).round() / 100.0,
                },
                font_size: (p.font_size * 100.0).round() / 100.0,
                kind: p.kind,
                text: p.text,
                protected: p.protected,
            }
        })
        .collect()
}

fn resolve_dict_slice<'a>(
    dict: &'a [u8],
    key: &[u8],
    objects: &'a BTreeMap<(u32, u16), PdfIndirectObj<'a>>,
) -> Option<&'a [u8]> {
    let val = find_dict_value_slice(dict, key)?;
    if !val.starts_with(b"<<") && !val.starts_with(b"[") {
        let refs = parse_pdf_refs(val);
        if let [r] = refs.as_slice() {
            return objects.get(r).map(|o| o.dict);
        }
    }
    Some(val)
}

fn parse_resource_ref_entries(sub_dict: &[u8], limit: usize) -> Vec<(String, (u32, u16))> {
    let text = String::from_utf8_lossy(sub_dict);
    let tokens: Vec<String> = text
        .replace("<<", " ")
        .replace(">>", " ")
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let mut entries = Vec::new();
    let mut idx = 0usize;
    while idx + 3 < tokens.len() && entries.len() < limit {
        if tokens[idx].starts_with('/')
            && tokens[idx + 3] == "R"
            && let (Ok(n), Ok(g)) = (
                tokens[idx + 1].parse::<u32>(),
                tokens[idx + 2].parse::<u16>(),
            )
        {
            entries.push((tokens[idx].clone(), (n, g)));
            idx += 4;
            continue;
        }
        idx += 1;
    }
    entries
}

fn extract_page_xobjects(
    dict: &[u8],
    objects: &BTreeMap<(u32, u16), PdfIndirectObj<'_>>,
) -> BTreeMap<String, (u32, u16)> {
    let mut out = BTreeMap::new();
    let Some(res_dict) = resolve_dict_slice(dict, b"/Resources", objects) else {
        return out;
    };
    let Some(xobj_dict) = resolve_dict_slice(res_dict, b"/XObject", objects) else {
        return out;
    };
    for (name, target) in parse_resource_ref_entries(xobj_dict, MAX_PAGE_FONTS) {
        out.insert(name, target);
    }
    out
}

fn extract_page_font_cmaps(
    page_dict: &[u8],
    objects: &BTreeMap<(u32, u16), PdfIndirectObj<'_>>,
    total_decoded: &mut usize,
) -> UtResult<BTreeMap<String, PdfToUnicodeMap>> {
    let mut cmaps = BTreeMap::new();
    let mut visited_cmaps: BTreeMap<(u32, u16), PdfToUnicodeMap> = BTreeMap::new();
    let Some(res_dict) = resolve_dict_slice(page_dict, b"/Resources", objects) else {
        return Ok(cmaps);
    };
    let Some(font_dict) = resolve_dict_slice(res_dict, b"/Font", objects) else {
        return Ok(cmaps);
    };
    for (fname, font_ref) in parse_resource_ref_entries(font_dict, MAX_PAGE_FONTS) {
        if let Some(font_obj) = objects.get(&font_ref)
            && let Some(tu_slice) = find_dict_value_slice(font_obj.dict, b"/ToUnicode")
            && let Some(&tu_ref) = parse_pdf_refs(tu_slice).first()
            && let Some(tu_obj) = objects.get(&tu_ref)
            && tu_obj.stream.is_some()
        {
            let parsed = if let Some(cached) = visited_cmaps.get(&tu_ref) {
                cached.clone()
            } else {
                let decoded = decode_pdf_stream(tu_obj, total_decoded)?;
                let m = parse_tounicode_cmap(&decoded);
                visited_cmaps.insert(tu_ref, m.clone());
                m
            };
            cmaps.insert(fname, parsed);
        }
    }
    Ok(cmaps)
}

/// Extract coordinate-anchored selectable text spans, multi-column reading order,
/// math/code protections, `/ToUnicode` CMap font text, and explicit scanned/OCR flags
/// from a local PDF buffer.
pub fn extract_pdf_ir(bytes: &[u8]) -> UtResult<PdfDocumentIr> {
    if bytes.len() > MAX_PDF_EXTRACT_BYTES {
        return Err(UtError::SecurityRefusal {
            code: "PDF_TOO_LARGE".into(),
            message: format!("PDF exceeded {MAX_PDF_EXTRACT_BYTES}-byte extraction cap."),
        });
    }
    let insp = inspect_pdf_bytes(bytes)?;
    if insp.encrypted {
        return Err(UtError::SecurityRefusal {
            code: "WriteProtected".into(),
            message: "PDF is encrypted (/Encrypt) and cannot be extracted cleanly.".into(),
        });
    }

    let source_sha256 = sha256_bytes(bytes).0;
    let objects = parse_indirect_objects(bytes)?;
    let mut page_entries: Vec<((u32, u16), &PdfIndirectObj<'_>)> = Vec::new();
    for (&key, obj) in &objects {
        if contains_pdf_name(obj.dict, b"/Type")
            && contains_pdf_name(obj.dict, b"/Page")
            && !find_dict_value_slice(obj.dict, b"/Type").is_some_and(|v| {
                contains_pdf_name(v, b"/Pages") || contains_pdf_name(v, b"/PageLabel")
            })
        {
            page_entries.push((key, obj));
        }
    }

    let mut total_decoded = 0usize;
    let mut pages = Vec::new();
    let mut spans = Vec::new();
    let mut warnings = Vec::new();
    if insp.has_signatures {
        warnings.push(
            "PDF contains digital signature fields; untouched bytes remain preserved.".into(),
        );
    }

    if page_entries.is_empty() {
        // Fallback for synthetic single-stream PDFs lacking an indirect `/Type /Page` wrapper.
        let empty_cmaps = BTreeMap::new();
        let empty_xobjs = BTreeMap::new();
        let mut all_runs = Vec::new();
        for obj in objects.values() {
            if obj.stream.is_some() {
                let decoded = decode_pdf_stream(obj, &mut total_decoded)?;
                let mut active_forms = HashSet::new();
                all_runs.extend(extract_runs_from_stream_with_forms(
                    &decoded,
                    IDENTITY_CTM,
                    &empty_cmaps,
                    &empty_xobjs,
                    &objects,
                    &mut total_decoded,
                    0,
                    &mut active_forms,
                )?);
            }
        }
        let media = [0.0, 0.0, 612.0, 792.0];
        let page_spans = merge_and_order_page_runs(1, media, all_runs);
        let protected_spans = page_spans.iter().filter(|s| s.protected).count();
        let selectable_spans = page_spans.len();
        let requires_ocr = selectable_spans == 0 && insp.has_images;
        if requires_ocr {
            warnings.push("Page 1 has embedded images and no selectable text layer; requires local OCR/VLM tier.".into());
        }
        pages.push(PdfPageSummary {
            page: 1,
            width: 612.0,
            height: 792.0,
            selectable_spans,
            protected_spans,
            has_images: insp.has_images,
            requires_ocr,
        });
        spans.extend(page_spans);
    } else {
        for (idx, (_key, page_obj)) in page_entries.into_iter().enumerate() {
            let page_num = idx + 1;
            let media = parse_mediabox(page_obj.dict);
            let width = (media[2] - media[0]).abs();
            let height = (media[3] - media[1]).abs();

            let mut page_has_images = contains_pdf_name(page_obj.dict, b"/Image")
                || contains_pdf_name(page_obj.dict, b"/XObject");
            if let Some(res_slice) = find_dict_value_slice(page_obj.dict, b"/Resources") {
                for r in parse_pdf_refs(res_slice) {
                    if let Some(robj) = objects.get(&r)
                        && (contains_pdf_name(robj.dict, b"/Image")
                            || contains_pdf_name(robj.dict, b"/XObject"))
                    {
                        page_has_images = true;
                    }
                }
            }

            let font_cmaps = extract_page_font_cmaps(page_obj.dict, &objects, &mut total_decoded)?;
            let page_xobjects = extract_page_xobjects(page_obj.dict, &objects);
            let content_refs: Vec<(u32, u16)> = find_dict_value_slice(page_obj.dict, b"/Contents")
                .map(parse_pdf_refs)
                .unwrap_or_default();
            let mut visited = HashSet::new();
            let mut runs = Vec::new();
            for cref in content_refs {
                if !visited.insert(cref) {
                    continue;
                }
                if let Some(cobj) = objects.get(&cref) {
                    let decoded = decode_pdf_stream(cobj, &mut total_decoded)?;
                    let mut active_forms = HashSet::new();
                    runs.extend(extract_runs_from_stream_with_forms(
                        &decoded,
                        IDENTITY_CTM,
                        &font_cmaps,
                        &page_xobjects,
                        &objects,
                        &mut total_decoded,
                        0,
                        &mut active_forms,
                    )?);
                }
            }

            let page_spans = merge_and_order_page_runs(page_num, media, runs);
            if spans.len() + page_spans.len() > MAX_PDF_SPANS {
                return Err(UtError::SecurityRefusal {
                    code: "PDF_TOO_MANY_SPANS".into(),
                    message: format!("Extracted PDF spans exceeded {MAX_PDF_SPANS} safety limit."),
                });
            }
            let selectable_spans = page_spans.len();
            let protected_spans = page_spans.iter().filter(|s| s.protected).count();
            let requires_ocr = selectable_spans == 0 && page_has_images;
            if requires_ocr {
                warnings.push(format!(
                    "Page {page_num} contains image XObjects without selectable text; route through local OCR/VLM instead of PDF text extraction."
                ));
            }
            pages.push(PdfPageSummary {
                page: page_num,
                width,
                height,
                selectable_spans,
                protected_spans,
                has_images: page_has_images,
                requires_ocr,
            });
            spans.extend(page_spans);
        }
    }

    Ok(PdfDocumentIr {
        schema_version: SCHEMA_VERSION,
        source_sha256,
        pdf_version: insp.pdf_version,
        encrypted: insp.encrypted,
        has_signatures: insp.has_signatures,
        pages,
        spans,
        warnings,
    })
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// Render a self-contained, zero-script bilingual review overlay HTML from a `PdfDocumentIr`.
pub fn render_bilingual_overlay_html(
    ir: &PdfDocumentIr,
    translations: &BTreeMap<String, String>,
    source_lang: &str,
    target_lang: &str,
) -> String {
    render_bilingual_overlay_html_with_warnings(
        ir,
        translations,
        &BTreeMap::new(),
        source_lang,
        target_lang,
    )
}

/// Render a self-contained, zero-script bilingual review overlay HTML with per-span QA/repair
/// warnings, page navigation anchors, and print styling.
pub fn render_bilingual_overlay_html_with_warnings(
    ir: &PdfDocumentIr,
    translations: &BTreeMap<String, String>,
    span_warnings: &BTreeMap<String, Vec<String>>,
    source_lang: &str,
    target_lang: &str,
) -> String {
    let mut html = String::with_capacity(8192);
    html.push_str("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">");
    html.push_str("<title>Universal Translator PDF Bilingual Overlay</title>");
    html.push_str("<style>body{font-family:system-ui,sans-serif;max-width:1100px;margin:2rem auto;padding:0 1rem;color:#111;background:#fafafa}header{border-bottom:1px solid #d4d4d8;padding-bottom:1rem;margin-bottom:1.5rem}.nav{display:flex;flex-wrap:wrap;gap:.4rem;margin:.75rem 0 0}.nav a{display:inline-block;padding:.2rem .55rem;border:1px solid #d4d4d8;border-radius:4px;font-size:.82rem;color:#111;text-decoration:none;background:#f4f4f5}.warn{background:#fef3c7;border:1px solid #f59e0b;padding:.75rem 1rem;border-radius:6px;margin:.75rem 0}.span-warn{background:#fef3c7;border-left:3px solid #f59e0b;color:#78350f;padding:.25rem .5rem;margin-top:.35rem;font-size:.82rem;border-radius:3px}section{margin-bottom:2rem;background:#fff;border:1px solid #e4e4e7;border-radius:8px;padding:1rem}table{width:100%;border-collapse:collapse}th,td{text-align:left;vertical-align:top;padding:.5rem .75rem;border-top:1px solid #f4f4f5}.meta{font-family:monospace;font-size:.82rem;color:#52525b;white-space:nowrap}.badge{display:inline-block;padding:.1rem .4rem;border-radius:4px;font-size:.75rem;background:#e0f2fe;color:#0369a1}.prot{background:#f3e8ff;color:#6b21a8}@media print{body{background:#fff;max-width:none;margin:0}.nav{display:none}section{border-color:#d4d4d8;break-inside:avoid}}</style>");
    html.push_str("</head><body><header><h1>PDF Bilingual Review Overlay</h1>");
    html.push_str(&format!(
        "<p class=\"meta\">PDF {} &middot; {} &rarr; {} &middot; SHA-256 <code>{}</code> &middot; {} page(s), {} spans</p>",
        escape_html(&ir.pdf_version),
        escape_html(source_lang),
        escape_html(target_lang),
        escape_html(&ir.source_sha256),
        ir.pages.len(),
        ir.spans.len()
    ));
    if !ir.pages.is_empty() {
        html.push_str("<nav class=\"nav\" aria-label=\"Pages\">");
        for p in &ir.pages {
            html.push_str(&format!("<a href=\"#page-{}\">Page {}</a>", p.page, p.page));
        }
        html.push_str("</nav>");
    }
    for w in &ir.warnings {
        html.push_str(&format!("<div class=\"warn\">{}</div>", escape_html(w)));
    }
    html.push_str("</header>");

    for page in &ir.pages {
        html.push_str(&format!(
            "<section id=\"page-{}\"><h2>Page {} ({:.0}&times;{:.0})</h2>",
            page.page, page.page, page.width, page.height
        ));
        if page.requires_ocr {
            html.push_str("<div class=\"warn\">Scanned or image-only page: no selectable text extracted. Inspect rendered page image locally with a VLM/OCR pass.</div>");
        }
        let page_spans: Vec<&PdfTextSpan> =
            ir.spans.iter().filter(|s| s.page == page.page).collect();
        if page_spans.is_empty() {
            html.push_str("<p class=\"meta\">No selectable text spans on this page.</p></section>");
            continue;
        }
        html.push_str("<table><thead><tr><th>Span / Box</th><th>Source</th><th>Translation</th></tr></thead><tbody>");
        for span in page_spans {
            let kind_badge = match span.kind {
                PdfSpanKind::Heading => "<span class=\"badge\">HEADING</span>",
                PdfSpanKind::MathOrCode => "<span class=\"badge prot\">MATH/CODE PROTECTED</span>",
                PdfSpanKind::Prose => "<span class=\"badge\">PROSE</span>",
            };
            let tgt = if span.protected {
                span.text.as_str()
            } else {
                translations
                    .get(&span.span_id)
                    .map(String::as_str)
                    .unwrap_or(span.text.as_str())
            };
            html.push_str(&format!(
                "<tr><td class=\"meta\">{} {}<br>col {} ({:.1}, {:.1})</td><td>{}</td><td>{}",
                escape_html(&span.span_id),
                kind_badge,
                span.column,
                span.bbox.x,
                span.bbox.y,
                escape_html(&span.text),
                escape_html(tgt)
            ));
            if let Some(warns) = span_warnings.get(&span.span_id) {
                for w in warns {
                    html.push_str(&format!(
                        "<div class=\"span-warn\">{}</div>",
                        escape_html(w)
                    ));
                }
            }
            html.push_str("</td></tr>");
        }
        html.push_str("</tbody></table></section>");
    }
    html.push_str("</body></html>");
    html
}

/// Queueable visual OCR/VLM track slot emitted for scanned image-only PDF pages (`requires_ocr == true`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PdfOcrPageSlot {
    pub page: usize,
    pub width: f64,
    pub height: f64,
    pub selectable_spans: usize,
    pub has_images: bool,
    pub recommended_action: String,
    pub target_bbox: PdfBBox,
}

/// Non-destructive visual OCR queue manifest linking scanned PDF pages cleanly to local vision/OCR pipelines.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PdfOcrTrackManifest {
    pub schema_version: u32,
    pub source_sha256: String,
    pub total_pages: usize,
    pub ocr_required_pages: usize,
    pub slots: Vec<PdfOcrPageSlot>,
}

/// Build an OCR/VLM review manifest enumerating scanned/image-only pages flagged by `extract_pdf_ir`.
pub fn export_pdf_ocr_track_manifest(ir: &PdfDocumentIr) -> PdfOcrTrackManifest {
    let slots: Vec<PdfOcrPageSlot> = ir
        .pages
        .iter()
        .filter(|p| p.requires_ocr)
        .map(|p| PdfOcrPageSlot {
            page: p.page,
            width: p.width,
            height: p.height,
            selectable_spans: p.selectable_spans,
            has_images: p.has_images,
            recommended_action: "vision_ocr".into(),
            target_bbox: PdfBBox {
                x: 0.0,
                y: 0.0,
                width: p.width,
                height: p.height,
            },
        })
        .collect();
    PdfOcrTrackManifest {
        schema_version: SCHEMA_VERSION,
        source_sha256: ir.source_sha256.clone(),
        total_pages: ir.pages.len(),
        ocr_required_pages: slots.len(),
        slots,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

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

    #[test]
    fn extracts_multicolumn_flatedecode_math_and_scanned_pages_safely() {
        let stream1 = b"BT\n/F1 18 Tf\n1 0 0 1 72 720 Tm (Quarterly Budget Overview) Tj\n\
            /F1 11 Tf\n1 0 0 1 72 680 Tm (Left column intro.) Tj\n\
            1 0 0 1 340 680 Tm [(Right) -180 (column) -160 (details.)] TJ\n\
            1 0 0 1 72 620 Tm (E = mc^2) Tj\nET\n";
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(stream1).expect("compress");
        let compressed = enc.finish().expect("zlib");

        let mut pdf = Vec::new();
        pdf.extend_from_slice(
            b"%PDF-1.7\n1 0 obj << /Type /Pages /Count 2 /Kids [2 0 R 4 0 R] >> endobj\n",
        );
        pdf.extend_from_slice(
            b"2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >> endobj\n",
        );
        pdf.extend_from_slice(
            format!(
                "3 0 obj << /Filter /FlateDecode /Length {} >>\nstream\n",
                compressed.len()
            )
            .as_bytes(),
        );
        pdf.extend_from_slice(&compressed);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
        pdf.extend_from_slice(
            b"4 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Im0 5 0 R >> >> >> endobj\n",
        );
        pdf.extend_from_slice(b"5 0 obj << /Subtype /Image /Width 200 /Height 200 >> endobj\n");

        let ir = extract_pdf_ir(&pdf).expect("extract");
        assert_eq!(ir.pages.len(), 2);
        assert!(ir.pages[0].selectable_spans >= 4);
        assert_eq!(ir.pages[0].protected_spans, 1);
        assert!(ir.pages[1].requires_ocr);
        assert_eq!(ir.pages[1].selectable_spans, 0);

        // Two columns keep left column ahead of right column when rendered, with heading classified.
        assert_eq!(ir.spans[0].kind, PdfSpanKind::Heading);
        assert_eq!(ir.spans[0].text, "Quarterly Budget Overview");
        assert!(ir.spans.iter().any(|s| s.text == "Right column details."));
        let math = ir
            .spans
            .iter()
            .find(|s| s.kind == PdfSpanKind::MathOrCode)
            .expect("math");
        assert!(math.protected);

        // Bilingual overlay HTML escapes HTML/script injections and leaves protected math untouched.
        let mut xss_ir = ir.clone();
        xss_ir.spans[1].text = "<script>alert(1)</script> Left column".into();
        let mut trans = BTreeMap::new();
        trans.insert(
            xss_ir.spans[1].span_id.clone(),
            "Linke Spalte <img src=x>".into(),
        );
        trans.insert(math.span_id.clone(), "SHOULD NOT REPLACE MATH".into());
        let html = render_bilingual_overlay_html(&xss_ir, &trans, "en", "de");
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("SHOULD NOT REPLACE MATH"));
        assert!(html.contains("E = mc^2"));
    }

    #[test]
    fn refuses_encrypted_pdfs_and_flate_decompression_bombs() {
        let enc_pdf = b"%PDF-2.0\n1 0 obj << /Type /Page >> endobj\ntrailer << /Encrypt 5 0 R >>\n";
        assert!(extract_pdf_ir(enc_pdf).is_err());

        // > 4 MiB decompressed zeroes hits decompression-bomb bound cleanly.
        let huge = vec![b' '; MAX_STREAM_DECODED_BYTES + 4096];
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&huge).expect("compress");
        let bomb = enc.finish().expect("finish");
        let mut pdf = b"%PDF-1.7\n1 0 obj << /Type /Page /Contents 2 0 R >> endobj\n2 0 obj << /Filter /FlateDecode >>\nstream\n".to_vec();
        pdf.extend_from_slice(&bomb);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
        let err = extract_pdf_ir(&pdf).expect_err("refuse bomb");
        assert!(err.to_string().contains("limit"));
    }

    #[test]
    fn extracts_tounicode_cmap_german_and_japanese_and_builds_ocr_track_manifest() {
        let cmap = b"/CIDInit /ProcSet findresource begin\n\
            12 dict begin begincmap\n\
            1 beginbfchar\n<0001> <00DC>\nendbfchar\n\
            2 beginbfrange\n<0002> <0004> <6771>\n<0010> <0011> [<0062> <0063>]\nendbfrange\n\
            endcmap CMapName currentdict /CMap defineresource pop end end\n";
        let pdf = format!(
            "%PDF-1.7\n\
            1 0 obj << /Type /Pages /Count 2 /Kids [2 0 R 6 0 R] >> endobj\n\
            2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >> endobj\n\
            3 0 obj << /Type /Font /Subtype /Type0 /ToUnicode 4 0 R >> endobj\n\
            4 0 obj << /Length {} >>\nstream\n{}endstream\nendobj\n\
            5 0 obj << /Length 58 >>\nstream\nBT\n/F1 12 Tf\n1 0 0 1 72 700 Tm <00010010001100020003> Tj\nET\nendstream\nendobj\n\
            6 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /Im0 7 0 R >> >> >> endobj\n\
            7 0 obj << /Subtype /Image /Width 300 /Height 400 >> endobj\n",
            cmap.len(),
            std::str::from_utf8(cmap).expect("ascii")
        );
        let ir = extract_pdf_ir(pdf.as_bytes()).expect("extract cmap pdf");
        assert_eq!(ir.pages.len(), 2);
        assert_eq!(ir.spans[0].text, "Übc東杲");
        assert!(!ir.pages[0].requires_ocr);
        assert!(ir.pages[1].requires_ocr);

        let manifest = export_pdf_ocr_track_manifest(&ir);
        assert_eq!(manifest.total_pages, 2);
        assert_eq!(manifest.ocr_required_pages, 1);
        assert_eq!(manifest.slots.len(), 1);
        assert_eq!(manifest.slots[0].page, 2);
        assert_eq!(manifest.slots[0].recommended_action, "vision_ocr");
    }

    #[test]
    fn extracts_form_xobjects_with_cycle_guard_and_merges_wrapped_prose() {
        let pdf = b"%PDF-1.7\n\
            1 0 obj << /Type /Pages /Count 1 /Kids [2 0 R] >> endobj\n\
            2 0 obj << /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Fm0 3 0 R /FmSelf 4 0 R >> >> /Contents 5 0 R >> endobj\n\
            3 0 obj << /Subtype /Form /Matrix [1 0 0 1 72 600] /Length 48 >>\nstream\nBT\n/F1 11 Tf\n1 0 0 1 0 0 Tm (Embedded form text.) Tj\nET\nendstream\nendobj\n\
            4 0 obj << /Subtype /Form /Resources << /XObject << /FmSelf 4 0 R >> >> /Length 50 >>\nstream\n/FmSelf Do\nBT\n/F1 11 Tf\n1 0 0 1 72 560 Tm (Self loop safe.) Tj\nET\nendstream\nendobj\n\
            5 0 obj << /Length 168 >>\nstream\n\
            BT\n/F1 18 Tf\n1 0 0 1 72 740 Tm (Annual Report) Tj\n\
            /F1 11 Tf\n1 0 0 1 72 710 Tm (International standards make inter-) Tj\n\
            1 0 0 1 72 696 Tm (national cooperation fast.) Tj\n\
            ET\n/Fm0 Do\n/FmSelf Do\n\
            endstream\nendobj\n";

        let ir = extract_pdf_ir(pdf).expect("extract form pdf");
        assert_eq!(ir.pages.len(), 1);
        assert!(!ir.pages[0].requires_ocr);
        assert!(
            ir.spans
                .iter()
                .any(|s| s.text == "International standards make international cooperation fast."),
            "{:?}",
            ir.spans
        );
        assert!(
            ir.spans.iter().any(|s| s.text == "Embedded form text."),
            "{:?}",
            ir.spans
        );
        assert!(
            ir.spans.iter().any(|s| s.text == "Self loop safe."),
            "{:?}",
            ir.spans
        );
        assert_eq!(ir.spans[0].kind, PdfSpanKind::Heading);

        let mut trans = BTreeMap::new();
        trans.insert("p1-s0002".into(), "Translated line".into());
        let mut span_warnings = BTreeMap::new();
        span_warnings.insert(
            "p1-s0002".into(),
            vec!["[NumberMismatch] <script>alert(1)</script> dropped 2026".into()],
        );
        let html =
            render_bilingual_overlay_html_with_warnings(&ir, &trans, &span_warnings, "en", "de");
        assert!(html.contains("<nav class=\"nav\""), "{html}");
        assert!(html.contains("href=\"#page-1\""));
        assert!(html.contains("id=\"page-1\""));
        assert!(html.contains("@media print"));
        assert!(html.contains("<div class=\"span-warn\">[NumberMismatch] &lt;script&gt;alert(1)&lt;/script&gt; dropped 2026</div>"));
        assert!(!html.contains("<script>"));
    }
}
