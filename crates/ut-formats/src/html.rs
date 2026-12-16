use ut_core::glossary::primary_lang;
use ut_core::UtResult;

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
    let mut out = String::with_capacity(src.len() + 128);
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut skip_depth: usize = 0;
    let mut skip_tag_stack: Vec<(String, usize)> = Vec::new();
    let mut translated_count = 0usize;
    let is_rtl = matches!(
        primary_lang(target_lang).to_ascii_lowercase().as_str(),
        "ar" | "he" | "fa" | "ur"
    );

    while i < bytes.len() {
        if bytes[i] == b'<' {
            // HTML comment
            if src[i..].starts_with("<!--") {
                let end = src[i..].find("-->").map(|p| i + p + 3).unwrap_or(bytes.len());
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

            // HTML5 raw text elements (`<script>`, `<style>`): scan directly for `</script` / `</style`
            // so `if (x < 10)` inside JS never swallows `</script>`!
            if matches!(tag_name.as_str(), "script" | "style") && !self_closing {
                out.push_str(tag_str);
                i += gt_rel + 1;
                let close_needle = format!("</{tag_name}");
                let lower_rest = src[i..].to_ascii_lowercase();
                if let Some(close_rel) = lower_rest.find(&close_needle) {
                    let close_start = i + close_rel;
                    let close_end = src[close_start..]
                        .find('>')
                        .map(|p| close_start + p + 1)
                        .unwrap_or(bytes.len());
                    out.push_str(&src[i..close_end]);
                    i = close_end;
                } else {
                    out.push_str(&src[i..]);
                    i = bytes.len();
                }
                continue;
            }

            let lower_tag = tag_str.to_ascii_lowercase();
            let is_non_translatable = matches!(
                tag_name.as_str(),
                "script" | "style" | "code" | "pre" | "kbd" | "samp" | "var" | "svg"
            ) || lower_tag.contains("translate=\"no\"")
                || lower_tag.contains("translate='no'")
                || has_notranslate_class(&lower_tag);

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
                    let (next_tag, did_tx) =
                        translate_html_attr(&rewritten_tag, "content", &mut translate_fn)?;
                    if did_tx {
                        translated_count += 1;
                        rewritten_tag = next_tag;
                    }
                }
            } else if skip_depth == 0 && !is_non_translatable {
                for attr in ["alt", "title", "placeholder", "aria-label"] {
                    let (next_tag, did_tx) = translate_html_attr(&rewritten_tag, attr, &mut translate_fn)?;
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
                let tx = translate_fn(&decoded)?;
                let escaped = tx
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                out.push_str(lead);
                out.push_str(&escaped);
                out.push_str(trail);
                translated_count += 1;
            }
            i = next_lt;
        }
    }

    Ok((out, translated_count))
}

fn has_notranslate_class(lower_tag: &str) -> bool {
    if let Some(pos) = lower_tag.find("class=\"") {
        let rest = &lower_tag[pos + 7..];
        if let Some(end) = rest.find('"') {
            return rest[..end].split_whitespace().any(|c| c == "notranslate");
        }
    }
    false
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

fn find_html_attr_value_span(tag: &str, attr: &str) -> Option<(usize, usize, char)> {
    let lower = tag.to_ascii_lowercase();
    let target = attr.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search_from = 0usize;

    while let Some(rel) = lower[search_from..].find(&target) {
        let pos = search_from + rel;
        let boundary_ok = pos > 0 && bytes[pos - 1].is_ascii_whitespace();
        let after_name = pos + target.len();
        if boundary_ok && after_name < bytes.len() {
            let mut eq_idx = after_name;
            while eq_idx < bytes.len() && bytes[eq_idx].is_ascii_whitespace() {
                eq_idx += 1;
            }
            if eq_idx < bytes.len() && bytes[eq_idx] == b'=' {
                let mut q_idx = eq_idx + 1;
                while q_idx < bytes.len() && bytes[q_idx].is_ascii_whitespace() {
                    q_idx += 1;
                }
                if q_idx < bytes.len() && matches!(bytes[q_idx], b'"' | b'\'') {
                    let quote = bytes[q_idx] as char;
                    let val_start = q_idx + 1;
                    if let Some(end_rel) = tag[val_start..].find(quote) {
                        return Some((val_start, val_start + end_rel, quote));
                    }
                }
            }
        }
        search_from = pos + 1;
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
    translate_fn: &mut F,
) -> UtResult<(String, bool)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    if let Some((val_start, val_end, quote)) = find_html_attr_value_span(tag, attr) {
        let val = &tag[val_start..val_end];
        if !val.trim().is_empty() {
            let decoded = html_unescape_basic(val);
            let tx = translate_fn(&decoded)?;
            let mut escaped = tx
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
    let needle = format!("{attr}=\"");
    if let Some(pos) = tag.find(&needle) {
        let val_start = pos + needle.len();
        if let Some(end_rel) = tag[val_start..].find('"') {
            let mut out = String::with_capacity(tag.len() + value.len());
            out.push_str(&tag[..val_start]);
            out.push_str(value);
            out.push_str(&tag[val_start + end_rel..]);
            return out;
        }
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
        let (out, count) = translate_html_surgical(html, "ar", |s| Ok(format!("[ar] {s}"))).expect("html");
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
        let (out, count) = translate_html_surgical(html, "de", |s| Ok(format!("[de] {s}"))).expect("html");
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
        let (out, count) = translate_html_surgical(html, "de", |s| Ok(format!("[de] {s}"))).expect("html");
        assert_eq!(count, 1, "only <p>R&amp;D Report</p> should translate:\n{out}");
        assert!(out.contains("if (x < 10 && y > 2)"));
        assert!(out.contains("Must stay literal"));
        assert!(out.contains("<p>[de] R&amp;D Report</p>"), "must not double-escape &amp;: {out}");
    }
}
