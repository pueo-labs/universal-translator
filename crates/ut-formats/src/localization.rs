use std::collections::BTreeMap;

use serde_json::Value;
use ut_core::glossary::primary_lang;
use ut_core::{InlineToken, Segment, SegmentIr, UtError, UtResult};

/// Context and locator hints extracted from localization & document formats for checked translation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SegmentContext {
    pub locator_hint: String,
    pub translator_note: Option<String>,
    pub section_heading: Option<String>,
    pub next_source: Option<String>,
}

/// Outcome returned by a checked translation callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedTranslation {
    pub wire: String,
    pub accepted: bool,
    pub has_warnings: bool,
}

impl CheckedTranslation {
    pub fn plain(wire: impl Into<String>) -> Self {
        Self {
            wire: wire.into(),
            accepted: true,
            has_warnings: false,
        }
    }
}

/// Exact CLDR plural category list for target localization formats (PO, Android, ICU MF2, `.xcstrings`).
pub fn cldr_plural_categories(locale: &str) -> &'static [&'static str] {
    match primary_lang(locale).to_ascii_lowercase().as_str() {
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "tr" => &["other"],
        "ar" => &["zero", "one", "two", "few", "many", "other"],
        "pl" | "ru" | "uk" | "sr" | "hr" | "bs" => &["one", "few", "many"],
        "cs" | "sk" => &["one", "few", "other"],
        "cy" => &["zero", "one", "two", "few", "many", "other"],
        _ => &["one", "other"],
    }
}

/// Export bilingual segments to valid OASIS XLIFF 2.2 (`urn:oasis:names:tc:xliff:document:2.2`).
pub fn export_xliff_22(
    file_id: &str,
    src_lang: &str,
    tgt_lang: &str,
    pairs: &[(&Segment, Option<&SegmentIr>, &str)],
) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!(
        "<xliff xmlns=\"urn:oasis:names:tc:xliff:document:2.2\" version=\"2.2\" srcLang=\"{}\" trgLang=\"{}\">\n",
        esc_attr(src_lang),
        esc_attr(tgt_lang)
    ));
    out.push_str(&format!("  <file id=\"{}\">\n", esc_attr(file_id)));

    for (seg, maybe_tgt, state) in pairs {
        out.push_str(&format!("    <unit id=\"{}\">\n", esc_attr(&seg.id)));
        if !seg.ir.original_data.is_empty() {
            out.push_str("      <originalData>\n");
            for (k, v) in &seg.ir.original_data {
                out.push_str(&format!(
                    "        <data id=\"{}\">{}</data>\n",
                    esc_attr(k),
                    esc_text(v)
                ));
            }
            out.push_str("      </originalData>\n");
        }
        out.push_str(&format!("      <segment state=\"{}\">\n", esc_attr(state)));
        out.push_str("        <source>");
        out.push_str(&render_xliff_inline(&seg.ir));
        out.push_str("</source>\n");
        if let Some(tgt) = maybe_tgt {
            out.push_str("        <target>");
            out.push_str(&render_xliff_inline(tgt));
            out.push_str("</target>\n");
        }
        out.push_str("      </segment>\n");
        out.push_str("    </unit>\n");
    }

    out.push_str("  </file>\n</xliff>\n");
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XliffUnitRecord {
    pub unit_id: String,
    pub state: String,
    pub source: String,
    pub target: Option<String>,
}

impl XliffUnitRecord {
    /// Convert XLIFF `<pc id="N">...</pc>` and `<ph id="N"/>` inline tags back to `<gN>...</gN>` / `<xN/>`.
    pub fn target_as_wire(&self) -> Option<String> {
        let raw = self.target.as_ref()?;
        Some(xliff_inline_to_wire(raw))
    }
}

fn xliff_inline_to_wire(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("<pc ") {
            if let Some(gt) = rest.find('>') {
                let open = &rest[..gt + 1];
                let id = attr_val(open, "id").unwrap_or_else(|| "1".into());
                if open.ends_with("/>") {
                    out.push_str(&format!("<g{id}></g{id}>"));
                } else {
                    out.push_str(&format!("<g{id}>"));
                    stack.push(id);
                }
                i += gt + 1;
                continue;
            }
        } else if rest.starts_with("</pc>") {
            let id = stack.pop().unwrap_or_else(|| "1".into());
            out.push_str(&format!("</g{id}>"));
            i += 5;
            continue;
        } else if rest.starts_with("<ph ") {
            if let Some(gt) = rest.find("/>") {
                let open = &rest[..gt + 2];
                let id = attr_val(open, "id").unwrap_or_else(|| "1".into());
                out.push_str(&format!("<x{id}/>"));
                i += gt + 2;
                continue;
            }
        }
        // Unescape XML entities strictly AFTER recognizing real XLIFF inline tags (and `&amp;` LAST!)
        if rest.starts_with("&lt;") {
            out.push('<');
            i += 4;
            continue;
        } else if rest.starts_with("&gt;") {
            out.push('>');
            i += 4;
            continue;
        } else if rest.starts_with("&quot;") {
            out.push('"');
            i += 6;
            continue;
        } else if rest.starts_with("&apos;") {
            out.push('\'');
            i += 6;
            continue;
        } else if rest.starts_with("&amp;") {
            out.push('&');
            i += 5;
            continue;
        }
        let ch = rest.chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Parse OASIS XLIFF 2.x `<unit>` / `<segment>` bilingual records back for external review import.
pub fn import_xliff_22(xml: &str) -> Vec<XliffUnitRecord> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = xml[cursor..].find("<unit ") {
        let start = cursor + rel;
        let Some(end_rel) = xml[start..].find("</unit>") else {
            break;
        };
        let block = &xml[start..start + end_rel + 7];
        cursor = start + end_rel + 7;

        let unit_id = attr_val(block, "id").unwrap_or_default();
        let state = block
            .find("<segment")
            .and_then(|pos| attr_val(&block[pos..], "state"))
            .unwrap_or_else(|| "initial".into());
        let source = inner_xml_text(block, "source").unwrap_or_default();
        let target = inner_xml_text(block, "target");
        if !unit_id.is_empty() {
            out.push(XliffUnitRecord {
                unit_id,
                state,
                source,
                target,
            });
        }
    }
    out
}

fn attr_val(s: &str, name: &str) -> Option<String> {
    let open_end = s.find('>')?;
    let open = &s[..open_end];
    let needle = format!("{name}=\"");
    let pos = open.find(&needle)? + needle.len();
    let end = open[pos..].find('"')?;
    Some(
        open[pos..pos + end]
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

fn inner_xml_text(xml: &str, tag: &str) -> Option<String> {
    let prefix = format!("<{tag}");
    let mut cursor = 0usize;
    let start_tag = loop {
        let rel = xml[cursor..].find(&prefix)?;
        let abs = cursor + rel;
        let next = xml.as_bytes().get(abs + prefix.len()).copied();
        if matches!(next, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
            break abs;
        }
        cursor = abs + prefix.len();
    };
    let open_end = xml[start_tag..].find('>')? + start_tag + 1;
    let close = format!("</{tag}>");
    let end = xml[open_end..].find(&close)? + open_end;
    Some(xml[open_end..end].to_string())
}

fn render_xliff_inline(ir: &SegmentIr) -> String {
    let mut out = String::new();
    for tok in &ir.tokens {
        match tok {
            InlineToken::Text(t) => out.push_str(&esc_text(t)),
            InlineToken::Open(id) => out.push_str(&format!("<pc id=\"{id}\">")),
            InlineToken::Close(_) => out.push_str("</pc>"),
            InlineToken::Placeholder(id) => out.push_str(&format!("<ph id=\"{id}\"/>")),
        }
    }
    out
}

/// Translate GNU gettext `.po` preserving headers, comments, `msgctxt`, Windows CRLF,
/// multiline wrapped `msgid`/`msgstr`, and expanding target CLDR plural slots.
pub fn translate_po<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    translate_po_checked(src, target_lang, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })
}

/// Context-aware, QA-checked GNU gettext `.po` translator.
/// - Masks `printf`-style placeholders (`%s`, `%1$s`, `%@`, `%(name)s`, `%%`) before sending to the model
/// - Passes `msgctxt` and `#.` extracted translator comments as `translator_note`
/// - Restores placeholders only after strict `<xN/>` validation; emits empty `msgstr ""` on blocked entries
pub fn translate_po_checked<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let norm = src.replace("\r\n", "\n");
    let plural_count = cldr_plural_categories(target_lang).len();
    let mut out = String::with_capacity(norm.len() + 256);
    let mut translated = 0usize;
    let blocks: Vec<&str> = norm.split("\n\n").collect();

    for (bi, block) in blocks.iter().enumerate() {
        let mut msgid = None::<String>;
        let mut msgid_plural = None::<String>;
        let mut msgctxt = None::<String>;
        let mut extracted_comments: Vec<String> = Vec::new();
        let mut lines_out = Vec::new();
        let mut skip_old_plurals = false;
        let mut active_field: u8 = 0; // 0=none, 1=msgid, 2=msgid_plural, 3=replaced_msgstr, 4=msgctxt

        for (li, line) in block.lines().enumerate() {
            if let Some(comment) = line.strip_prefix("#.") {
                let c = comment.trim();
                if !c.is_empty() {
                    extracted_comments.push(c.to_string());
                }
                lines_out.push(line.to_string());
            } else if let Some(val) = parse_po_quoted(line, "msgctxt ") {
                msgctxt = Some(val);
                active_field = 4;
                lines_out.push(line.to_string());
            } else if let Some(val) = parse_po_quoted(line, "msgid ") {
                msgid = Some(val);
                msgid_plural = None;
                skip_old_plurals = false;
                active_field = 1;
                lines_out.push(line.to_string());
            } else if let Some(val) = parse_po_quoted(line, "msgid_plural ") {
                msgid_plural = Some(val);
                active_field = 2;
                lines_out.push(line.to_string());
            } else if line.starts_with("msgstr ") {
                if let Some(ref src_id) = msgid
                    && !src_id.is_empty()
                {
                    let ctx = SegmentContext {
                        locator_hint: format!("po:block:{}:line:{}", bi + 1, li + 1),
                        translator_note: build_po_note(msgctxt.as_deref(), &extracted_comments),
                        section_heading: msgctxt.clone(),
                        next_source: None,
                    };
                    let masks = find_printf_placeholders(src_id);
                    let (tx, accepted) =
                        translate_with_strict_masks(src_id, &masks, &ctx, &mut translate_fn)?;
                    if accepted {
                        lines_out.push(format!("msgstr \"{}\"", escape_po(&tx)));
                        translated += 1;
                    } else {
                        // Canonical gettext untranslated state on blocking rejection
                        lines_out.push("msgstr \"\"".to_string());
                    }
                    active_field = 3;
                    continue;
                }
                active_field = 0;
                lines_out.push(line.to_string());
            } else if line.starts_with("msgstr[") {
                active_field = 3;
                if !skip_old_plurals {
                    skip_old_plurals = true;
                    let singular = msgid.as_deref().unwrap_or("");
                    let plural = msgid_plural.as_deref().unwrap_or(singular);
                    let note = build_po_note(msgctxt.as_deref(), &extracted_comments);
                    let mut any_accepted = false;
                    for slot in 0..plural_count {
                        let source_for_slot = if slot == 0 && plural_count > 1 {
                            singular
                        } else {
                            plural
                        };
                        let ctx = SegmentContext {
                            locator_hint: format!("po:block:{}:plural[{slot}]", bi + 1),
                            translator_note: note.clone(),
                            section_heading: msgctxt.clone(),
                            next_source: None,
                        };
                        let masks = find_printf_placeholders(source_for_slot);
                        let (tx, accepted) = translate_with_strict_masks(
                            source_for_slot,
                            &masks,
                            &ctx,
                            &mut translate_fn,
                        )?;
                        if accepted {
                            lines_out.push(format!("msgstr[{slot}] \"{}\"", escape_po(&tx)));
                            any_accepted = true;
                        } else {
                            lines_out.push(format!("msgstr[{slot}] \"\""));
                        }
                    }
                    if any_accepted {
                        translated += 1;
                    }
                }
            } else if let Some(cont) = parse_po_quoted(line, "") {
                match active_field {
                    1 => {
                        if let Some(ref mut s) = msgid {
                            s.push_str(&cont);
                        }
                        lines_out.push(line.to_string());
                    }
                    2 => {
                        if let Some(ref mut s) = msgid_plural {
                            s.push_str(&cont);
                        }
                        lines_out.push(line.to_string());
                    }
                    3 => {
                        // Drop old wrapped continuation lines from replaced msgstr / msgstr[N]
                    }
                    4 => {
                        if let Some(ref mut s) = msgctxt {
                            s.push_str(&cont);
                        }
                        lines_out.push(line.to_string());
                    }
                    _ => lines_out.push(line.to_string()),
                }
            } else {
                active_field = 0;
                lines_out.push(line.to_string());
            }
        }

        out.push_str(&lines_out.join("\n"));
        if bi + 1 < blocks.len() {
            out.push_str("\n\n");
        }
    }

    Ok((out, translated))
}

fn build_po_note(msgctxt: Option<&str>, comments: &[String]) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(ctx) = msgctxt.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("Context: {ctx}"));
    }
    let joined = comments
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !joined.is_empty() {
        parts.push(format!("Note: {joined}"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" | "))
    }
}

fn parse_po_quoted(line: &str, prefix: &str) -> Option<String> {
    let rest = line.strip_prefix(prefix)?.trim();
    let inner = rest.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}

fn escape_po(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Translate Apple Xcode `.xcstrings` JSON respecting `shouldTranslate: false` and preserving substitutions/placeholders.
pub fn translate_xcstrings<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    translate_xcstrings_checked(src, target_lang, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })
}

/// Context-aware, QA-checked Apple `.xcstrings` translator.
/// Prefers explicit `localizations[sourceLanguage].stringUnit.value` when set, extracts entry `comment`,
/// masks printf/`%@` placeholders, and marks blocked or suspicious units `"needs_review"`.
pub fn translate_xcstrings_checked<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let mut root: Value = serde_json::from_str(src)?;
    let source_lang = root
        .get("sourceLanguage")
        .and_then(|v| v.as_str())
        .unwrap_or("en")
        .to_string();
    let mut translated = 0usize;

    let Some(strings) = root.get_mut("strings").and_then(|v| v.as_object_mut()) else {
        return Err(UtError::UnsupportedInput {
            code: "INVALID_XCSTRINGS".into(),
            message: ".xcstrings JSON missing top-level 'strings' object".into(),
        });
    };

    for (key, entry) in strings.iter_mut() {
        let should_tx = entry
            .get("shouldTranslate")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !should_tx {
            continue;
        }
        let source_text = entry
            .get("localizations")
            .and_then(|l| l.get(&source_lang))
            .and_then(|u| u.get("stringUnit"))
            .and_then(|s| s.get("value"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(key.as_str())
            .to_string();
        let comment = entry
            .get("comment")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let note = match comment {
            Some(c) if source_text != *key => Some(format!("Key: {key} | Note: {c}")),
            Some(c) => Some(c),
            None if source_text != *key => Some(format!("Key: {key}")),
            None => None,
        };
        let ctx = SegmentContext {
            locator_hint: format!("xcstrings:{key}"),
            translator_note: note,
            section_heading: None,
            next_source: None,
        };
        let masks = find_printf_placeholders(&source_text);
        let (tx, accepted, has_warnings) =
            translate_with_strict_masks_status(&source_text, &masks, &ctx, &mut translate_fn)?;
        let locs = entry
            .as_object_mut()
            .ok_or_else(|| UtError::Internal("xcstrings entry not object".into()))?
            .entry("localizations")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(loc_map) = locs.as_object_mut() {
            let state = if accepted && !has_warnings {
                "translated"
            } else {
                "needs_review"
            };
            loc_map.insert(
                target_lang.to_string(),
                serde_json::json!({
                    "stringUnit": {
                        "state": state,
                        "value": if accepted { tx } else { source_text }
                    }
                }),
            );
            if accepted {
                translated += 1;
            }
        }
    }

    Ok((serde_json::to_string_pretty(&root)?, translated))
}

/// Translate Android `strings.xml` respecting `translatable="false"` and Android apostrophe/quote escaping.
pub fn translate_android_strings_xml<F>(src: &str, mut translate_fn: F) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    translate_android_strings_xml_checked(src, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })
}

/// Context-aware, QA-checked Android `strings.xml` translator.
pub fn translate_android_strings_xml_checked<F>(
    src: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let mut out = String::with_capacity(src.len() + 128);
    let mut i = 0usize;
    let mut idx = 0usize;
    let mut translated = 0usize;

    while let Some(rel_start) = src[i..].find("<string ") {
        let tag_start = i + rel_start;
        let trivia = &src[i..tag_start];
        out.push_str(trivia);
        let Some(open_end_rel) = src[tag_start..].find('>') else {
            out.push_str(&src[tag_start..]);
            return Ok((out, translated));
        };
        let open_end = tag_start + open_end_rel + 1;
        let open_tag = &src[tag_start..open_end];
        if open_tag.trim_end().ends_with("/>") {
            out.push_str(open_tag);
            i = open_end;
            continue;
        }
        let Some(close_rel) = src[open_end..].find("</string>") else {
            out.push_str(&src[tag_start..]);
            return Ok((out, translated));
        };
        let close_start = open_end + close_rel;
        let body = &src[open_end..close_start];

        out.push_str(open_tag);
        if open_tag.contains("translatable=\"false\"") || body.trim().is_empty() {
            out.push_str(body);
        } else {
            idx += 1;
            let name = attr_val(open_tag, "name");
            let comment = last_xml_comment(trivia);
            let note = match (name.as_deref(), comment.as_deref()) {
                (Some(n), Some(c)) => Some(format!("Key: {n} | Note: {c}")),
                (None, Some(c)) => Some(c.to_string()),
                (Some(n), None) => Some(format!("Key: {n}")),
                (None, None) => None,
            };
            let locator_hint = match name.as_deref() {
                Some(n) => format!("xml:string[@name=\"{n}\"]"),
                None => format!("xml:string#{idx}"),
            };
            let unescaped = body
                .replace("\\'", "'")
                .replace("\\\"", "\"")
                .replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&");
            let ctx = SegmentContext {
                locator_hint,
                translator_note: note,
                section_heading: None,
                next_source: None,
            };
            let masks = find_printf_placeholders(&unescaped);
            let (tx, accepted) =
                translate_with_strict_masks(&unescaped, &masks, &ctx, &mut translate_fn)?;
            if accepted {
                let android_safe = esc_text(&tx).replace('\'', "\\'").replace('"', "\\\"");
                out.push_str(&android_safe);
                translated += 1;
            } else {
                out.push_str(body);
            }
        }
        out.push_str("</string>");
        i = close_start + "</string>".len();
    }
    out.push_str(&src[i..]);
    Ok((out, translated))
}

fn last_xml_comment(trivia: &str) -> Option<String> {
    let end = trivia.rfind("-->")?;
    let start = trivia[..end].rfind("<!--")?;
    let text = trivia[start + 4..end].trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

fn esc_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn esc_attr(s: &str) -> String {
    esc_text(s).replace('"', "&quot;")
}

/// Detect printf-style, Objective-C (`%@`), positional (`%1$s`), and Python named (`%(key)s`)
/// format specifiers without false-triggering on ordinary prose percentages like `"20% discount"`.
pub fn find_printf_placeholders(text: &str) -> Vec<(std::ops::Range<usize>, String)> {
    let bytes = text.as_bytes();
    let mut masks = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'%') {
            masks.push((i..i + 2, text[i..i + 2].to_string()));
            i += 2;
            continue;
        }
        let mut j = i + 1;
        // Python named specifier: %(ident)flags width .prec type
        if bytes.get(j) == Some(&b'(') {
            j += 1;
            let name_start = j;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > name_start && bytes.get(j) == Some(&b')') {
                j += 1;
                while j < bytes.len() && matches!(bytes[j], b'#' | b'0' | b'-' | b'+') {
                    j += 1;
                }
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'.') {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_digit() {
                        j += 1;
                    }
                }
                if j < bytes.len()
                    && matches!(
                        bytes[j],
                        b'd' | b'i'
                            | b'o'
                            | b'u'
                            | b'x'
                            | b'X'
                            | b'e'
                            | b'E'
                            | b'f'
                            | b'F'
                            | b'g'
                            | b'G'
                            | b'c'
                            | b'r'
                            | b's'
                            | b'a'
                    )
                {
                    j += 1;
                    masks.push((i..j, text[i..j].to_string()));
                    i = j;
                    continue;
                }
            }
            i += 1;
            continue;
        }

        // Optional POSIX/Java/Android positional argument `[1-9][0-9]*$`
        let pos_start = j;
        if j < bytes.len() && (b'1'..=b'9').contains(&bytes[j]) {
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'$') {
                j += 1;
            } else {
                j = pos_start;
            }
        }
        // Flags (excluding space so `"20% discount"` stays unmasked prose)
        while j < bytes.len() && matches!(bytes[j], b'-' | b'+' | b'#' | b'0' | b'\'') {
            j += 1;
        }
        // Optional width
        if bytes.get(j) == Some(&b'*') {
            j += 1;
            let w_start = j;
            if j < bytes.len() && (b'1'..=b'9').contains(&bytes[j]) {
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'$') {
                    j += 1;
                } else {
                    j = w_start;
                }
            }
        } else {
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
        }
        // Optional precision
        if bytes.get(j) == Some(&b'.') {
            j += 1;
            if bytes.get(j) == Some(&b'*') {
                j += 1;
                let p_start = j;
                if j < bytes.len() && (b'1'..=b'9').contains(&bytes[j]) {
                    while j < bytes.len() && bytes[j].is_ascii_digit() {
                        j += 1;
                    }
                    if bytes.get(j) == Some(&b'$') {
                        j += 1;
                    } else {
                        j = p_start;
                    }
                }
            } else {
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
            }
        }
        // Optional length modifier
        match bytes.get(j) {
            Some(b'h') => {
                j += 1;
                if bytes.get(j) == Some(&b'h') {
                    j += 1;
                }
            }
            Some(b'l') => {
                j += 1;
                if bytes.get(j) == Some(&b'l') {
                    j += 1;
                }
            }
            Some(b'j' | b'z' | b't' | b'L' | b'q') => j += 1,
            _ => {}
        }
        // Conversion specifier
        if j < bytes.len()
            && matches!(
                bytes[j],
                b'd' | b'i'
                    | b'u'
                    | b'o'
                    | b'x'
                    | b'X'
                    | b'f'
                    | b'F'
                    | b'e'
                    | b'E'
                    | b'g'
                    | b'G'
                    | b'a'
                    | b'A'
                    | b'c'
                    | b's'
                    | b'p'
                    | b'n'
                    | b'@'
            )
        {
            j += 1;
            masks.push((i..j, text[i..j].to_string()));
            i = j;
        } else {
            i += 1;
        }
    }
    masks
}

fn max_existing_placeholder_id(text: &str) -> u32 {
    let mut max_id = 0u32;
    let mut cursor = 0usize;
    while let Some(rel) = text[cursor..].find("<x") {
        let start = cursor + rel + 2;
        if let Some(end_rel) = text[start..].find("/>") {
            if let Ok(id) = text[start..start + end_rel].parse::<u32>() {
                max_id = max_id.max(id);
            }
            cursor = start + end_rel + 2;
        } else {
            break;
        }
    }
    max_id
}

/// Mask opaque placeholders with `<xN/>` tokens, invoke the checked translator, verify exact `<xN/>`
/// parity (`SegmentIr`), and restore originals in a single non-recursive pass.
fn translate_with_strict_masks<F>(
    text: &str,
    masks: &[(std::ops::Range<usize>, String)],
    ctx: &SegmentContext,
    translate_fn: &mut F,
) -> UtResult<(String, bool)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let (out, accepted, _) = translate_with_strict_masks_status(text, masks, ctx, translate_fn)?;
    Ok((out, accepted))
}

fn translate_with_strict_masks_status<F>(
    text: &str,
    masks: &[(std::ops::Range<usize>, String)],
    ctx: &SegmentContext,
    translate_fn: &mut F,
) -> UtResult<(String, bool, bool)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    if text.trim().is_empty() {
        return Ok((text.to_string(), true, false));
    }
    let start_id = max_existing_placeholder_id(text) + 1;
    let mut wire = String::with_capacity(text.len());
    let mut token_map: BTreeMap<String, &str> = BTreeMap::new();
    let mut last = 0usize;
    for (idx, (range, orig)) in masks.iter().enumerate() {
        let token = format!("<x{}/>", start_id + idx as u32);
        wire.push_str(&text[last..range.start]);
        wire.push_str(&token);
        token_map.insert(token, orig.as_str());
        last = range.end;
    }
    wire.push_str(&text[last..]);

    let checked = translate_fn(&wire, ctx)?;
    if !checked.accepted {
        return Ok((text.to_string(), false, true));
    }

    if !token_map.is_empty() {
        let Ok(src_ir) = SegmentIr::from_wire_input(&wire) else {
            return Ok((text.to_string(), false, true));
        };
        if src_ir.parse_wire_output(&checked.wire).is_err() {
            return Ok((text.to_string(), false, true));
        }
    }

    if token_map.is_empty() {
        return Ok((checked.wire, true, checked.has_warnings));
    }

    // Single left-to-right scan so restored placeholder text cannot match another mask token.
    let mut restored = String::with_capacity(checked.wire.len() + text.len());
    let mut i = 0usize;
    while i < checked.wire.len() {
        if checked.wire.as_bytes()[i] == b'<'
            && checked.wire[i..].starts_with("<x")
            && let Some(end_rel) = checked.wire[i..].find("/>")
        {
            let candidate = &checked.wire[i..i + end_rel + 2];
            if let Some(orig) = token_map.get(candidate) {
                restored.push_str(orig);
                i += candidate.len();
                continue;
            }
        }
        let ch = checked.wire[i..].chars().next().unwrap_or('\0');
        restored.push(ch);
        i += ch.len_utf8();
    }
    Ok((restored, true, checked.has_warnings))
}

/// AST-safe translator for both ICU MessageFormat 1.0 (`{count, plural, ...}`) and
/// ICU MessageFormat 2.0 (`.input`/`.match`/`{{...}}`), expanding CLDR plural categories
/// while protecting every syntax keyword, selector key, variable name, and `#` token.
pub fn translate_icu_message<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    translate_icu_message_checked(src, target_lang, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })
}

/// Context-aware, QA-checked ICU MF1/MF2 translator.
pub fn translate_icu_message_checked<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    translate_icu_message_with_ctx(src, target_lang, None, None, &mut translate_fn)
}

fn translate_icu_message_with_ctx<F>(
    src: &str,
    target_lang: &str,
    locator_prefix: Option<&str>,
    translator_note: Option<&str>,
    translate_fn: &mut F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let trimmed = src.trim_start();
    if trimmed.starts_with(".input")
        || trimmed.starts_with(".local")
        || trimmed.starts_with(".match")
        || trimmed.starts_with("{{")
    {
        return translate_icu_mf2(
            src,
            target_lang,
            locator_prefix,
            translator_note,
            translate_fn,
        );
    }
    translate_icu_mf1(
        src,
        target_lang,
        false,
        locator_prefix,
        translator_note,
        translate_fn,
    )
}

fn translate_icu_mf2<F>(
    src: &str,
    target_lang: &str,
    locator_prefix: Option<&str>,
    translator_note: Option<&str>,
    translate_fn: &mut F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let mut out = String::with_capacity(src.len() + 128);
    let mut i = 0usize;
    let mut count = 0usize;
    let mut has_match = src.trim_start().contains(".match ");
    let mut seen_keys: Vec<String> = Vec::new();
    let mut star_template: Option<String> = None;

    while let Some(rel) = src[i..].find("{{") {
        let start = i + rel;
        let prefix = &src[i..start];
        out.push_str(prefix);
        if has_match {
            if let Some(key_line) = prefix.lines().last() {
                let key = key_line.trim();
                if !key.is_empty() && !key.starts_with('.') {
                    seen_keys.push(key.to_string());
                }
            }
        }
        out.push_str("{{");
        let body_start = start + 2;
        let Some(end_rel) = src[body_start..].find("}}") else {
            out.push_str(&src[body_start..]);
            return Ok((out, count));
        };
        let body_end = body_start + end_rel;
        let body = &src[body_start..body_end];
        if seen_keys.last().map(String::as_str) == Some("*") {
            star_template = Some(body.to_string());
        }
        let masks = find_brace_placeholders(body, false);
        let variant_tag = seen_keys.last().map(String::as_str).unwrap_or("pattern");
        let loc_base = locator_prefix.unwrap_or("mf2");
        let ctx = SegmentContext {
            locator_hint: format!("{loc_base}:{variant_tag}#{}", count + 1),
            translator_note: translator_note.map(ToString::to_string),
            section_heading: None,
            next_source: None,
        };
        let (tx, accepted) = translate_with_strict_masks(body, &masks, &ctx, translate_fn)?;
        if accepted {
            count += 1;
        }
        out.push_str(&tx);
        out.push_str("}}");
        i = body_end + 2;
    }

    // Expand missing target CLDR plural variants inside single-key `.match` blocks (e.g. EN -> PL/AR)
    let is_plural_match = has_match
        && seen_keys
            .iter()
            .any(|k| matches!(k.as_str(), "zero" | "one" | "two" | "few" | "many"));
    if is_plural_match && let Some(ref star_src) = star_template {
        let mut missing = Vec::new();
        for cat in cldr_plural_categories(target_lang) {
            if *cat == "other" {
                continue;
            }
            if !seen_keys.iter().any(|k| k == cat) {
                let masks = find_brace_placeholders(star_src, false);
                let loc_base = locator_prefix.unwrap_or("mf2");
                let ctx = SegmentContext {
                    locator_hint: format!("{loc_base}:plural:{cat}"),
                    translator_note: translator_note.map(ToString::to_string),
                    section_heading: None,
                    next_source: None,
                };
                let (tx, accepted) =
                    translate_with_strict_masks(star_src, &masks, &ctx, translate_fn)?;
                if accepted {
                    count += 1;
                }
                missing.push(format!("{cat} {{{{{tx}}}}}"));
            }
        }
        if !missing.is_empty() {
            // Insert generated target plural branches cleanly right before `* {{...}}`
            if let Some(star_pos) = out.rfind("* {{") {
                let insertion = format!("{}\n", missing.join("\n"));
                out.insert_str(star_pos, &insertion);
            }
        }
    }
    let _ = &mut has_match;

    out.push_str(&src[i..]);
    Ok((out, count))
}

/// Translate Flutter / Dart `.arb` JSON localization bundles while preserving `@key` metadata objects,
/// updating `@@locale`, and protecting ICU / `{placeholder}` syntax inside every message value!
pub fn translate_arb_json<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    translate_arb_json_checked(src, target_lang, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })
}

/// Context-aware, QA-checked Flutter / Dart `.arb` translator extracting `@key.description` notes.
pub fn translate_arb_json_checked<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let mut root: serde_json::Value = serde_json::from_str(src)?;
    let Some(obj) = root.as_object_mut() else {
        return Ok((src.to_string(), 0));
    };
    obj.insert(
        "@@locale".to_string(),
        serde_json::Value::String(target_lang.to_string()),
    );
    let mut translated = 0usize;
    let keys: Vec<String> = obj.keys().cloned().collect();
    for key in keys {
        if key.starts_with('@') {
            continue;
        }
        let note = extract_arb_note(obj.get(&format!("@{key}")), &key);
        if let Some(val) = obj
            .get(&key)
            .and_then(|v| v.as_str())
            .map(ToString::to_string)
        {
            if val.trim().is_empty() {
                continue;
            }
            let loc = format!("arb:{key}");
            let (tx, n) = translate_icu_message_with_ctx(
                &val,
                target_lang,
                Some(&loc),
                note.as_deref(),
                &mut translate_fn,
            )?;
            obj.insert(key, serde_json::Value::String(tx));
            translated += n;
        }
    }
    Ok((serde_json::to_string_pretty(&root)?, translated))
}

fn extract_arb_note(meta: Option<&Value>, key: &str) -> Option<String> {
    let obj = meta.and_then(Value::as_object)?;
    let mut parts = Vec::new();
    if let Some(desc) = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("Key: {key} | Note: {desc}"));
    }
    if let Some(ph_obj) = obj.get("placeholders").and_then(Value::as_object) {
        let mut ph_notes = Vec::new();
        for (ph_name, ph_val) in ph_obj {
            if let Some(ex) = ph_val.get("example").and_then(Value::as_str) {
                ph_notes.push(format!("{{{ph_name}}} e.g. {ex}"));
            }
        }
        if !ph_notes.is_empty() {
            parts.push(ph_notes.join(", "));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" | "))
    }
}

fn translate_icu_mf1<F>(
    src: &str,
    target_lang: &str,
    in_plural: bool,
    locator_prefix: Option<&str>,
    translator_note: Option<&str>,
    translate_fn: &mut F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let mut out = String::with_capacity(src.len() + 64);
    let mut i = 0usize;
    let mut count = 0usize;
    let bytes = src.as_bytes();
    let mut has_complex = false;

    // Detect if this message contains any nested plural/select/selectordinal blocks
    let mut scan = 0usize;
    while scan < bytes.len() {
        if bytes[scan] == b'{' {
            if let Some(close) = find_matching_brace(src, scan) {
                let inner = &src[scan + 1..close];
                if is_icu_complex_arg(inner) {
                    has_complex = true;
                    break;
                }
                scan = close + 1;
                continue;
            }
        }
        scan += 1;
    }

    if !has_complex {
        let masks = find_brace_placeholders(src, true);
        let ctx = SegmentContext {
            locator_hint: locator_prefix.unwrap_or("icu:message").to_string(),
            translator_note: translator_note.map(ToString::to_string),
            section_heading: None,
            next_source: None,
        };
        let (tx, accepted) = translate_with_strict_masks(src, &masks, &ctx, translate_fn)?;
        let did_count = usize::from(accepted && !src.trim().is_empty());
        return Ok((tx, did_count));
    }

    let mut plain_buf = String::new();
    let flush_plain =
        |buf: &mut String, out: &mut String, count: &mut usize, tfn: &mut F| -> UtResult<()> {
            if buf.is_empty() {
                return Ok(());
            }
            let seg = std::mem::take(buf);
            if seg.trim().is_empty() {
                out.push_str(&seg);
                return Ok(());
            }
            let lead_len = seg.len() - seg.trim_start().len();
            let trail_len = seg.len() - seg.trim_end().len();
            let lead = &seg[..lead_len];
            let trail = &seg[seg.len() - trail_len..];
            let core = seg.trim();
            let masks = find_brace_placeholders(core, in_plural);
            let ctx = SegmentContext {
                locator_hint: format!("{}:text#{}", locator_prefix.unwrap_or("icu"), *count + 1),
                translator_note: translator_note.map(ToString::to_string),
                section_heading: None,
                next_source: None,
            };
            let (tx, accepted) = translate_with_strict_masks(core, &masks, &ctx, tfn)?;
            out.push_str(lead);
            out.push_str(&tx);
            out.push_str(trail);
            if accepted {
                *count += 1;
            }
            Ok(())
        };

    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(close) = find_matching_brace(src, i) {
                let inner = &src[i + 1..close];
                if let Some((var, kind, branches_str)) = split_icu_complex_arg(inner) {
                    flush_plain(&mut plain_buf, &mut out, &mut count, translate_fn)?;
                    let is_plural = kind == "plural" || kind == "selectordinal";
                    let (offset_prefix, branches) = parse_icu_branches(branches_str);
                    let mut rendered_branches: Vec<(String, String)> = Vec::new();
                    let mut other_src: Option<String> = None;
                    let mut seen_keys: Vec<String> = Vec::new();

                    for (key, body) in &branches {
                        if key == "other" {
                            other_src = Some(body.clone());
                        }
                        seen_keys.push(key.clone());
                        let branch_loc = format!("{}:{var}:{key}", locator_prefix.unwrap_or("icu"));
                        let (tx_body, n) = translate_icu_mf1(
                            body,
                            target_lang,
                            is_plural || in_plural,
                            Some(&branch_loc),
                            translator_note,
                            translate_fn,
                        )?;
                        count += n;
                        rendered_branches.push((key.clone(), tx_body));
                    }

                    // Expand missing CLDR plural slots for target language (e.g. Polish few/many, Arabic zero/two/few/many)
                    if is_plural {
                        if let Some(fallback_body) = other_src {
                            for &cat in cldr_plural_categories(target_lang) {
                                if !seen_keys.iter().any(|k| k == cat) {
                                    let branch_loc =
                                        format!("{}:{var}:{cat}", locator_prefix.unwrap_or("icu"));
                                    let (tx_body, n) = translate_icu_mf1(
                                        &fallback_body,
                                        target_lang,
                                        true,
                                        Some(&branch_loc),
                                        translator_note,
                                        translate_fn,
                                    )?;
                                    count += n;
                                    let insert_pos = rendered_branches
                                        .iter()
                                        .position(|(k, _)| k == "other")
                                        .unwrap_or(rendered_branches.len());
                                    rendered_branches
                                        .insert(insert_pos, (cat.to_string(), tx_body));
                                }
                            }
                        }
                    }

                    out.push('{');
                    out.push_str(var.trim());
                    out.push_str(", ");
                    out.push_str(kind.trim());
                    out.push_str(", ");
                    if let Some(off) = offset_prefix {
                        out.push_str(&off);
                        out.push(' ');
                    }
                    for (idx, (k, b)) in rendered_branches.iter().enumerate() {
                        if idx > 0 {
                            out.push(' ');
                        }
                        out.push_str(k);
                        out.push_str(" {");
                        out.push_str(b);
                        out.push('}');
                    }
                    out.push('}');
                    i = close + 1;
                    continue;
                }
            }
        }
        let ch = src[i..].chars().next().unwrap_or('\0');
        plain_buf.push(ch);
        i += ch.len_utf8();
    }
    flush_plain(&mut plain_buf, &mut out, &mut count, translate_fn)?;
    Ok((out, count))
}

pub(crate) fn find_matching_brace(s: &str, open_idx: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(crate) fn split_icu_complex_arg(inner: &str) -> Option<(&str, &str, &str)> {
    let mut parts = inner.splitn(3, ',');
    let var = parts.next()?.trim();
    let kind = parts.next()?.trim();
    let rest = parts.next()?.trim();
    if matches!(kind, "plural" | "select" | "selectordinal") {
        Some((var, kind, rest))
    } else {
        None
    }
}

pub(crate) fn is_icu_complex_arg(inner: &str) -> bool {
    split_icu_complex_arg(inner).is_some()
}

pub(crate) fn parse_icu_branches(s: &str) -> (Option<String>, Vec<(String, String)>) {
    let mut offset_prefix = None;
    let mut branches = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'{' {
            i += 1;
        }
        let key = s[key_start..i].trim().to_string();
        if key.starts_with("offset:") {
            offset_prefix = Some(key);
            continue;
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'{' {
            if let Some(close) = find_matching_brace(s, i) {
                let body = s[i + 1..close].to_string();
                if !key.is_empty() {
                    branches.push((key, body));
                }
                i = close + 1;
                continue;
            }
        }
        break;
    }
    (offset_prefix, branches)
}

fn find_brace_placeholders(s: &str, mask_hash: bool) -> Vec<(std::ops::Range<usize>, String)> {
    let mut masks = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(close) = find_matching_brace(s, i) {
                masks.push((i..close + 1, s[i..=close].to_string()));
                i = close + 1;
                continue;
            }
        } else if mask_hash && bytes[i] == b'#' {
            masks.push((i..i + 1, "#".into()));
        }
        i += 1;
    }
    masks
}

/// AST-safe Project Fluent (`.ftl`) translator protecting message IDs, `-term` identifiers,
/// attributes, comments, `{ $var }` / `{ -term }` placeables, and selector syntax (`{ $x -> ... }`).
pub fn translate_fluent_ftl<F>(src: &str, mut translate_fn: F) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    translate_fluent_ftl_checked(src, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })
}

/// Context-aware, QA-checked Project Fluent (`.ftl`) translator extracting `#` comments as `translator_note`.
pub fn translate_fluent_ftl_checked<F>(src: &str, mut translate_fn: F) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let mut out_lines = Vec::new();
    let mut translated = 0usize;
    let mut in_selector = false;
    let mut pending_comments: Vec<String> = Vec::new();
    let mut active_id = String::new();
    let mut active_note: Option<String> = None;

    for (line_idx, line) in src.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            pending_comments.clear();
            if !in_selector {
                active_note = None;
            }
            out_lines.push(line.to_string());
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix('#') {
            let clean = comment.trim_start_matches('#').trim();
            if !clean.is_empty() {
                pending_comments.push(clean.to_string());
            }
            out_lines.push(line.to_string());
            continue;
        }

        // End of a multiline selector block (`}`)
        if in_selector && trimmed == "}" {
            in_selector = false;
            out_lines.push(line.to_string());
            continue;
        }

        // Selector variant line inside `{ $count -> ... }` e.g. `   *[other] { $count } files`
        if in_selector && (trimmed.starts_with('[') || trimmed.starts_with("*[")) {
            if let Some(rb) = line.find(']') {
                let prefix = &line[..=rb];
                let variant = trimmed
                    .trim_start_matches('*')
                    .trim_start_matches('[')
                    .split(']')
                    .next()
                    .unwrap_or("variant")
                    .trim();
                let after = &line[rb + 1..];
                let leading_ws_len = after.len() - after.trim_start().len();
                let ws = &after[..leading_ws_len];
                let val = &after[leading_ws_len..];
                if val.trim().is_empty() {
                    out_lines.push(line.to_string());
                } else {
                    let masks = find_brace_placeholders(val, false);
                    let loc = if active_id.is_empty() {
                        format!("ftl:line:{}[{variant}]", line_idx + 1)
                    } else {
                        format!("ftl:{active_id}[{variant}]")
                    };
                    let ctx = SegmentContext {
                        locator_hint: loc,
                        translator_note: active_note.clone(),
                        section_heading: None,
                        next_source: None,
                    };
                    let (tx, accepted) =
                        translate_with_strict_masks(val, &masks, &ctx, &mut translate_fn)?;
                    if accepted {
                        translated += 1;
                    }
                    out_lines.push(format!("{prefix}{ws}{tx}"));
                }
                continue;
            }
        }

        // Message / term / attribute definition (`id = value`, `-brand = ...`, `.label = value`)
        if let Some(eq_idx) = line.find('=') {
            let lhs = &line[..eq_idx];
            let lhs_trim = lhs.trim();
            let valid_id = !lhs_trim.is_empty()
                && lhs_trim
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            if valid_id {
                if !lhs_trim.starts_with('.') {
                    active_id = lhs_trim.to_string();
                    active_note = if pending_comments.is_empty() {
                        None
                    } else {
                        Some(pending_comments.join(" "))
                    };
                } else if !pending_comments.is_empty() {
                    active_note = Some(pending_comments.join(" "));
                }
                pending_comments.clear();

                let rhs = &line[eq_idx + 1..];
                let rhs_trim = rhs.trim();
                // Keep `-term` brand definitions untouched unless explicitly requested; start selector blocks verbatim
                if rhs_trim.is_empty() || rhs_trim.ends_with("->") {
                    if rhs_trim.ends_with("->") {
                        in_selector = true;
                    }
                    out_lines.push(line.to_string());
                    continue;
                }
                if lhs_trim.starts_with('-') {
                    // Protect Fluent Terms (`-brand-name = Universal Translator`) by default
                    out_lines.push(line.to_string());
                    continue;
                }
                let leading_ws_len = rhs.len() - rhs.trim_start().len();
                let ws = &rhs[..leading_ws_len];
                let val = &rhs[leading_ws_len..];
                let masks = find_brace_placeholders(val, false);
                let loc = if lhs_trim.starts_with('.') && !active_id.is_empty() {
                    format!("ftl:{active_id}{lhs_trim}")
                } else {
                    format!("ftl:{lhs_trim}")
                };
                let ctx = SegmentContext {
                    locator_hint: loc,
                    translator_note: active_note.clone(),
                    section_heading: None,
                    next_source: None,
                };
                let (tx, accepted) =
                    translate_with_strict_masks(val, &masks, &ctx, &mut translate_fn)?;
                if accepted {
                    translated += 1;
                }
                out_lines.push(format!("{lhs}={ws}{tx}"));
                continue;
            }
        }

        // Multiline indented continuation or selector header line (`    { $count ->`)
        if trimmed.ends_with("->") {
            in_selector = true;
            out_lines.push(line.to_string());
            continue;
        }

        if line.starts_with(' ') || line.starts_with('\t') {
            let leading_ws_len = line.len() - line.trim_start().len();
            let ws = &line[..leading_ws_len];
            let val = &line[leading_ws_len..];
            let masks = find_brace_placeholders(val, false);
            let loc = if active_id.is_empty() {
                format!("ftl:line:{}", line_idx + 1)
            } else {
                format!("ftl:{active_id}:line:{}", line_idx + 1)
            };
            let ctx = SegmentContext {
                locator_hint: loc,
                translator_note: active_note.clone(),
                section_heading: None,
                next_source: None,
            };
            let (tx, accepted) = translate_with_strict_masks(val, &masks, &ctx, &mut translate_fn)?;
            if accepted {
                translated += 1;
            }
            out_lines.push(format!("{ws}{tx}"));
        } else {
            out_lines.push(line.to_string());
        }
    }

    let mut joined = out_lines.join("\n");
    if src.ends_with('\n') {
        joined.push('\n');
    }
    Ok((joined, translated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn po_expands_polish_and_arabic_cldr_plural_slots() {
        let po = "msgid \"1 file\"\nmsgid_plural \"%d files\"\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n";
        let (pl_out, _) = translate_po(po, "pl", |s| Ok(format!("[pl] {s}"))).expect("po pl");
        assert!(pl_out.contains("msgstr[2]"));
        let (ar_out, _) = translate_po(po, "ar", |s| Ok(format!("[ar] {s}"))).expect("po ar");
        assert!(ar_out.contains("msgstr[5]"));
    }

    #[test]
    fn xcstrings_and_android_respect_non_translatable_flags() {
        let xc = r#"{"sourceLanguage":"en","strings":{"Hello %@":{},"AppName":{"shouldTranslate":false}}}"#;
        let (out, n) = translate_xcstrings(xc, "de", |s| Ok(format!("[de] {s}"))).expect("xc");
        assert_eq!(n, 1);
        assert!(out.contains("[de] Hello %@"));
        assert!(!out.contains("[de] AppName"));

        let android = "<resources><string name=\"app\" translatable=\"false\">UT</string><string name=\"hi\">Hello %1$s</string></resources>";
        let (a_out, an) =
            translate_android_strings_xml(android, |s| Ok(format!("It's {s}"))).expect("android");
        assert_eq!(an, 1);
        assert!(a_out.contains(">UT</string>"));
        assert!(a_out.contains("It\\'s Hello %1$s"));
    }

    #[test]
    fn xliff_22_export_and_import_roundtrips_inline_tags() {
        let mut ir = SegmentIr::default();
        ir.tokens.push(InlineToken::Text("Click ".into()));
        ir.tokens.push(InlineToken::Open(1));
        ir.tokens.push(InlineToken::Text("here".into()));
        ir.tokens.push(InlineToken::Close(1));
        ir.tokens.push(InlineToken::Placeholder(2));
        let h = ir.normalized_hash();
        let seg = Segment {
            id: "doc:p0".into(),
            locator: ut_core::Locator::default(),
            container_role: ut_core::ContainerRole::DocumentBody,
            source_plain: ir.plain_text(),
            source_norm_hash: h.clone(),
            prev_seg_hash: None,
            next_seg_hash: None,
            ice_double_hash: h,
            ir: ir.clone(),
            layout_box: None,
        };
        let mut tgt = SegmentIr::default();
        tgt.tokens.push(InlineToken::Text("Klicken Sie ".into()));
        tgt.tokens.push(InlineToken::Open(1));
        tgt.tokens.push(InlineToken::Text("hier".into()));
        tgt.tokens.push(InlineToken::Close(1));
        tgt.tokens.push(InlineToken::Placeholder(2));

        let xml = export_xliff_22("plan.docx", "en", "de", &[(&seg, Some(&tgt), "final")]);
        let units = import_xliff_22(&xml);
        assert_eq!(units.len(), 1);
        assert_eq!(units[0].unit_id, "doc:p0");
        assert_eq!(units[0].state, "final");
        assert_eq!(
            units[0].target_as_wire().as_deref(),
            Some("Klicken Sie <g1>hier</g1><x2/>")
        );
    }

    #[test]
    fn icu_mf1_and_mf2_protect_syntax_and_expand_cldr_plurals() {
        // ICU MF1 -> Polish must expand `few` and `many` while preserving `{count, plural, ...}` & `#`!
        let mf1 =
            "{count, plural, =0 {No files} one {# file for {user}} other {# files for {user}}}";
        let (pl, n) = translate_icu_message(mf1, "pl", |s| Ok(format!("[pl] {s}"))).expect("mf1");
        assert!(n >= 5);
        assert!(pl.contains("{count, plural,"));
        assert!(pl.contains("=0 {[pl] No files}"));
        assert!(pl.contains("few {[pl] # files for {user}}"));
        assert!(pl.contains("many {[pl] # files for {user}}"));
        assert!(pl.contains("{user}"));

        // ICU MF2 -> preserves `.input`, `.match`, `$count`, and `{$count}`!
        let mf2 = ".input {$count :number}\n.match $count\none {{You have {$count} file.}}\n* {{You have {$count} files.}}\n";
        let (de, n2) = translate_icu_message(mf2, "de", |s| Ok(format!("[de] {s}"))).expect("mf2");
        assert_eq!(n2, 2);
        assert!(de.contains(".input {$count :number}"));
        assert!(de.contains(".match $count"));
        assert!(de.contains("one {{[de] You have {$count} file.}}"));
        assert!(de.contains("* {{[de] You have {$count} files.}}"));
    }

    #[test]
    fn fluent_ftl_protects_ids_terms_placeables_and_selectors() {
        let ftl = "\
# Product greeting
-brand-name = Universal Translator
welcome = Welcome to { -brand-name }, { $userName }!
    .tooltip = Open local settings
files-count =
    { $count ->
        [one] You translated { $count } file.
       *[other] You translated { $count } files.
    }
";
        let (out, n) = translate_fluent_ftl(ftl, |s| Ok(format!("[de] {s}"))).expect("ftl");
        assert_eq!(n, 4);
        assert!(out.contains("-brand-name = Universal Translator"));
        assert!(out.contains("welcome = [de] Welcome to { -brand-name }, { $userName }!"));
        assert!(out.contains("    .tooltip = [de] Open local settings"));
        assert!(out.contains("[one] [de] You translated { $count } file."));
        assert!(out.contains("*[other] [de] You translated { $count } files."));
    }

    #[test]
    fn printf_masker_and_strict_restoration_reject_mutated_tokens_and_preserve_percentages() {
        let masks =
            find_printf_placeholders("Save 20% discount on %1$s (%@) and 100%% fast %(user)s");
        let tokens: Vec<&str> = masks.iter().map(|(_, s)| s.as_str()).collect();
        assert_eq!(tokens, vec!["%1$s", "%@", "%%", "%(user)s"]);

        // Renumbered `<x9/>` returned by a broken backend must never leak into output!
        let po = "msgctxt \"toolbar\"\n#. Keep short\nmsgid \"Open %d files\"\nmsgstr \"\"\n";
        let (out, n) = translate_po_checked(po, "de", |wire, ctx| {
            assert_eq!(
                ctx.translator_note.as_deref(),
                Some("Context: toolbar | Note: Keep short")
            );
            assert!(wire.contains("<x1/>"));
            Ok(CheckedTranslation::plain(wire.replace("<x1/>", "<x9/>")))
        })
        .expect("po checked");
        assert_eq!(n, 0);
        assert!(
            out.contains("msgstr \"\""),
            "blocked PO must emit empty msgstr:\n{out}"
        );
        assert!(!out.contains("<x9/>"));

        // .xcstrings uses explicit sourceLanguage value + comment and marks blocked units needs_review
        let xc = r#"{"sourceLanguage":"en","strings":{"k_welcome":{"comment":"Home header","localizations":{"en":{"stringUnit":{"state":"translated","value":"Hi %@"}}}}}}"#;
        let (xc_out, xc_n) = translate_xcstrings_checked(xc, "de", |wire, ctx| {
            assert_eq!(wire, "Hi <x1/>");
            assert!(
                ctx.translator_note
                    .as_deref()
                    .unwrap_or("")
                    .contains("Home header")
            );
            Ok(CheckedTranslation::plain("Hallo <x9/>"))
        })
        .expect("xc checked");
        assert_eq!(xc_n, 0);
        let parsed: Value = serde_json::from_str(&xc_out).expect("json");
        assert_eq!(
            parsed["strings"]["k_welcome"]["localizations"]["de"]["stringUnit"]["state"],
            "needs_review"
        );
        assert_eq!(
            parsed["strings"]["k_welcome"]["localizations"]["de"]["stringUnit"]["value"],
            "Hi %@"
        );
    }
}
