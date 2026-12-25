use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use ut_core::UtResult;

use crate::localization::{CheckedTranslation, SegmentContext};

#[derive(Debug, Clone, PartialEq, Eq)]
enum MdStructEvent {
    StartHeading,
    EndHeading,
    StartLink(String),
    EndLink,
    StartImage(String),
    EndImage,
    StartCodeBlock,
    EndCodeBlock,
    StartHtmlBlock,
    EndHtmlBlock,
    StartList,
    EndList,
    StartItem,
    EndItem,
    StartBlockQuote,
    EndBlockQuote,
    StartTable,
    EndTable,
    StartEmphasis,
    EndEmphasis,
    StartStrong,
    EndStrong,
    Code(String),
    Html(String),
    InlineHtml(String),
    Rule,
    TaskListMarker(bool),
}

fn markdown_options() -> Options {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts
}

fn markdown_structure_signature(md: &str) -> Vec<MdStructEvent> {
    let mut sig = Vec::new();
    for event in Parser::new_ext(md, markdown_options()) {
        match event {
            Event::Start(Tag::Heading { .. }) => sig.push(MdStructEvent::StartHeading),
            Event::End(TagEnd::Heading(_)) => sig.push(MdStructEvent::EndHeading),
            Event::Start(Tag::Link { dest_url, .. }) => {
                sig.push(MdStructEvent::StartLink(dest_url.to_string()))
            }
            Event::End(TagEnd::Link) => sig.push(MdStructEvent::EndLink),
            Event::Start(Tag::Image { dest_url, .. }) => {
                sig.push(MdStructEvent::StartImage(dest_url.to_string()))
            }
            Event::End(TagEnd::Image) => sig.push(MdStructEvent::EndImage),
            Event::Start(Tag::CodeBlock(_)) => sig.push(MdStructEvent::StartCodeBlock),
            Event::End(TagEnd::CodeBlock) => sig.push(MdStructEvent::EndCodeBlock),
            Event::Start(Tag::HtmlBlock) => sig.push(MdStructEvent::StartHtmlBlock),
            Event::End(TagEnd::HtmlBlock) => sig.push(MdStructEvent::EndHtmlBlock),
            Event::Start(Tag::List(_)) => sig.push(MdStructEvent::StartList),
            Event::End(TagEnd::List(_)) => sig.push(MdStructEvent::EndList),
            Event::Start(Tag::Item) => sig.push(MdStructEvent::StartItem),
            Event::End(TagEnd::Item) => sig.push(MdStructEvent::EndItem),
            Event::Start(Tag::BlockQuote(_)) => sig.push(MdStructEvent::StartBlockQuote),
            Event::End(TagEnd::BlockQuote(_)) => sig.push(MdStructEvent::EndBlockQuote),
            Event::Start(Tag::Table(_)) => sig.push(MdStructEvent::StartTable),
            Event::End(TagEnd::Table) => sig.push(MdStructEvent::EndTable),
            Event::Start(Tag::Emphasis) => sig.push(MdStructEvent::StartEmphasis),
            Event::End(TagEnd::Emphasis) => sig.push(MdStructEvent::EndEmphasis),
            Event::Start(Tag::Strong) => sig.push(MdStructEvent::StartStrong),
            Event::End(TagEnd::Strong) => sig.push(MdStructEvent::EndStrong),
            Event::Code(c) => sig.push(MdStructEvent::Code(c.to_string())),
            Event::Html(h) => sig.push(MdStructEvent::Html(h.to_string())),
            Event::InlineHtml(h) => sig.push(MdStructEvent::InlineHtml(h.to_string())),
            Event::Rule => sig.push(MdStructEvent::Rule),
            Event::TaskListMarker(b) => sig.push(MdStructEvent::TaskListMarker(b)),
            _ => {}
        }
    }
    sig
}

pub fn span_preserves_markdown_inline(original: &str, candidate: &str) -> bool {
    if candidate.contains('\n') || candidate.contains('\r') {
        return false;
    }
    // Prefix with `p ` so leading numbers or symbols don't artificially trigger list/heading grammar inside a span.
    let orig_sig = markdown_structure_signature(&format!("p {original}"));
    let cand_sig = markdown_structure_signature(&format!("p {candidate}"));
    orig_sig == cand_sig
}

/// Byte-span surgical Markdown translator (`pulldown-cmark` `into_offset_iter()`).
/// Preserves YAML/TOML frontmatter (including UTF-8 BOM), fenced & indented code blocks, inline `code`,
/// autolinks, link URLs, reference IDs, HTML blocks, and author formatting trivia untouched!
pub fn translate_markdown_surgical<F>(src: &str, mut translate_fn: F) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    let (out, count, _) = translate_markdown_surgical_checked(src, |wire, _ctx| {
        Ok(CheckedTranslation::plain(translate_fn(wire)?))
    })?;
    Ok((out, count))
}

/// Context-aware, QA-checked surgical Markdown translator.
/// Tracks active section headings and rejects spans that inject extra Markdown/HTML syntax or alter
/// the parsed `pulldown-cmark` structural skeleton. Returns `(rendered, translated_count, structure_rejected_count)`.
pub fn translate_markdown_surgical_checked<F>(
    src: &str,
    mut translate_fn: F,
) -> UtResult<(String, usize, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    // Skip leading UTF-8 BOM + YAML (`---`) or TOML (`+++`) frontmatter untouched
    let body_start = find_frontmatter_end(src);
    let body = &src[body_start..];
    let opts = markdown_options();
    let baseline_sig = markdown_structure_signature(body);

    let mut in_code_block = false;
    let mut in_html_block = false;
    let mut in_autolink = false;
    let mut in_heading = false;
    let mut current_heading_buf = String::new();
    let mut active_heading: Option<String> = None;

    struct SpanSlice {
        abs_start: usize,
        abs_end: usize,
        leading_ws: String,
        trailing_ws: String,
        core: String,
        heading: Option<String>,
    }
    let mut spans = Vec::new();

    for (event, range) in Parser::new_ext(body, opts).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { .. }) => {
                in_heading = true;
                current_heading_buf.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                in_heading = false;
                let h = current_heading_buf.trim().to_string();
                if !h.is_empty() {
                    active_heading = Some(h);
                }
            }
            Event::Start(Tag::CodeBlock(_)) => in_code_block = true,
            Event::End(TagEnd::CodeBlock) => in_code_block = false,
            Event::Start(Tag::HtmlBlock) => in_html_block = true,
            Event::End(TagEnd::HtmlBlock) => in_html_block = false,
            Event::Start(Tag::Link {
                link_type: LinkType::Autolink | LinkType::Email,
                ..
            }) => in_autolink = true,
            Event::End(TagEnd::Link) => in_autolink = false,
            Event::Text(txt) if !in_code_block && !in_html_block && !in_autolink => {
                if in_heading {
                    current_heading_buf.push_str(&txt);
                }
                let raw_slice = &body[range.clone()];
                // Skip static-site shortcodes like `{{< ... >}}` or `{% ... %}`
                let trimmed = raw_slice.trim();
                if trimmed.is_empty()
                    || (trimmed.starts_with("{{<") && trimmed.ends_with(">}}"))
                    || (trimmed.starts_with("{%") && trimmed.ends_with("%}"))
                {
                    continue;
                }
                let leading_ws_len = raw_slice.len() - raw_slice.trim_start().len();
                let trailing_ws_len = raw_slice.len() - raw_slice.trim_end().len();
                spans.push(SpanSlice {
                    abs_start: body_start + range.start,
                    abs_end: body_start + range.end,
                    leading_ws: raw_slice[..leading_ws_len].to_string(),
                    trailing_ws: raw_slice[raw_slice.len() - trailing_ws_len..].to_string(),
                    core: trimmed.to_string(),
                    heading: if in_heading {
                        None
                    } else {
                        active_heading.clone()
                    },
                });
            }
            _ => {}
        }
    }

    let mut patches: Vec<(usize, usize, String)> = Vec::new();
    let mut structure_rejected = 0usize;

    for idx in 0..spans.len() {
        let span = &spans[idx];
        let next_source = spans.get(idx + 1).map(|s| s.core.clone());
        let ctx = SegmentContext {
            locator_hint: format!("md:bytes:{}..{}", span.abs_start, span.abs_end),
            translator_note: None,
            section_heading: span.heading.clone(),
            next_source,
        };
        let checked = translate_fn(&span.core, &ctx)?;
        if !checked.accepted {
            continue;
        }
        if !span_preserves_markdown_inline(&span.core, &checked.wire) {
            structure_rejected += 1;
            continue;
        }
        let replacement = format!("{}{}{}", span.leading_ws, checked.wire, span.trailing_ws);
        patches.push((span.abs_start, span.abs_end, replacement));
    }

    let mut out = apply_ranges(src, patches.clone());
    // Full-document structural guard: if combined patches altered any block/link skeleton, bisect offending patches out.
    if !patches.is_empty() && markdown_structure_signature(&out[body_start..]) != baseline_sig {
        let mut kept: Vec<(usize, usize, String)> = Vec::with_capacity(patches.len());
        for patch in patches {
            kept.push(patch);
            let test_doc = apply_ranges(src, kept.clone());
            if markdown_structure_signature(&test_doc[body_start..]) != baseline_sig {
                kept.pop();
                structure_rejected += 1;
            }
        }
        out = apply_ranges(src, kept.clone());
        return Ok((out, kept.len(), structure_rejected));
    }

    let count = patches.len();
    Ok((out, count, structure_rejected))
}

fn find_frontmatter_end(src: &str) -> usize {
    let bom_len = if src.starts_with('\u{FEFF}') { 3 } else { 0 };
    let trimmed = &src[bom_len..];
    for delim in ["---\n", "---\r\n", "+++\n", "+++\r\n"] {
        if let Some(rest) = trimmed.strip_prefix(delim) {
            let close_marker = &delim[..3];
            let mut offset = bom_len + delim.len();
            for line in rest.split_inclusive('\n') {
                offset += line.len();
                if line.trim() == close_marker {
                    return offset;
                }
            }
        }
    }
    0
}

fn apply_ranges(src: &str, mut patches: Vec<(usize, usize, String)>) -> String {
    if patches.is_empty() {
        return src.to_string();
    }
    patches.sort_by_key(|(s, e, _)| (*s, *e));
    let mut out = String::with_capacity(src.len() + 128);
    let mut cursor = 0usize;
    for (s, e, repl) in patches {
        if s < cursor || e > src.len() {
            continue;
        }
        out.push_str(&src[cursor..s]);
        out.push_str(&repl);
        cursor = e;
    }
    out.push_str(&src[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_preserves_frontmatter_code_blocks_inline_code_and_urls() {
        let md = "---\ntitle: Keep\nslug: my-post\n---\n\n# Welcome Home\n\nRun `cargo test` and visit [Docs](https://example.com/docs).\n\n```rust\nlet x = \"do not translate\";\n```\n";
        let (out, count) =
            translate_markdown_surgical(md, |s| Ok(format!("[de] {s}"))).expect("md");
        assert!(count >= 3);
        assert!(out.contains("slug: my-post"));
        assert!(out.contains("# [de] Welcome Home"));
        assert!(out.contains("`cargo test`"));
        assert!(out.contains("(https://example.com/docs)"));
        assert!(out.contains("let x = \"do not translate\";"));
    }

    #[test]
    fn markdown_structure_guard_rejects_injected_links_or_html() {
        let md = "# Guide\n\nOpen the report.";
        let (out, count, rejected) = translate_markdown_surgical_checked(md, |s, ctx| {
            if s.contains("Open") {
                assert_eq!(ctx.section_heading.as_deref(), Some("Guide"));
                Ok(CheckedTranslation::plain("[evil](https://evil.invalid)"))
            } else {
                Ok(CheckedTranslation::plain(format!("[de] {s}")))
            }
        })
        .expect("md checked");
        assert_eq!(count, 1);
        assert_eq!(rejected, 1);
        assert!(out.contains("# [de] Guide"));
        assert!(out.contains("Open the report."));
        assert!(!out.contains("evil.invalid"));
    }
}
