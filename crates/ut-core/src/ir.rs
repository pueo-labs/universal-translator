use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::{ContentHash, sha256_str};

/// XLIFF 2.2-shaped inline tag categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlineTagKind {
    /// Paired code wrapping formatted or linked content (`<gN>...</gN>`).
    Paired,
    /// Atomic standalone placeholder (`<xN/>`): line break, tab, footnote ref, field, equation, variable.
    Placeholder,
    /// Split start code when formatting crosses segment boundaries.
    Start,
    /// Split end code paired with a `Start` code.
    End,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineTag {
    pub id: u32,
    pub kind: InlineTagKind,
    pub can_reorder: bool,
    pub can_copy: bool,
    pub can_delete: bool,
    pub original_data_ref: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum InlineToken {
    Text(String),
    Open(u32),
    Close(u32),
    Placeholder(u32),
}

/// Canonical segment representation isolating native markup in `original_data`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentIr {
    pub tokens: Vec<InlineToken>,
    pub tags: BTreeMap<u32, InlineTag>,
    pub original_data: BTreeMap<String, String>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TagValidationError {
    #[error("unclosed paired tag <g{0}>")]
    UnclosedTag(u32),
    #[error("unexpected closing tag </g{0}> (expected {1})")]
    MismatchedClose(u32, String),
    #[error("invented or unknown tag id {0}")]
    UnknownTagId(u32),
    #[error("missing required non-deletable tag id {0}")]
    MissingRequiredTag(u32),
    #[error("duplicated non-copyable tag id {0} ({1} occurrences)")]
    DuplicateNonCopyableTag(u32, usize),
    #[error("tag id {0} used with wrong kind (expected {1})")]
    WrongTagKind(u32, &'static str),
    #[error("illegal XML 1.0 control character U+{0:04X}")]
    IllegalXmlControlChar(u32),
    #[error("malformed tag syntax near '{0}'")]
    MalformedSyntax(String),
}

impl SegmentIr {
    pub fn plain(text: impl Into<String>) -> Self {
        let s = text.into();
        let tokens = if s.is_empty() {
            Vec::new()
        } else {
            vec![InlineToken::Text(s)]
        };
        Self {
            tokens,
            tags: BTreeMap::new(),
            original_data: BTreeMap::new(),
        }
    }

    /// Plain text with inline tags stripped (for QA, search, and normalization).
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for tok in &self.tokens {
            if let InlineToken::Text(t) = tok {
                out.push_str(t);
            }
        }
        out
    }

    /// Minimal wire representation (`<g1>...</g1>`, `<x2/>`) for local LLMs.
    pub fn to_wire_string(&self) -> String {
        let mut out = String::new();
        for tok in &self.tokens {
            match tok {
                InlineToken::Text(t) => out.push_str(t),
                InlineToken::Open(id) => out.push_str(&format!("<g{id}>")),
                InlineToken::Close(id) => out.push_str(&format!("</g{id}>")),
                InlineToken::Placeholder(id) => out.push_str(&format!("<x{id}/>")),
            }
        }
        out
    }

    /// Quick Text accepts explicit formatting tags without a backing Office document.
    /// Treat a source tag as required and unique, just like protected file markup.
    pub fn from_wire_input(wire: &str) -> Result<Self, Vec<TagValidationError>> {
        let tokens = Self::wire_tokens(wire);
        let mut tags = BTreeMap::new();
        for token in &tokens {
            let (id, kind) = match token {
                InlineToken::Open(id) => (*id, InlineTagKind::Paired),
                InlineToken::Placeholder(id) => (*id, InlineTagKind::Placeholder),
                _ => continue,
            };
            tags.insert(
                id,
                InlineTag {
                    id,
                    kind,
                    can_reorder: true,
                    can_copy: false,
                    can_delete: false,
                    original_data_ref: String::new(),
                    label: None,
                },
            );
        }
        let source = Self {
            tokens,
            tags,
            original_data: BTreeMap::new(),
        };
        source.validate_target(&source)?;
        Ok(source)
    }

    /// Parse LLM wire syntax (`<gN>`, `</gN>`, `<xN/>`) while preserving literal `<` text that is not a wire tag.
    pub fn parse_wire_output(&self, wire: &str) -> Result<SegmentIr, Vec<TagValidationError>> {
        let candidate = SegmentIr {
            tokens: Self::wire_tokens(wire),
            tags: self.tags.clone(),
            original_data: self.original_data.clone(),
        };

        self.validate_target(&candidate)?;
        Ok(candidate)
    }

    fn wire_tokens(wire: &str) -> Vec<InlineToken> {
        let mut tokens = Vec::new();
        let mut text_buf = String::new();
        let bytes = wire.as_bytes();
        let mut i = 0;

        while i < bytes.len() {
            if bytes[i] == b'<' {
                if let Some((tok, next_idx)) = try_parse_wire_tag(wire, i) {
                    if !text_buf.is_empty() {
                        tokens.push(InlineToken::Text(std::mem::take(&mut text_buf)));
                    }
                    tokens.push(tok);
                    i = next_idx;
                    continue;
                }
            }
            let ch = wire[i..].chars().next().unwrap_or('\0');
            text_buf.push(ch);
            i += ch.len_utf8();
        }
        if !text_buf.is_empty() {
            tokens.push(InlineToken::Text(text_buf));
        }

        tokens
    }

    /// Deterministically validate a translated candidate against this source IR's tag contract.
    pub fn validate_target(&self, candidate: &SegmentIr) -> Result<(), Vec<TagValidationError>> {
        let mut errors = Vec::new();
        let mut stack: Vec<u32> = Vec::new();
        let mut open_counts: BTreeMap<u32, usize> = BTreeMap::new();
        let mut placeholder_counts: BTreeMap<u32, usize> = BTreeMap::new();

        for tok in &candidate.tokens {
            match tok {
                InlineToken::Text(s) => {
                    for ch in s.chars() {
                        if is_illegal_xml10_char(ch as u32) {
                            errors.push(TagValidationError::IllegalXmlControlChar(ch as u32));
                        }
                    }
                }
                InlineToken::Open(id) => match self.tags.get(id) {
                    None => errors.push(TagValidationError::UnknownTagId(*id)),
                    Some(tag) if tag.kind != InlineTagKind::Paired => {
                        errors.push(TagValidationError::WrongTagKind(*id, "paired"));
                    }
                    Some(_) => {
                        stack.push(*id);
                        *open_counts.entry(*id).or_insert(0) += 1;
                    }
                },
                InlineToken::Close(id) => match self.tags.get(id) {
                    None => errors.push(TagValidationError::UnknownTagId(*id)),
                    Some(tag) if tag.kind != InlineTagKind::Paired => {
                        errors.push(TagValidationError::WrongTagKind(*id, "paired"));
                    }
                    Some(_) => match stack.pop() {
                        Some(top) if top == *id => {}
                        Some(top) => errors.push(TagValidationError::MismatchedClose(
                            *id,
                            format!("</g{top}>"),
                        )),
                        None => errors.push(TagValidationError::MismatchedClose(
                            *id,
                            "no open tag".to_string(),
                        )),
                    },
                },
                InlineToken::Placeholder(id) => match self.tags.get(id) {
                    None => errors.push(TagValidationError::UnknownTagId(*id)),
                    Some(tag) if tag.kind != InlineTagKind::Placeholder => {
                        errors.push(TagValidationError::WrongTagKind(*id, "placeholder"));
                    }
                    Some(_) => {
                        *placeholder_counts.entry(*id).or_insert(0) += 1;
                    }
                },
            }
        }

        for unclosed in stack.into_iter().rev() {
            errors.push(TagValidationError::UnclosedTag(unclosed));
        }

        // Check required tags and non-copyable uniqueness
        let mut present_ids: BTreeSet<u32> = BTreeSet::new();
        for (&id, &count) in &open_counts {
            present_ids.insert(id);
            if let Some(tag) = self.tags.get(&id) {
                if !tag.can_copy && count > 1 {
                    errors.push(TagValidationError::DuplicateNonCopyableTag(id, count));
                }
            }
        }
        for (&id, &count) in &placeholder_counts {
            present_ids.insert(id);
            if let Some(tag) = self.tags.get(&id) {
                if !tag.can_copy && count > 1 {
                    errors.push(TagValidationError::DuplicateNonCopyableTag(id, count));
                }
            }
        }

        for (&id, tag) in &self.tags {
            if !tag.can_delete && !present_ids.contains(&id) {
                errors.push(TagValidationError::MissingRequiredTag(id));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    pub fn normalized_hash(&self) -> ContentHash {
        let normalized = normalize_whitespace(&self.to_wire_string());
        sha256_str(&normalized)
    }
}

fn try_parse_wire_tag(s: &str, start: usize) -> Option<(InlineToken, usize)> {
    let rest = &s[start..];
    let (after, suffix, token): (&str, &str, fn(u32) -> InlineToken) =
        if let Some(after) = rest.strip_prefix("</g") {
            (after, ">", InlineToken::Close)
        } else if let Some(after) = rest.strip_prefix("<g") {
            (after, ">", InlineToken::Open)
        } else {
            (rest.strip_prefix("<x")?, "/>", InlineToken::Placeholder)
        };
    // Stop at the first non-digit. Repeated literal '<g' must stay linear.
    let end = after.bytes().take_while(u8::is_ascii_digit).count();
    let tail = after[end..].strip_prefix(suffix)?;
    Some((token(after[..end].parse().ok()?), s.len() - tail.len()))
}

pub fn is_illegal_xml10_char(cp: u32) -> bool {
    matches!(cp, 0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0xFFFE | 0xFFFF)
}

pub fn strip_illegal_xml10_chars(s: &str) -> (String, usize) {
    let mut removed = 0usize;
    let out: String = s
        .chars()
        .filter(|&c| {
            if is_illegal_xml10_char(c as u32) {
                removed += 1;
                false
            } else {
                true
            }
        })
        .collect();
    (out, removed)
}

pub fn normalize_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRole {
    DocumentBody,
    Heading,
    SlideTitle,
    SlideBody,
    TableCell,
    Header,
    Footer,
    Footnote,
    Endnote,
    SpeakerNotes,
    AltText,
    SpreadsheetCell,
    SubtitleCue,
    LocalizationString,
    MarkdownBlock,
    HtmlNode,
    PlainText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutofitMode {
    NoAutofit,
    NormAutofit,
    ShapeAutofit,
    Unspecified,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutBoxSpec {
    pub width_pt: f64,
    pub height_pt: f64,
    pub font_size_pt: f64,
    pub autofit: AutofitMode,
    pub is_vertical: bool,
}

impl LayoutBoxSpec {
    /// Deterministic structural hash for revision invalidation.
    pub fn digest(&self) -> ContentHash {
        sha256_str(&format!(
            "{:.2}|{:.2}|{:.2}|{:?}|{}",
            self.width_pt, self.height_pt, self.font_size_pt, self.autofit, self.is_vertical
        ))
    }
}

/// Exact structural locator pointing back to a slide, paragraph, cell, line, or timestamp.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Locator {
    pub part_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slide_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp_ms: Option<(u64, u64)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_anchor: Option<String>,
    pub display: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: String,
    pub locator: Locator,
    pub container_role: ContainerRole,
    pub ir: SegmentIr,
    pub source_plain: String,
    pub source_norm_hash: ContentHash,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev_seg_hash: Option<ContentHash>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_seg_hash: Option<ContentHash>,
    pub ice_double_hash: ContentHash,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_box: Option<LayoutBoxSpec>,
}

impl Segment {
    pub fn compute_context_hashes(segments: &mut [Segment]) {
        let hashes: Vec<ContentHash> = segments
            .iter()
            .map(|s| s.source_norm_hash.clone())
            .collect();
        for i in 0..segments.len() {
            let prev = if i > 0 {
                Some(hashes[i - 1].clone())
            } else {
                None
            };
            let next = if i + 1 < hashes.len() {
                Some(hashes[i + 1].clone())
            } else {
                None
            };
            let ice_input = format!(
                "{}|{}|{}|{:?}",
                prev.as_ref().map(|h| h.as_str()).unwrap_or("^"),
                hashes[i].as_str(),
                next.as_ref().map(|h| h.as_str()).unwrap_or("$"),
                segments[i].container_role
            );
            segments[i].prev_seg_hash = prev;
            segments[i].next_seg_hash = next;
            segments[i].ice_double_hash = sha256_str(&ice_input);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ir() -> SegmentIr {
        let mut tags = BTreeMap::new();
        tags.insert(
            1,
            InlineTag {
                id: 1,
                kind: InlineTagKind::Paired,
                can_reorder: true,
                can_copy: true,
                can_delete: false,
                original_data_ref: "r1".into(),
                label: Some("bold".into()),
            },
        );
        tags.insert(
            2,
            InlineTag {
                id: 2,
                kind: InlineTagKind::Placeholder,
                can_reorder: true,
                can_copy: false,
                can_delete: false,
                original_data_ref: "p2".into(),
                label: Some("slidenum".into()),
            },
        );
        SegmentIr {
            tokens: vec![
                InlineToken::Text("Click ".into()),
                InlineToken::Open(1),
                InlineToken::Text("Settings".into()),
                InlineToken::Close(1),
                InlineToken::Text(" on slide ".into()),
                InlineToken::Placeholder(2),
            ],
            tags,
            original_data: BTreeMap::new(),
        }
    }

    #[test]
    fn allows_valid_reordering_and_style_splitting() {
        let src = sample_ir();
        // Reorder placeholder before paired tag, and split copyable style tag (German separable verb pattern)
        let ok = src.parse_wire_output("Auf Folie <x2/> <g1>klicken</g1> Sie <g1>an</g1>");
        assert!(ok.is_ok(), "expected valid parse: {ok:?}");
    }

    #[test]
    fn rejects_missing_placeholder_and_duplicate_identity() {
        let src = sample_ir();
        let missing = src.parse_wire_output("<g1>Einstellungen</g1>");
        assert!(matches!(
            missing,
            Err(ref errs) if errs.contains(&TagValidationError::MissingRequiredTag(2))
        ));

        let dup_ph = src.parse_wire_output("<g1>Einstellungen</g1> <x2/> <x2/>");
        assert!(matches!(
            dup_ph,
            Err(ref errs) if errs.contains(&TagValidationError::DuplicateNonCopyableTag(2, 2))
        ));
    }

    #[test]
    fn preserves_literal_angle_brackets_that_are_not_wire_tags() {
        let src = SegmentIr::plain("Value < 10 and > 2");
        let parsed = src.parse_wire_output("Wert < 10 und > 2").expect("ok");
        assert_eq!(parsed.plain_text(), "Wert < 10 und > 2");
    }
}
