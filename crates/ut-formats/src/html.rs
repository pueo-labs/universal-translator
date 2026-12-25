use ut_core::UtResult;
use ut_core::glossary::primary_lang;

use crate::localization::{CheckedTranslation, SegmentContext};

/// Zero-extra-dependency surgical HTML5 translator.
/// - Preserves untouched formatting, tags, scripts, styles, code, pre, svg, comments
/// - Honors HTML5 `translate="no"` and `class="... notranslate ..."`
/// - Translates text nodes, allowlisted attributes (`alt`, `title`, `placeholder`, `aria-label`),
///   and prose `<meta>` `content` attributes (`description`, `keywords`, `og:title`, `og:description`, etc.)
///   while leaving technical `<meta>` tags (`viewport`, `charset`, `robots`, `og:url`) byte-identical
/// - Updates `<html lang="..." dir="rtl|ltr">`
pub fn translate_html_surgical<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    translate_html_surgical_checked(src, target_lang, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })
}

/// Context-aware, QA-checked surgical HTML5 translator tracking active `<h1>..<h6>` headings
/// and keeping untouched original text/attributes on rejected translations.
pub fn translate_html_surgical_checked<F>(
    src: &str,
    target_lang: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let mut out = String::with_capacity(src.len() + 128);
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut skip_depth: usize = 0;
    let mut skip_tag_stack: Vec<(String, usize)> = Vec::new();
    let mut translated_count = 0usize;
    let mut run_idx = 0usize;
    let mut in_heading = false;
    let mut heading_buf = String::new();
    let mut active_heading: Option<String> = None;
    let is_rtl = matches!(
        primary_lang(target_lang).to_ascii_lowercase().as_str(),
        "ar" | "he" | "fa" | "ur"
    );

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // HTML comment
            if src[i..].starts_with("<!--") {
                let end = src[i..]
                    .find("-->")
                    .map(|p| i + p + 3)
                    .unwrap_or(bytes.len());
                out.push_str(&src[i..end]);
                i = end;
                continue;
            }
            let Some(gt_rel) = find_html_tag_end(&src[i..]) else {
                out.push_str(&src[i..]);
                break;
            };
            let tag_str = &src[i..=i + gt_rel];
            let inner = &tag_str[1..tag_str.len() - 1];
            let trimmed = inner.trim();

            if trimmed.starts_with('!') || trimmed.starts_with('?') {
                out.push_str(tag_str);
                i += gt_rel + 1;
                continue;
            }

            if let Some(close_name) = trimmed.strip_prefix('/') {
                let name = close_name
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if let Some((top, depth)) = skip_tag_stack.last_mut()
                    && top == &name
                {
                    if *depth > 1 {
                        *depth -= 1;
                    } else {
                        skip_tag_stack.pop();
                        skip_depth = skip_depth.saturating_sub(1);
                    }
                }
                if is_html_heading(&name) {
                    in_heading = false;
                    let h = heading_buf.trim().to_string();
                    if !h.is_empty() {
                        active_heading = Some(h);
                    }
                }
                out.push_str(tag_str);
                i += gt_rel + 1;
                continue;
            }

            let tag_name = trimmed
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let self_closing = trimmed.ends_with('/') || is_html_void_element(&tag_name);
            if !self_closing && is_html_heading(&tag_name) {
                in_heading = true;
                heading_buf.clear();
            }

            // HTML5 raw text elements (`<script>`, `<style>`): scan directly for `</script` / `</style`
            // followed by HTML5 tag delimiter (`>`, `/`, whitespace) so JS string literals like `"</scripture>"` never close early!
            if matches!(tag_name.as_str(), "script" | "style") && !self_closing {
                out.push_str(tag_str);
                i += gt_rel + 1;
                let close_needle = format!("</{tag_name}");
                let lower_rest = src[i..].to_ascii_lowercase();
                let mut scan = 0usize;
                let mut found_end = None;
                while let Some(close_rel) = lower_rest[scan..].find(&close_needle) {
                    let pos = scan + close_rel;
                    let after = lower_rest.as_bytes().get(pos + close_needle.len()).copied();
                    if matches!(
                        after,
                        Some(b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
                    ) {
                        let close_start = i + pos;
                        let close_end = src[close_start..]
                            .find('>')
                            .map(|p| close_start + p + 1)
                            .unwrap_or(bytes.len());
                        found_end = Some(close_end);
                        break;
                    }
                    scan = pos + close_needle.len();
                }
                if let Some(close_end) = found_end {
                    out.push_str(&src[i..close_end]);
                    i = close_end;
                } else {
                    out.push_str(&src[i..]);
                    i = bytes.len();
                }
                continue;
            }

            let is_non_translatable = matches!(
                tag_name.as_str(),
                "script" | "style" | "code" | "pre" | "kbd" | "samp" | "var" | "svg"
            ) || extract_html_attr_lower(tag_str, "translate").as_deref()
                == Some("no")
                || has_notranslate_class(tag_str);

            if !self_closing {
                if let Some((top, depth)) = skip_tag_stack.last_mut()
                    && top == &tag_name
                {
                    // Nested same-named element inside an already-skipped element (e.g. `<div translate="no"><div>...</div>...</div>`)
                    *depth += 1;
                } else if is_non_translatable {
                    skip_depth += 1;
                    skip_tag_stack.push((tag_name.clone(), 1usize));
                }
            }

            let mut rewritten_tag = tag_str.to_string();
            if tag_name == "html" {
                rewritten_tag = update_html_root_attrs(&rewritten_tag, target_lang, is_rtl);
            } else if tag_name == "meta" && skip_depth == 0 && !is_non_translatable {
                if is_translatable_meta_tag(&rewritten_tag) {
                    run_idx += 1;
                    let ctx = SegmentContext {
                        locator_hint: format!("html:meta@content#{run_idx}"),
                        translator_note: None,
                        section_heading: active_heading.clone(),
                        next_source: None,
                    };
                    let (next_tag, did_tx) =
                        translate_html_attr(&rewritten_tag, "content", &ctx, &mut translate_fn)?;
                    if did_tx {
                        translated_count += 1;
                        rewritten_tag = next_tag;
                    }
                }
            } else if skip_depth == 0 && !is_non_translatable {
                for attr in ["alt", "title", "placeholder", "aria-label"] {
                    run_idx += 1;
                    let ctx = SegmentContext {
                        locator_hint: format!("html:{tag_name}@{attr}#{run_idx}"),
                        translator_note: None,
                        section_heading: active_heading.clone(),
                        next_source: None,
                    };
                    let (next_tag, did_tx) =
                        translate_html_attr(&rewritten_tag, attr, &ctx, &mut translate_fn)?;
                    if did_tx {
                        translated_count += 1;
                        rewritten_tag = next_tag;
                    }
                }
            }
            out.push_str(&rewritten_tag);
            i += gt_rel + 1;
        } else {
            let next_lt = src[i..].find('<').map(|p| i + p).unwrap_or(bytes.len());
            let text = &src[i..next_lt];
            if skip_depth > 0 || text.trim().is_empty() {
                out.push_str(text);
            } else {
                let lead_len = text.len() - text.trim_start().len();
                let trail_len = text.len() - text.trim_end().len();
                let lead = &text[..lead_len];
                let trail = &text[text.len() - trail_len..];
                let decoded = html_unescape_basic(text.trim());
                if in_heading {
                    heading_buf.push_str(&decoded);
                }
                run_idx += 1;
                let ctx = SegmentContext {
                    locator_hint: format!("html:text#{run_idx}"),
                    translator_note: None,
                    section_heading: if in_heading {
                        None
                    } else {
                        active_heading.clone()
                    },
                    next_source: None,
                };
                let checked = translate_fn(&decoded, &ctx)?;
                if checked.accepted {
                    let escaped = checked
                        .wire
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    out.push_str(lead);
                    out.push_str(&escaped);
                    out.push_str(trail);
                    translated_count += 1;
                } else {
                    out.push_str(text);
                }
            }
            i = next_lt;
        }
    }

    Ok((out, translated_count))
}

fn is_html_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

fn has_notranslate_class(tag: &str) -> bool {
    extract_html_attr_lower(tag, "class")
        .is_some_and(|val| val.split_whitespace().any(|c| c == "notranslate"))
}

fn find_html_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, &b) in s.as_bytes().iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

fn html_unescape_basic(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn is_html_void_element(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn is_translatable_meta_tag(tag: &str) -> bool {
    if let Some(name) = extract_html_attr_lower(tag, "name")
        && matches!(
            name.as_str(),
            "description"
                | "keywords"
                | "application-name"
                | "twitter:title"
                | "twitter:description"
                | "twitter:image:alt"
        )
    {
        return true;
    }
    if let Some(prop) = extract_html_attr_lower(tag, "property")
        && matches!(
            prop.as_str(),
            "og:title" | "og:description" | "og:site_name" | "og:image:alt"
        )
    {
        return true;
    }
    false
}

/// Strictly quote-aware HTML opening-tag attribute parser so attribute names inside other quoted values
/// (e.g. `data-info="use title='bar'"`) or hyphenated names (`data-lang`) NEVER match!
fn find_html_attr_value_span(tag: &str, attr: &str) -> Option<(usize, usize, char)> {
    let bytes = tag.as_bytes();
    let mut i = 0usize;
    if bytes.first() == Some(&b'<') {
        i += 1;
    }
    // Skip tag name
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/'
    {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &tag[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
                let quote = bytes[i] as char;
                let val_start = i + 1;
                if let Some(end_rel) = tag[val_start..].find(quote) {
                    let val_end = val_start + end_rel;
                    if name.eq_ignore_ascii_case(attr) {
                        return Some((val_start, val_end, quote));
                    }
                    i = val_end + 1;
                    continue;
                } else {
                    break;
                }
            } else {
                // Unquoted attribute value
                let val_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                if name.eq_ignore_ascii_case(attr) {
                    return Some((val_start, i, '"'));
                }
            }
        }
    }
    None
}

fn extract_html_attr_lower(tag: &str, attr: &str) -> Option<String> {
    let (start, end, _) = find_html_attr_value_span(tag, attr)?;
    Some(tag[start..end].trim().to_ascii_lowercase())
}

fn translate_html_attr<F>(
    tag: &str,
    attr: &str,
    ctx: &SegmentContext,
    translate_fn: &mut F,
) -> UtResult<(String, bool)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    if let Some((val_start, val_end, quote)) = find_html_attr_value_span(tag, attr) {
        let val = &tag[val_start..val_end];
        if !val.trim().is_empty() {
            let decoded = html_unescape_basic(val);
            let checked = translate_fn(&decoded, ctx)?;
            if !checked.accepted {
                return Ok((tag.to_string(), false));
            }
            let mut escaped = checked
                .wire
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            if quote == '"' {
                escaped = escaped.replace('"', "&quot;");
            } else {
                escaped = escaped.replace('\'', "&#39;");
            }
            let mut out = String::with_capacity(tag.len() + escaped.len());
            out.push_str(&tag[..val_start]);
            out.push_str(&escaped);
            out.push_str(&tag[val_end..]);
            return Ok((out, true));
        }
    }
    Ok((tag.to_string(), false))
}

fn update_html_root_attrs(tag: &str, lang: &str, is_rtl: bool) -> String {
    let safe_lang = lang
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut s = set_or_insert_attr(tag, "lang", &safe_lang);
    s = set_or_insert_attr(&s, "dir", if is_rtl { "rtl" } else { "ltr" });
    s
}

fn set_or_insert_attr(tag: &str, attr: &str, value: &str) -> String {
    if let Some((val_start, val_end, _)) = find_html_attr_value_span(tag, attr) {
        let mut out = String::with_capacity(tag.len() + value.len());
        out.push_str(&tag[..val_start]);
        out.push_str(value);
        out.push_str(&tag[val_end..]);
        return out;
    }
    if let Some(end) = tag.rfind('>') {
        let mut out = String::with_capacity(tag.len() + attr.len() + value.len() + 4);
        out.push_str(&tag[..end]);
        out.push_str(&format!(" {attr}=\"{value}\""));
        out.push_str(&tag[end..]);
        return out;
    }
    tag.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_respects_translate_no_code_and_updates_lang_dir() {
        let html = "<html lang=\"en\"><body><h1>Hello</h1><p translate=\"no\">BrandX</p><code>let x = 1;</code><img src=\"a.png\" alt=\"Revenue chart\"/></body></html>";
        let (out, count) =
            translate_html_surgical(html, "ar", |s| Ok(format!("[ar] {s}"))).expect("html");
        assert_eq!(count, 2);
        assert!(out.contains("lang=\"ar\""));
        assert!(out.contains("dir=\"rtl\""));
        assert!(out.contains("<h1>[ar] Hello</h1>"));
        assert!(out.contains("<p translate=\"no\">BrandX</p>"));
        assert!(out.contains("<code>let x = 1;</code>"));
        assert!(out.contains("alt=\"[ar] Revenue chart\""));
    }

    #[test]
    fn html_translates_meta_prose_and_preserves_technical_meta_tags() {
        let html = concat!(
            "<html lang=\"en\"><head>",
            "<meta charset=\"utf-8\">",
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">",
            "<meta name=\"robots\" content=\"index,follow\">",
            "<meta property=\"og:url\" content=\"https://example.com/app\">",
            "<meta name=\"description\" content=\"Private local document translator\">",
            "<meta property=\"og:title\" content=\"Universal Translator\">",
            "<meta property=\"og:description\" content='Zero cloud egress'>",
            "<meta name=\"description\" translate=\"no\" content=\"Literal brand tagline\">",
            "</head><body>",
            "<img data-alt=\"keep-internal\" alt=\"Quarterly chart\"/>",
            "</body></html>"
        );
        let (out, count) =
            translate_html_surgical(html, "de", |s| Ok(format!("[de] {s}"))).expect("html");
        assert_eq!(count, 4);
        assert!(out.contains("content=\"width=device-width, initial-scale=1\""));
        assert!(out.contains("content=\"index,follow\""));
        assert!(out.contains("content=\"https://example.com/app\""));
        assert!(out.contains("content=\"[de] Private local document translator\""));
        assert!(out.contains("content=\"[de] Universal Translator\""));
        assert!(out.contains("content='[de] Zero cloud egress'"));
        assert!(out.contains("content=\"Literal brand tagline\""));
        assert!(out.contains("data-alt=\"keep-internal\""));
        assert!(out.contains("alt=\"[de] Quarterly chart\""));
    }

    #[test]
    fn html_handles_script_less_than_nested_translate_no_and_no_entity_double_escape() {
        let html = concat!(
            "<html lang=\"en\"><head><script>if (x < 10 && y > 2) console.log(x);</script></head>",
            "<body><div translate=\"no\"><div>Inner</div>Must stay literal</div>",
            "<p>R&amp;D Report</p></body></html>"
        );
        let (out, count) =
            translate_html_surgical(html, "de", |s| Ok(format!("[de] {s}"))).expect("html");
        assert_eq!(
            count, 1,
            "only <p>R&amp;D Report</p> should translate:\n{out}"
        );
        assert!(out.contains("if (x < 10 && y > 2)"));
        assert!(out.contains("Must stay literal"));
        assert!(
            out.contains("<p>[de] R&amp;D Report</p>"),
            "must not double-escape &amp;: {out}"
        );
    }

    #[test]
    fn html_checked_tracks_headings_and_keeps_original_on_rejection() {
        let html =
            "<html><body><h1>Release Notes</h1><p title=\"Keep\">Stay safe</p></body></html>";
        let (out, count) = translate_html_surgical_checked(html, "de", |s, ctx| {
            if s == "Keep" {
                assert_eq!(ctx.section_heading.as_deref(), Some("Release Notes"));
                Ok(CheckedTranslation {
                    wire: "Bad".into(),
                    accepted: false,
                    has_warnings: true,
                })
            } else {
                Ok(CheckedTranslation::plain(format!("[de] {s}")))
            }
        })
        .expect("html checked");
        assert_eq!(count, 2);
        assert!(out.contains("<h1>[de] Release Notes</h1>"));
        assert!(out.contains("title=\"Keep\""));
        assert!(out.contains(">Stay safe</p>") || out.contains(">[de] Stay safe</p>"));
    }
}
