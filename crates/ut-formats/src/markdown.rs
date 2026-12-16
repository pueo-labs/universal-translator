use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use ut_core::UtResult;

/// Byte-span surgical Markdown translator (`pulldown-cmark` `into_offset_iter()`).
/// Preserves YAML/TOML frontmatter (including UTF-8 BOM), fenced & indented code blocks, inline `code`,
/// autolinks, link URLs, reference IDs, HTML blocks, and author formatting trivia untouched!
pub fn translate_markdown_surgical<F>(src: &str, mut translate_fn: F) -> UtResult<(String, usize)>
where
    F: FnMut(&str) -> UtResult<String>,
{
    // Skip leading UTF-8 BOM + YAML (`---`) or TOML (`+++`) frontmatter untouched
    let body_start = find_frontmatter_end(src);
    let body = &src[body_start..];

    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);

    let mut in_code_block = false;
    let mut in_html_block = false;
    let mut in_autolink = false;
    let mut patches: Vec<(usize, usize, String)> = Vec::new();

    for (event, range) in Parser::new_ext(body, opts).into_offset_iter() {
        match event {
            Event::Start(Tag::CodeBlock(_)) => in_code_block = true,
            Event::End(TagEnd::CodeBlock) => in_code_block = false,
            Event::Start(Tag::HtmlBlock) => in_html_block = true,
            Event::End(TagEnd::HtmlBlock) => in_html_block = false,
            Event::Start(Tag::Link {
                link_type: LinkType::Autolink | LinkType::Email,
                ..
            }) => in_autolink = true,
            Event::End(TagEnd::Link) => in_autolink = false,
            Event::Text(_) if !in_code_block && !in_html_block && !in_autolink => {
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
                let leading_ws = &raw_slice[..leading_ws_len];
                let trailing_ws = &raw_slice[raw_slice.len() - trailing_ws_len..];
                let core = raw_slice.trim();
                let translated = translate_fn(core)?;
                let replacement = format!("{leading_ws}{translated}{trailing_ws}");
                patches.push((
                    body_start + range.start,
                    body_start + range.end,
                    replacement,
                ));
            }
            _ => {}
        }
    }

    let count = patches.len();
    let out = apply_ranges(src, patches);
    Ok((out, count))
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
}
