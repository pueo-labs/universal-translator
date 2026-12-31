//! Opt-in keyed JSON localization catalog parser, placeholder protector,
//! surgical byte-span patcher, and strict output verifier.
//!
//! Arbitrary JSON files are never translated automatically. Callers must opt in
//! explicitly (`--format json-catalog` / `localization-json`).
//!
//! Documented scope:
//! - Root MUST be a JSON object (`{ ... }`), valid RFC 8259 UTF-8 without duplicate keys.
//! - Nested JSON objects are traversed recursively in exact source key order.
//! - Non-empty, non-whitespace string leaf values inside objects are translatable unless
//!   marked `"translatable": false` in per-key context.
//! - Empty strings, whitespace-only strings, `"translatable": false` entries, and
//!   unrelated values (numbers, booleans, nulls, arrays) are preserved byte-for-byte.
//! - Key paths use collision-free RFC 6901 JSON Pointers (`/goal.start`, `/nav/save`,
//!   `/a~1b/c~0d`) so flat dotted keys and nested objects never collide.
//! - Placeholder drift, duplicate keys, or invalid JSON output are hard errors.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;
use ut_core::{
    ContainerRole, InlineTag, InlineTagKind, InlineToken, Locator, Segment, SegmentIr, UtError,
    UtResult, sha256_str,
};

use crate::localization::{
    CheckedTranslation, SegmentContext, cldr_plural_categories, find_matching_brace,
    find_printf_placeholders, is_icu_complex_arg, parse_icu_branches, split_icu_complex_arg,
};

/// Maximum JSON nesting depth allowed for untrusted localization catalogs.
const MAX_JSON_DEPTH: usize = 128;

/// Format mode identifier stored in receipts and saved job settings.
pub const JSON_CATALOG_FORMAT_LABEL: &str = "json_catalog";

/// Part path used in `ut_core::Locator` for keyed JSON catalog segments.
pub const JSON_CATALOG_PART_PATH: &str = "json-catalog";

/// Returns true when the caller explicitly opted into keyed JSON localization catalog mode.
pub fn is_json_catalog_mode(format_mode: Option<&str>) -> bool {
    format_mode.is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "json-catalog" | "json_catalog" | "localization-json" | "localization_json"
        )
    })
}

/// Validate an optional `--format` CLI override for file inspect/translate/review.
pub fn normalize_file_format_mode(raw: Option<&str>) -> UtResult<Option<String>> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if is_json_catalog_mode(Some(val)) {
        return Ok(Some("json-catalog".to_string()));
    }
    Err(UtError::Usage(format!(
        "Unsupported --format '{val}'. Expected 'json-catalog' (or alias 'localization-json')."
    )))
}

/// Encode a sequence of decoded JSON object keys as an RFC 6901 JSON Pointer.
pub fn encode_json_pointer(path: &[String]) -> String {
    let mut out = String::new();
    for seg in path {
        out.push('/');
        for ch in seg.chars() {
            match ch {
                '~' => out.push_str("~0"),
                '/' => out.push_str("~1"),
                _ => out.push(ch),
            }
        }
    }
    out
}

/// Per-key UI context supplied via an optional JSON sidecar (`--context <file.json>`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogKeyContext {
    /// UI role or slot kind, e.g. `button`, `status`, `warning`, `label`, `heading`, `tooltip`.
    #[serde(default, alias = "kind")]
    pub role: Option<String>,
    /// Translator disambiguation note for this specific key.
    #[serde(default, alias = "description")]
    pub note: Option<String>,
    /// Optional character budget (measured in Unicode grapheme clusters).
    #[serde(default)]
    pub max_chars: Option<usize>,
    /// Set to `false` to preserve this key's source bytes verbatim without translation.
    #[serde(default)]
    pub translatable: Option<bool>,
}

impl CatalogKeyContext {
    pub fn is_translatable(&self) -> bool {
        self.translatable.unwrap_or(true)
    }

    fn normalized_role(&self) -> Option<&str> {
        self.role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn normalized_note(&self) -> Option<&str> {
        self.note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

/// Collection of per-key context entries indexed by RFC 6901 pointer or flat key name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogContextMap {
    pub entries: BTreeMap<String, CatalogKeyContext>,
}

impl CatalogContextMap {
    /// Strictly parse a JSON object mapping key paths to `CatalogKeyContext`,
    /// refusing duplicate keys, non-object roots, invalid JSON, or invalid budgets.
    pub fn from_json_str(raw: &str) -> UtResult<Self> {
        validate_json_object_no_duplicates(raw, "context")?;
        let entries: BTreeMap<String, CatalogKeyContext> =
            serde_json::from_str(raw).map_err(|e| UtError::UnsupportedInput {
                code: "INVALID_JSON_CONTEXT".into(),
                message: format!("Invalid JSON catalog context file: {e}"),
            })?;
        for (key, ctx) in &entries {
            if let Some(budget) = ctx.max_chars
                && budget == 0
            {
                return Err(UtError::Usage(format!(
                    "Context max_chars for key '{key}' must be at least 1."
                )));
            }
            if let Some(role) = ctx.role.as_deref() {
                if role.chars().any(|c| c.is_control()) {
                    return Err(UtError::Usage(format!(
                        "Context role for key '{key}' must not contain control characters."
                    )));
                }
                if role.trim().len() > 64 {
                    return Err(UtError::Usage(format!(
                        "Context role for key '{key}' exceeded 64-byte limit."
                    )));
                }
            }
            if let Some(note) = ctx.note.as_deref()
                && note
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t')
            {
                return Err(UtError::Usage(format!(
                    "Context note for key '{key}' contains illegal control characters."
                )));
            }
        }
        Ok(Self { entries })
    }

    /// Resolve per-key context using strict priority:
    /// 1. Exact RFC 6901 pointer (`/goal.start` or `/nav/save`)
    /// 2. Exact top-level flat key (`goal.start`) when depth is 1
    /// 3. Joined dotted path (`nav.save`) when depth > 1 and no literal flat key collides with it
    pub fn resolve<'a>(
        &'a self,
        entry: &JsonCatalogEntry,
        flat_keys: &HashSet<&str>,
    ) -> Option<&'a CatalogKeyContext> {
        if let Some(ctx) = self.entries.get(&entry.pointer) {
            return Some(ctx);
        }
        if entry.path.len() == 1 {
            if let Some(ctx) = self.entries.get(&entry.path[0]) {
                return Some(ctx);
            }
        } else {
            let dotted = entry.path.join(".");
            if !flat_keys.contains(dotted.as_str())
                && let Some(ctx) = self.entries.get(&dotted)
            {
                return Some(ctx);
            }
        }
        None
    }

    /// Lookup context directly by RFC 6901 pointer or flat key when reviewing/retrying one segment.
    pub fn get_by_pointer(&self, pointer: &str) -> Option<&CatalogKeyContext> {
        if let Some(ctx) = self.entries.get(pointer) {
            return Some(ctx);
        }
        if let Some(stripped) = pointer.strip_prefix('/') {
            let unescaped = stripped.replace("~1", "/").replace("~0", "~");
            if let Some(ctx) = self.entries.get(&unescaped) {
                return Some(ctx);
            }
            if !stripped.contains('/') {
                return None;
            }
            let dotted = stripped
                .split('/')
                .map(|seg| seg.replace("~1", "/").replace("~0", "~"))
                .collect::<Vec<_>>()
                .join(".");
            if let Some(ctx) = self.entries.get(&dotted) {
                return Some(ctx);
            }
        }
        None
    }
}

/// Format a stable, reviewer-friendly locator string showing key path and context metadata.
pub fn format_catalog_locator_display(pointer: &str, ctx: Option<&CatalogKeyContext>) -> String {
    let mut tags = Vec::new();
    if let Some(c) = ctx {
        if let Some(role) = c.normalized_role() {
            tags.push(role.to_string());
        }
        if let Some(max) = c.max_chars {
            tags.push(format!("max {max} chars"));
        }
    }
    if tags.is_empty() {
        pointer.to_string()
    } else {
        format!("{pointer} [{}]", tags.join(", "))
    }
}

/// Format a concise translator note containing key path, UI role, character budget, and note.
pub fn format_catalog_translator_note(pointer: &str, ctx: Option<&CatalogKeyContext>) -> String {
    let mut parts = vec![format!("Key: {pointer}")];
    if let Some(c) = ctx {
        if let Some(role) = c.normalized_role() {
            parts.push(format!("Role: {role}"));
        }
        if let Some(max) = c.max_chars {
            parts.push(format!("Max chars: {max}"));
        }
        if let Some(note) = c.normalized_note() {
            parts.push(format!("Note: {note}"));
        }
    }
    parts.join(" | ")
}

/// A single string leaf entry parsed from a keyed JSON localization catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonCatalogEntry {
    /// Collision-free RFC 6901 JSON Pointer (e.g. `/goal.start`, `/nav/save`).
    pub pointer: String,
    /// Decoded object key path from root to leaf.
    pub path: Vec<String>,
    /// Decoded string value.
    pub value: String,
    /// Exact byte span of the JSON string literal (including quotes) in the source text.
    pub value_span: Range<usize>,
    /// True when the decoded value is empty or whitespace-only.
    pub is_empty_or_ws: bool,
    /// True when the value contains a complex ICU block (`plural`, `select`, `selectordinal`).
    pub is_complex_icu: bool,
}

/// Parsed representation of a strict keyed JSON localization catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonCatalogDocument {
    pub entries: Vec<JsonCatalogEntry>,
    pub unrelated_value_count: usize,
    pub empty_string_count: usize,
}

impl JsonCatalogDocument {
    /// Set of top-level keys (depth 1) used to avoid flat-vs-nested context collisions.
    pub fn flat_top_level_keys(&self) -> HashSet<&str> {
        self.entries
            .iter()
            .filter(|e| e.path.len() == 1)
            .map(|e| e.path[0].as_str())
            .collect()
    }

    /// Count translatable entries given an optional per-key context map.
    pub fn translatable_count(&self, ctx_map: Option<&CatalogContextMap>) -> usize {
        let flat = self.flat_top_level_keys();
        self.entries
            .iter()
            .filter(|e| {
                !e.is_empty_or_ws
                    && ctx_map
                        .and_then(|m| m.resolve(e, &flat))
                        .is_none_or(CatalogKeyContext::is_translatable)
            })
            .count()
    }

    /// Join translatable string values for source language detection (`--from auto`),
    /// ignoring JSON key names and stripping protected placeholders so ASCII variable names
    /// like `{level}` never skew non-Latin (e.g. Japanese) language detection.
    pub fn translatable_sample_text(
        &self,
        ctx_map: Option<&CatalogContextMap>,
        max_bytes: usize,
    ) -> String {
        let flat = self.flat_top_level_keys();
        let mut out = String::new();
        for e in &self.entries {
            if e.is_empty_or_ws {
                continue;
            }
            if let Some(ctx) = ctx_map.and_then(|m| m.resolve(e, &flat))
                && !ctx.is_translatable()
            {
                continue;
            }
            let stripped = strip_placeholders_for_detection(&e.value);
            let trimmed = stripped.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(trimmed);
            if out.len() >= max_bytes {
                break;
            }
        }
        out
    }
}

fn strip_placeholders_for_detection(value: &str) -> String {
    let masks = find_catalog_placeholders(value, false);
    if masks.is_empty() {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut last = 0usize;
    for (range, _) in masks {
        if range.start > last {
            out.push_str(&value[last..range.start]);
        }
        out.push(' ');
        last = range.end;
    }
    if last < value.len() {
        out.push_str(&value[last..]);
    }
    out
}

/// Strictly parse an RFC 8259 JSON localization catalog with a root object,
/// rejecting duplicate keys at every nesting level and capturing exact string spans.
pub fn parse_json_catalog_strict(src: &str) -> UtResult<JsonCatalogDocument> {
    let mut parser = StrictJsonParser::new(src, true);
    parser.skip_ws();
    if parser.peek() != Some(b'{') {
        return Err(UtError::UnsupportedInput {
            code: "INVALID_JSON_CATALOG".into(),
            message: "Keyed JSON localization catalog must have a top-level JSON object '{...}'."
                .into(),
        });
    }
    let mut path = Vec::new();
    parser.parse_object(&mut path, true, 0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(UtError::UnsupportedInput {
            code: "INVALID_JSON_CATALOG".into(),
            message: format!(
                "Unexpected trailing content after root JSON object at byte offset {}.",
                parser.pos
            ),
        });
    }
    Ok(JsonCatalogDocument {
        entries: parser.entries,
        unrelated_value_count: parser.unrelated_value_count,
        empty_string_count: parser.empty_string_count,
    })
}

/// Validate that a JSON string is a valid RFC 8259 object with zero duplicate keys.
fn validate_json_object_no_duplicates(src: &str, label: &str) -> UtResult<()> {
    let mut parser = StrictJsonParser::new(src, false);
    parser.skip_ws();
    if parser.peek() != Some(b'{') {
        return Err(UtError::UnsupportedInput {
            code: "INVALID_JSON_CONTEXT".into(),
            message: format!("JSON {label} file must have a top-level JSON object '{{...}}'."),
        });
    }
    let mut path = Vec::new();
    parser.parse_object(&mut path, false, 0)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(UtError::UnsupportedInput {
            code: "INVALID_JSON_CONTEXT".into(),
            message: format!(
                "Unexpected trailing content in JSON {label} file at byte offset {}.",
                parser.pos
            ),
        });
    }
    Ok(())
}

struct StrictJsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    is_catalog: bool,
    entries: Vec<JsonCatalogEntry>,
    unrelated_value_count: usize,
    empty_string_count: usize,
}

impl<'a> StrictJsonParser<'a> {
    fn new(src: &'a str, is_catalog: bool) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            is_catalog,
            entries: Vec::new(),
            unrelated_value_count: 0,
            empty_string_count: 0,
        }
    }

    fn invalid(&self, msg: impl Into<String>) -> UtError {
        UtError::UnsupportedInput {
            code: if self.is_catalog {
                "INVALID_JSON_CATALOG".into()
            } else {
                "INVALID_JSON_CONTEXT".into()
            },
            message: msg.into(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn expect_byte(&mut self, expected: u8) -> UtResult<()> {
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(other) => Err(self.invalid(format!(
                "Expected '{}' but found '{}' at byte offset {}.",
                expected as char, other as char, self.pos
            ))),
            None => Err(self.invalid(format!(
                "Unexpected end of JSON input (expected '{}') at byte offset {}.",
                expected as char, self.pos
            ))),
        }
    }

    fn parse_object(
        &mut self,
        path: &mut Vec<String>,
        collect_entries: bool,
        depth: usize,
    ) -> UtResult<()> {
        if depth >= MAX_JSON_DEPTH {
            return Err(self.invalid(format!(
                "JSON nesting exceeded safety limit of {MAX_JSON_DEPTH} levels."
            )));
        }
        self.expect_byte(b'{')?;
        self.skip_ws();
        let mut seen_keys: HashSet<String> = HashSet::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.invalid(format!(
                    "Expected JSON object key string at byte offset {}.",
                    self.pos
                )));
            }
            let (key, _) = self.parse_string()?;
            if !seen_keys.insert(key.clone()) {
                let parent = if path.is_empty() {
                    "/".to_string()
                } else {
                    encode_json_pointer(path)
                };
                return Err(UtError::UnsupportedInput {
                    code: "DUPLICATE_JSON_KEY".into(),
                    message: format!("Duplicate JSON key '{key}' under '{parent}'."),
                });
            }
            self.skip_ws();
            self.expect_byte(b':')?;
            self.skip_ws();
            path.push(key);
            self.parse_value(path, collect_entries, depth + 1)?;
            path.pop();
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(self.invalid(format!(
                            "Trailing comma in JSON object at byte offset {}.",
                            self.pos
                        )));
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => {
                    return Err(self.invalid(format!(
                        "Expected ',' or '}}' in JSON object at byte offset {}.",
                        self.pos
                    )));
                }
            }
        }
    }

    fn parse_array(&mut self, path: &mut Vec<String>, depth: usize) -> UtResult<()> {
        if depth >= MAX_JSON_DEPTH {
            return Err(self.invalid(format!(
                "JSON nesting exceeded safety limit of {MAX_JSON_DEPTH} levels."
            )));
        }
        self.expect_byte(b'[')?;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(());
        }
        let mut idx = 0usize;
        loop {
            self.skip_ws();
            path.push(idx.to_string());
            self.parse_value(path, false, depth + 1)?;
            path.pop();
            idx += 1;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        return Err(self.invalid(format!(
                            "Trailing comma in JSON array at byte offset {}.",
                            self.pos
                        )));
                    }
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(());
                }
                _ => {
                    return Err(self.invalid(format!(
                        "Expected ',' or ']' in JSON array at byte offset {}.",
                        self.pos
                    )));
                }
            }
        }
    }

    fn parse_value(
        &mut self,
        path: &mut Vec<String>,
        collect_entries: bool,
        depth: usize,
    ) -> UtResult<()> {
        match self.peek() {
            Some(b'{') => self.parse_object(path, collect_entries, depth),
            Some(b'[') => {
                if collect_entries {
                    self.unrelated_value_count += 1;
                }
                self.parse_array(path, depth)
            }
            Some(b'"') => {
                let (value, span) = self.parse_string()?;
                if collect_entries {
                    let is_empty_or_ws = value.trim().is_empty();
                    if is_empty_or_ws {
                        self.empty_string_count += 1;
                    }
                    let is_complex_icu = !is_empty_or_ws && is_complex_icu_message(&value);
                    self.entries.push(JsonCatalogEntry {
                        pointer: encode_json_pointer(path),
                        path: path.clone(),
                        value,
                        value_span: span,
                        is_empty_or_ws,
                        is_complex_icu,
                    });
                }
                Ok(())
            }
            Some(b't') => {
                self.expect_literal(b"true")?;
                if collect_entries {
                    self.unrelated_value_count += 1;
                }
                Ok(())
            }
            Some(b'f') => {
                self.expect_literal(b"false")?;
                if collect_entries {
                    self.unrelated_value_count += 1;
                }
                Ok(())
            }
            Some(b'n') => {
                self.expect_literal(b"null")?;
                if collect_entries {
                    self.unrelated_value_count += 1;
                }
                Ok(())
            }
            Some(b'-' | b'0'..=b'9') => {
                self.parse_number()?;
                if collect_entries {
                    self.unrelated_value_count += 1;
                }
                Ok(())
            }
            Some(other) => Err(self.invalid(format!(
                "Unexpected token '{}' in JSON at byte offset {}.",
                other as char, self.pos
            ))),
            None => Err(self.invalid("Unexpected end of JSON input while parsing value.")),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> UtResult<()> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(self.invalid(format!("Invalid JSON literal at byte offset {}.", self.pos)))
        }
    }

    fn parse_number(&mut self) -> UtResult<()> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.invalid(format!(
                        "Invalid leading zero in JSON number at byte offset {start}."
                    )));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => {
                return Err(self.invalid(format!("Invalid JSON number at byte offset {start}.")));
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.invalid(format!(
                    "Invalid fractional JSON number at byte offset {start}."
                )));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.invalid(format!(
                    "Invalid exponent in JSON number at byte offset {start}."
                )));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(())
    }

    fn parse_string(&mut self) -> UtResult<(String, Range<usize>)> {
        let start = self.pos;
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok((out, start..self.pos));
                }
                b'\\' => {
                    self.pos += 1;
                    let esc = self.peek().ok_or_else(|| {
                        self.invalid(format!(
                            "Unterminated escape sequence in JSON string at byte offset {}.",
                            self.pos
                        ))
                    })?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // High surrogate must be followed by `\uXXXX` low surrogate.
                                if !self.bytes[self.pos..].starts_with(b"\\u") {
                                    return Err(self.invalid(format!(
                                        "Unpaired high Unicode surrogate \\u{code:04X} at byte offset {}.",
                                        self.pos
                                    )));
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(self.invalid(format!(
                                        "Invalid low Unicode surrogate \\u{low:04X} at byte offset {}.",
                                        self.pos
                                    )));
                                }
                                let scalar = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                                let ch = char::from_u32(scalar).ok_or_else(|| {
                                    self.invalid("Invalid surrogate pair in JSON string.")
                                })?;
                                out.push(ch);
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err(self.invalid(format!(
                                    "Unpaired low Unicode surrogate \\u{code:04X} at byte offset {}.",
                                    self.pos
                                )));
                            } else {
                                let ch = char::from_u32(code as u32).ok_or_else(|| {
                                    self.invalid("Invalid Unicode scalar in JSON string.")
                                })?;
                                out.push(ch);
                            }
                        }
                        other => {
                            return Err(self.invalid(format!(
                                "Invalid escape '\\{}' in JSON string at byte offset {}.",
                                other as char, self.pos
                            )));
                        }
                    }
                }
                0x00..=0x1F => {
                    return Err(self.invalid(format!(
                        "Unescaped control character 0x{b:02X} in JSON string at byte offset {}.",
                        self.pos
                    )));
                }
                _ => {
                    let ch = self.src[self.pos..]
                        .chars()
                        .next()
                        .ok_or_else(|| self.invalid("Unexpected end of UTF-8 JSON string."))?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
        Err(self.invalid(format!(
            "Unterminated JSON string starting at byte offset {start}."
        )))
    }

    fn parse_hex4(&mut self) -> UtResult<u16> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.invalid(format!(
                "Truncated \\uXXXX escape at byte offset {}.",
                self.pos
            )));
        }
        let slice = &self.src[self.pos..self.pos + 4];
        let val = u16::from_str_radix(slice, 16).map_err(|_| {
            self.invalid(format!(
                "Invalid hex escape '\\u{slice}' at byte offset {}.",
                self.pos
            ))
        })?;
        self.pos += 4;
        Ok(val)
    }
}

/// Encode a Rust string as a valid RFC 8259 JSON string literal (including surrounding quotes),
/// preserving valid UTF-8 Unicode directly and escaping quotes, backslashes, and control chars.
pub fn encode_json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Returns true if a message contains a complex ICU block (`plural`, `select`, or `selectordinal`).
pub fn is_complex_icu_message(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(close) = find_matching_brace(src, i)
        {
            let inner = &src[i + 1..close];
            if is_icu_complex_arg(inner) {
                return true;
            }
            i = close + 1;
            continue;
        }
        i += 1;
    }
    false
}

/// Detect all localization placeholders in a keyed JSON catalog string without false-triggering
/// on ordinary prose percentages (`"20% discount"`), currencies (`"$10.50"`, `"US$1"`), or
/// math comparisons (`"a < b && c > d"`).
///
/// Supported families:
/// - Mustache / Handlebars / i18next / Vue: `{{{raw}}}`, `{{name}}`, `{{ user.name }}`
/// - Ruby / `rust-i18n`: `%{name}`
/// - JavaScript / shell template: `${name}`, `${0}`
/// - Printf / POSIX positional / Python named / Objective-C: `%s`, `%1$s`, `%(user)s`, `%@`, `%%`
/// - Single-brace / Rust `format!` / Fluent / simple ICU: `{level}`, `{0}`, `{}`, `{level:?}`,
///   `{user.name}`, `{count, number}`, `{date, date, short}`, `{ $var }`
/// - Chrome i18n named & positional: `$NAME$`, `$1`..`$9`
/// - Inline HTML / rich-text / react-i18next indexed tags: `<b>`, `</b>`, `<br/>`, `<a href="...">`, `<0>`, `</0>`
/// - ICU plural `#` when `mask_hash` is true
pub fn find_catalog_placeholders(text: &str, mask_hash: bool) -> Vec<(Range<usize>, String)> {
    let bytes = text.as_bytes();
    let mut masks = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let rest = &text[i..];
        // 1. Triple braces {{{...}}}
        if rest.starts_with("{{{")
            && let Some(end_rel) = rest[3..].find("}}}")
        {
            let inner = &rest[3..3 + end_rel];
            if !inner.trim().is_empty() && !inner.contains(['{', '}', '\n', '\r']) {
                let end = i + 3 + end_rel + 3;
                masks.push((i..end, text[i..end].to_string()));
                i = end;
                continue;
            }
        }
        // 2. Double braces {{...}}
        if rest.starts_with("{{")
            && let Some(end_rel) = rest[2..].find("}}")
        {
            let inner = &rest[2..2 + end_rel];
            if !inner.trim().is_empty() && !inner.contains(['{', '}', '\n', '\r']) {
                let end = i + 2 + end_rel + 2;
                masks.push((i..end, text[i..end].to_string()));
                i = end;
                continue;
            }
        }
        // 3. Ruby / rust-i18n %{...}
        if rest.starts_with("%{")
            && let Some(close) = find_matching_brace(text, i + 1)
        {
            let inner = &text[i + 2..close];
            if !inner.trim().is_empty()
                && !inner.contains(['\n', '\r'])
                && is_brace_placeholder_inner(inner)
            {
                let end = close + 1;
                masks.push((i..end, text[i..end].to_string()));
                i = end;
                continue;
            }
        }
        // 4. JS / template ${...}
        if rest.starts_with("${")
            && let Some(close) = find_matching_brace(text, i + 1)
        {
            let inner = &text[i + 2..close];
            if !inner.trim().is_empty() && !inner.contains(['\n', '\r']) {
                let end = close + 1;
                masks.push((i..end, text[i..end].to_string()));
                i = end;
                continue;
            }
        }
        // 5. Printf / POSIX / Python named / Objective-C / %%
        if bytes[i] == b'%'
            && let Some(end) = match_printf_at(text, i)
        {
            masks.push((i..end, text[i..end].to_string()));
            i = end;
            continue;
        }
        // 6. Single-brace placeholders {level}, {0}, {}, {level:?}, {count, number}, { $var }
        if bytes[i] == b'{'
            && let Some(close) = find_matching_brace(text, i)
        {
            let inner = &text[i + 1..close];
            if !inner.contains(['\n', '\r']) && is_brace_placeholder_inner(inner) {
                let end = close + 1;
                masks.push((i..end, text[i..end].to_string()));
                i = end;
                continue;
            }
        }
        // 7. Chrome $NAME$ and positional $1..$9 (excluding currency like $10, $1.50, $1,000, US$1)
        if bytes[i] == b'$' {
            if let Some(end) = match_chrome_named_dollar_at(text, i) {
                masks.push((i..end, text[i..end].to_string()));
                i = end;
                continue;
            }
            if is_positional_dollar_at(bytes, i) {
                let end = i + 2;
                masks.push((i..end, text[i..end].to_string()));
                i = end;
                continue;
            }
        }
        // 8. Inline HTML / rich-text / indexed tags (<b>, </a>, <br/>, <a href="...">, <0>, </0>)
        if bytes[i] == b'<'
            && let Some(end) = match_inline_html_tag_at(text, i)
        {
            masks.push((i..end, text[i..end].to_string()));
            i = end;
            continue;
        }
        // 9. ICU plural `#`
        if mask_hash && bytes[i] == b'#' {
            masks.push((i..i + 1, "#".to_string()));
            i += 1;
            continue;
        }

        let ch = rest.chars().next().unwrap_or('\0');
        i += ch.len_utf8().max(1);
    }
    masks
}

fn match_printf_at(text: &str, start: usize) -> Option<usize> {
    let sub = &text[start..];
    let found = find_printf_placeholders(sub);
    found
        .first()
        .and_then(|(range, _)| (range.start == 0).then_some(start + range.end))
}

fn is_brace_placeholder_inner(inner: &str) -> bool {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        // Rust `format!` positional `{}`
        return inner.is_empty();
    }
    // Rust anonymous format specifiers like `{:.2}` or `{:?}`
    if let Some(spec) = trimmed.strip_prefix(':') {
        return !spec.is_empty()
            && !spec
                .chars()
                .any(|c| c.is_whitespace() || c == '{' || c == '}');
    }
    // Simple ICU argument `{var, type}` or `{var, type, style}`
    if trimmed.contains(',') {
        let mut parts = trimmed.splitn(3, ',');
        let var = parts.next().unwrap_or("").trim();
        let kind = parts.next().unwrap_or("").trim();
        let valid_var = !var.is_empty()
            && var
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'));
        return valid_var
            && matches!(
                kind,
                "number" | "date" | "time" | "spellout" | "ordinal" | "duration"
            );
    }
    // Identifier, dotted path, integer index, Fluent `$var`/`-term`, optional Rust `:spec`
    let (head, maybe_spec) = match trimmed.split_once(':') {
        Some((h, s)) => (h.trim_end(), Some(s)),
        None => (trimmed, None),
    };
    if let Some(spec) = maybe_spec
        && (spec.is_empty()
            || spec
                .chars()
                .any(|c| c.is_whitespace() || c == '{' || c == '}'))
    {
        return false;
    }
    let core = head
        .strip_prefix('$')
        .or_else(|| head.strip_prefix('-'))
        .unwrap_or(head);
    !core.is_empty()
        && core
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn match_chrome_named_dollar_at(text: &str, i: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(i) != Some(&b'$') {
        return None;
    }
    let first = *bytes.get(i + 1)?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut j = i + 2;
    while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'$') && j >= i + 2 {
        Some(j + 1)
    } else {
        None
    }
}

fn is_positional_dollar_at(bytes: &[u8], i: usize) -> bool {
    if bytes.get(i) != Some(&b'$') {
        return false;
    }
    if i > 0 {
        let prev = bytes[i - 1];
        if prev.is_ascii_alphanumeric() || prev == b'$' {
            return false;
        }
    }
    let Some(&digit) = bytes.get(i + 1) else {
        return false;
    };
    if !(b'1'..=b'9').contains(&digit) {
        return false;
    }
    match bytes.get(i + 2).copied() {
        Some(b'0'..=b'9') => false,
        Some(b'k' | b'K' | b'm' | b'M' | b'b' | b'B') => false,
        Some(b'.' | b',') if matches!(bytes.get(i + 3), Some(b'0'..=b'9')) => false,
        _ => true,
    }
}

fn match_inline_html_tag_at(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'<') {
        return None;
    }
    let mut i = start + 1;
    let is_closing = if bytes.get(i) == Some(&b'/') {
        i += 1;
        true
    } else {
        false
    };
    let name_start = i;
    match bytes.get(i).copied() {
        Some(b) if b.is_ascii_alphabetic() => {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b':' | b'_'))
            {
                i += 1;
            }
        }
        Some(b) if b.is_ascii_digit() => {
            // react-i18next indexed tags like `<0>`, `</0>`, `<1/>`
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        }
        _ => return None,
    }
    if i == name_start {
        return None;
    }
    // Parse optional attributes (only allowed on opening/self-closing tags)
    loop {
        let ws_start = i;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
        if bytes.get(i) == Some(&b'>') {
            return Some(i + 1);
        }
        if !is_closing && bytes.get(i) == Some(&b'/') && bytes.get(i + 1) == Some(&b'>') {
            return Some(i + 2);
        }
        if is_closing || i == ws_start || i >= bytes.len() {
            return None;
        }
        // Attribute name
        let attr_start = i;
        if !(bytes[i].is_ascii_alphabetic() || matches!(bytes[i], b'_' | b':')) {
            return None;
        }
        i += 1;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b':' | b'.'))
        {
            i += 1;
        }
        if i == attr_start {
            return None;
        }
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
        if bytes.get(i) == Some(&b'=') {
            i += 1;
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
                i += 1;
            }
            match bytes.get(i).copied() {
                Some(q @ (b'"' | b'\'')) => {
                    i += 1;
                    while i < bytes.len() && bytes[i] != q {
                        if matches!(bytes[i], b'\n' | b'\r') {
                            return None;
                        }
                        i += 1;
                    }
                    if bytes.get(i) != Some(&q) {
                        return None;
                    }
                    i += 1;
                }
                Some(_) => {
                    let val_start = i;
                    while i < bytes.len()
                        && !matches!(
                            bytes[i],
                            b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'<' | b'"' | b'\'' | b'=' | b'`'
                        )
                    {
                        i += 1;
                    }
                    if i == val_start {
                        return None;
                    }
                }
                None => return None,
            }
        }
    }
}

fn max_wire_placeholder_id(text: &str) -> u32 {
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

fn find_wire_placeholder_tokens(text: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    let mut cursor = 0usize;
    while let Some(rel) = text[cursor..].find("<x") {
        let tag_start = cursor + rel;
        let digits_start = tag_start + 2;
        if let Some(end_rel) = text[digits_start..].find("/>") {
            let digits = &text[digits_start..digits_start + end_rel];
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                let tok = &text[tag_start..digits_start + end_rel + 2];
                *counts.entry(tok.to_string()).or_insert(0) += 1;
                cursor = digits_start + end_rel + 2;
                continue;
            }
        }
        cursor = tag_start + 2;
    }
    counts
}

/// Build a canonical `SegmentIr` for a non-complex JSON catalog entry, isolating every
/// protected placeholder in `original_data` behind `<xN/>` tokens.
pub fn build_catalog_segment_ir(value: &str, is_complex_icu: bool) -> SegmentIr {
    if is_complex_icu {
        return SegmentIr::plain(value);
    }
    let masks = find_catalog_placeholders(value, false);
    if masks.is_empty() {
        return SegmentIr::plain(value);
    }
    let start_id = max_wire_placeholder_id(value) + 1;
    let mut tokens = Vec::new();
    let mut tags = BTreeMap::new();
    let mut original_data = BTreeMap::new();
    let mut last = 0usize;

    for (idx, (range, orig)) in masks.into_iter().enumerate() {
        if range.start > last {
            tokens.push(InlineToken::Text(value[last..range.start].to_string()));
        }
        let id = start_id + idx as u32;
        let data_ref = format!("x{id}");
        tokens.push(InlineToken::Placeholder(id));
        tags.insert(
            id,
            InlineTag {
                id,
                kind: InlineTagKind::Placeholder,
                can_reorder: true,
                can_copy: false,
                can_delete: false,
                original_data_ref: data_ref.clone(),
                label: Some(orig.clone()),
            },
        );
        original_data.insert(data_ref, orig);
        last = range.end;
    }
    if last < value.len() {
        tokens.push(InlineToken::Text(value[last..].to_string()));
    }
    SegmentIr {
        tokens,
        tags,
        original_data,
    }
}

/// Restore a `SegmentIr` produced for a keyed JSON catalog back to its literal string value
/// by substituting each `<xN/>` placeholder token with its exact entry in `original_data`.
pub fn render_catalog_ir(ir: &SegmentIr) -> String {
    if ir.original_data.is_empty() {
        return ir.to_wire_string();
    }
    let mut out = String::new();
    for tok in &ir.tokens {
        match tok {
            InlineToken::Text(t) => out.push_str(t),
            InlineToken::Placeholder(id) => {
                let key = format!("x{id}");
                if let Some(orig) = ir.original_data.get(&key) {
                    out.push_str(orig);
                } else {
                    out.push_str(&format!("<x{id}/>"));
                }
            }
            InlineToken::Open(id) => out.push_str(&format!("<g{id}>")),
            InlineToken::Close(id) => out.push_str(&format!("</g{id}>")),
        }
    }
    out
}

/// Convert a human-edited review string (either using literal placeholders like `{level}`
/// or wire tokens like `<x1/>`) into a validated `SegmentIr` for a JSON catalog entry,
/// strictly refusing any dropped, renamed, duplicated, or invented placeholder.
pub fn encode_catalog_review_edit(
    source_ir: &SegmentIr,
    source_plain: &str,
    edited: &str,
) -> UtResult<SegmentIr> {
    let is_complex = is_complex_icu_message(source_plain);
    if is_complex {
        verify_placeholder_parity(source_plain, edited, true).map_err(|msg| {
            UtError::Usage(format!("Edited catalog entry has placeholder drift: {msg}"))
        })?;
        return Ok(SegmentIr::plain(edited));
    }

    if source_ir.original_data.is_empty() {
        verify_placeholder_parity(source_plain, edited, false).map_err(|msg| {
            UtError::Usage(format!("Edited catalog entry has placeholder drift: {msg}"))
        })?;
        return source_ir.parse_wire_output(edited).map_err(|errs| {
            let msg = errs
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            UtError::Usage(format!("Edited segment broke inline tags: {msg}"))
        });
    }

    // 1. Accept direct wire syntax (`<x1/>`) when valid and parity-clean.
    if let Ok(ir) = source_ir.parse_wire_output(edited) {
        let rendered = render_catalog_ir(&ir);
        if verify_placeholder_parity(source_plain, &rendered, false).is_ok() {
            return Ok(ir);
        }
    }

    // 2. Otherwise match literal placeholders in the edited string against `source_ir.original_data`.
    let found = find_catalog_placeholders(edited, false);
    let mut available: Vec<(u32, String)> = source_ir
        .tags
        .keys()
        .filter_map(|&id| {
            source_ir
                .original_data
                .get(&format!("x{id}"))
                .map(|orig| (id, orig.clone()))
        })
        .collect();
    let mut wire = String::with_capacity(edited.len() + 16);
    let mut last = 0usize;
    for (range, orig) in found {
        let Some(pos) = available.iter().position(|(_, expected)| expected == &orig) else {
            return Err(UtError::Usage(format!(
                "Edited catalog entry introduced unexpected or duplicated placeholder '{orig}'."
            )));
        };
        let (id, _) = available.remove(pos);
        wire.push_str(&edited[last..range.start]);
        wire.push_str(&format!("<x{id}/>"));
        last = range.end;
    }
    wire.push_str(&edited[last..]);

    if !available.is_empty() {
        let missing: Vec<String> = available.into_iter().map(|(_, p)| p).collect();
        return Err(UtError::Usage(format!(
            "Edited catalog entry dropped required placeholder(s): {}",
            missing.join(", ")
        )));
    }

    let ir = source_ir.parse_wire_output(&wire).map_err(|errs| {
        let msg = errs
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        UtError::Usage(format!(
            "Edited catalog entry broke placeholder tags: {msg}"
        ))
    })?;
    let rendered = render_catalog_ir(&ir);
    verify_placeholder_parity(source_plain, &rendered, false).map_err(|msg| {
        UtError::Usage(format!("Edited catalog entry has placeholder drift: {msg}"))
    })?;
    Ok(ir)
}

/// Extract canonical `ut_core::Segment` records for every translatable leaf string in a
/// keyed JSON localization catalog, suitable for SQLite review and 4-tier revision alignment.
pub fn extract_json_catalog_segments(
    doc: &JsonCatalogDocument,
    ctx_map: Option<&CatalogContextMap>,
) -> Vec<Segment> {
    let flat = doc.flat_top_level_keys();
    let translatable: Vec<&JsonCatalogEntry> = doc
        .entries
        .iter()
        .filter(|e| {
            !e.is_empty_or_ws
                && ctx_map
                    .and_then(|m| m.resolve(e, &flat))
                    .is_none_or(CatalogKeyContext::is_translatable)
        })
        .collect();

    let norm_hashes: Vec<ut_core::ContentHash> = translatable
        .iter()
        .map(|e| build_catalog_segment_ir(&e.value, e.is_complex_icu).normalized_hash())
        .collect();

    let mut out = Vec::with_capacity(translatable.len());
    for (idx, entry) in translatable.iter().enumerate() {
        let ctx = ctx_map.and_then(|m| m.resolve(entry, &flat));
        let ir = build_catalog_segment_ir(&entry.value, entry.is_complex_icu);
        let source_norm_hash = norm_hashes[idx].clone();
        let prev_seg_hash = idx.checked_sub(1).map(|p| norm_hashes[p].clone());
        let next_seg_hash = norm_hashes.get(idx + 1).cloned();
        let display = format_catalog_locator_display(&entry.pointer, ctx);
        let note_sig = format_catalog_translator_note(&entry.pointer, ctx);
        let ice_double_hash = sha256_str(&format!(
            "{}|{}|{}|{}|{}",
            entry.pointer,
            note_sig,
            prev_seg_hash.as_ref().map(|h| h.as_str()).unwrap_or(""),
            source_norm_hash.as_str(),
            next_seg_hash.as_ref().map(|h| h.as_str()).unwrap_or(""),
        ));
        out.push(Segment {
            id: entry.pointer.clone(),
            locator: Locator {
                part_path: JSON_CATALOG_PART_PATH.into(),
                native_anchor: Some(entry.pointer.clone()),
                display,
                ..Default::default()
            },
            container_role: ContainerRole::LocalizationString,
            source_plain: entry.value.clone(),
            source_norm_hash,
            prev_seg_hash,
            next_seg_hash,
            ice_double_hash,
            ir,
            layout_box: None,
        });
    }
    out
}

/// Count Unicode grapheme clusters for UI character budget enforcement.
pub fn catalog_char_len(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Verify exact placeholder parity between source and translated catalog strings.
pub fn verify_placeholder_parity(
    source: &str,
    candidate: &str,
    is_complex_icu: bool,
) -> Result<(), String> {
    let src_wire = find_wire_placeholder_tokens(source);
    let cand_wire = find_wire_placeholder_tokens(candidate);
    if cand_wire != src_wire {
        return Err(format!(
            "wire placeholder token mismatch (expected {src_wire:?}, got {cand_wire:?})"
        ));
    }

    if is_complex_icu {
        return verify_complex_icu_parity(source, candidate);
    }

    let mut src_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, tok) in find_catalog_placeholders(source, false) {
        *src_counts.entry(tok).or_insert(0) += 1;
    }
    let mut cand_counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, tok) in find_catalog_placeholders(candidate, false) {
        *cand_counts.entry(tok).or_insert(0) += 1;
    }
    if src_counts != cand_counts {
        return Err(format!(
            "placeholder multiset drift (expected {src_counts:?}, got {cand_counts:?})"
        ));
    }
    Ok(())
}

fn verify_complex_icu_parity(source: &str, candidate: &str) -> Result<(), String> {
    let mut depth = 0isize;
    for b in candidate.bytes() {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth < 0 {
                    return Err("unbalanced closing '}' in ICU message".into());
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err("unclosed '{' in ICU message".into());
    }
    if !is_complex_icu_message(candidate) {
        return Err("complex ICU selector syntax was lost".into());
    }
    let src_selectors = collect_icu_selector_signatures(source);
    let cand_selectors = collect_icu_selector_signatures(candidate);
    if src_selectors != cand_selectors {
        return Err(format!(
            "ICU selector signature mismatch (expected {src_selectors:?}, got {cand_selectors:?})"
        ));
    }
    let src_vars = collect_icu_branch_placeholders(source);
    let cand_vars = collect_icu_branch_placeholders(candidate);
    if src_vars != cand_vars {
        return Err(format!(
            "ICU inner placeholder set drift (expected {src_vars:?}, got {cand_vars:?})"
        ));
    }
    Ok(())
}

fn collect_icu_selector_signatures(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(close) = find_matching_brace(src, i)
        {
            let inner = &src[i + 1..close];
            if let Some((var, kind, rest)) = split_icu_complex_arg(inner) {
                out.push((var.to_string(), kind.to_string()));
                let (_, branches) = parse_icu_branches(rest);
                for (_, body) in branches {
                    out.extend(collect_icu_selector_signatures(&body));
                }
                i = close + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn collect_icu_branch_placeholders(src: &str) -> BTreeMap<String, bool> {
    let mut set = BTreeMap::new();
    collect_icu_branch_placeholders_inner(src, false, &mut set);
    set
}

fn collect_icu_branch_placeholders_inner(
    src: &str,
    in_plural: bool,
    out: &mut BTreeMap<String, bool>,
) {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut plain = String::new();
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(close) = find_matching_brace(src, i)
        {
            let inner = &src[i + 1..close];
            if let Some((_, kind, rest)) = split_icu_complex_arg(inner) {
                for (_, tok) in find_catalog_placeholders(&plain, in_plural) {
                    out.insert(tok, true);
                }
                plain.clear();
                let is_plural = kind == "plural" || kind == "selectordinal";
                let (_, branches) = parse_icu_branches(rest);
                for (_, body) in branches {
                    collect_icu_branch_placeholders_inner(&body, is_plural || in_plural, out);
                }
                i = close + 1;
                continue;
            }
        }
        let ch = src[i..].chars().next().unwrap_or('\0');
        plain.push(ch);
        i += ch.len_utf8().max(1);
    }
    for (_, tok) in find_catalog_placeholders(&plain, in_plural) {
        out.insert(tok, true);
    }
}

/// Surgically splice ONLY modified string values into the original JSON catalog source text,
/// preserving exact source bytes for all keys, whitespace, nesting, escapes, empty strings,
/// and unrelated values.
pub fn splice_json_catalog(
    src: &str,
    doc: &JsonCatalogDocument,
    replacements: &BTreeMap<String, String>,
) -> UtResult<String> {
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for entry in &doc.entries {
        if let Some(new_val) = replacements.get(&entry.pointer)
            && new_val != &entry.value
        {
            edits.push((entry.value_span.clone(), encode_json_string(new_val)));
        }
    }
    // Apply edits from end to start so byte offsets remain exact.
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = src.to_string();
    for (range, encoded) in edits.into_iter().rev() {
        out.replace_range(range, &encoded);
    }
    Ok(out)
}

/// Strictly verify a translated JSON catalog output against its source catalog:
/// - Output is valid RFC 8259 JSON with zero duplicate keys and parses cleanly in `serde_json`
/// - Exact same key structure, key ordering, nesting, and non-string/unrelated values
/// - Empty strings, whitespace-only strings, and `translatable: false` entries are unchanged
/// - Every translatable string preserves exact placeholder parity with zero leaked wire tags
pub fn verify_json_catalog_output(
    src: &str,
    out: &str,
    ctx_map: Option<&CatalogContextMap>,
) -> UtResult<()> {
    let src_doc = parse_json_catalog_strict(src)?;
    let out_doc = parse_json_catalog_strict(out)
        .map_err(|e| UtError::QaThresholdTripped(format!("INVALID_JSON_OUTPUT: {e}")))?;

    let src_val: Value = serde_json::from_str(src).map_err(|e| {
        UtError::QaThresholdTripped(format!("INVALID_JSON_OUTPUT: source parse failed: {e}"))
    })?;
    let out_val: Value = serde_json::from_str(out).map_err(|e| {
        UtError::QaThresholdTripped(format!("INVALID_JSON_OUTPUT: output parse failed: {e}"))
    })?;

    if src_doc.entries.len() != out_doc.entries.len() {
        return Err(UtError::QaThresholdTripped(format!(
            "INVALID_JSON_OUTPUT: entry count changed ({} -> {})",
            src_doc.entries.len(),
            out_doc.entries.len()
        )));
    }
    if src_doc.unrelated_value_count != out_doc.unrelated_value_count {
        return Err(UtError::QaThresholdTripped(format!(
            "INVALID_JSON_OUTPUT: unrelated value count changed ({} -> {})",
            src_doc.unrelated_value_count, out_doc.unrelated_value_count
        )));
    }

    let flat = src_doc.flat_top_level_keys();
    for (se, oe) in src_doc.entries.iter().zip(out_doc.entries.iter()) {
        if se.pointer != oe.pointer || se.path != oe.path {
            return Err(UtError::QaThresholdTripped(format!(
                "INVALID_JSON_OUTPUT: key path/order changed ('{}' -> '{}')",
                se.pointer, oe.pointer
            )));
        }
        let locked_verbatim = se.is_empty_or_ws
            || ctx_map
                .and_then(|m| m.resolve(se, &flat))
                .is_some_and(|c| !c.is_translatable());
        if locked_verbatim {
            if se.value != oe.value {
                return Err(UtError::QaThresholdTripped(format!(
                    "INVALID_JSON_OUTPUT: non-translatable or empty entry '{}' was modified",
                    se.pointer
                )));
            }
            continue;
        }
        if let Err(reason) = verify_placeholder_parity(&se.value, &oe.value, se.is_complex_icu) {
            return Err(UtError::QaThresholdTripped(format!(
                "PLACEHOLDER_DRIFT at '{}': {reason}",
                se.pointer
            )));
        }
    }

    if !json_structure_and_non_translatable_equal(&src_val, &out_val) {
        return Err(UtError::QaThresholdTripped(
            "INVALID_JSON_OUTPUT: unrelated JSON values or nesting structure changed".into(),
        ));
    }
    Ok(())
}

fn json_structure_and_non_translatable_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(ma), Value::Object(mb)) => {
            if ma.len() != mb.len() {
                return false;
            }
            ma.iter().all(|(k, va)| {
                mb.get(k)
                    .is_some_and(|vb| json_structure_and_non_translatable_equal(va, vb))
            })
        }
        (Value::String(_), Value::String(_)) => true,
        // All unrelated values (numbers, booleans, nulls, arrays) must stay identical.
        _ => a == b,
    }
}

/// Mask placeholders in a single leaf string using `<xN/>` tokens, invoke `translate_fn`,
/// verify strict `<xN/>` and placeholder parity, and restore originals in a single pass.
///
/// Unlike lenient formats, placeholder drift in keyed JSON catalog mode returns
/// `Err(UtError::QaThresholdTripped("PLACEHOLDER_DRIFT: ..."))` so corrupt catalogs are
/// never silently written.
pub fn translate_catalog_leaf_strict<F>(
    pointer: &str,
    text: &str,
    mask_hash: bool,
    ctx: &SegmentContext,
    translate_fn: &mut F,
) -> UtResult<(String, bool, bool)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    if text.trim().is_empty() {
        return Ok((text.to_string(), true, false));
    }
    let masks = find_catalog_placeholders(text, mask_hash);
    let start_id = max_wire_placeholder_id(text) + 1;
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
        // Distinguish placeholder drift (hard refusal) from non-placeholder QA rejections
        // (e.g. forbidden glossary term or number mismatch where source stays intact).
        if !token_map.is_empty() {
            let src_ir = SegmentIr::from_wire_input(&wire).map_err(|_| {
                UtError::QaThresholdTripped(format!(
                    "PLACEHOLDER_DRIFT at '{pointer}': failed to parse source placeholder wire"
                ))
            })?;
            if let Err(tag_errs) = src_ir.parse_wire_output(&checked.wire) {
                let detail = tag_errs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ");
                return Err(UtError::QaThresholdTripped(format!(
                    "PLACEHOLDER_DRIFT at '{pointer}': {detail}"
                )));
            }
        }
        return Ok((text.to_string(), false, true));
    }

    if !token_map.is_empty() {
        let src_ir = SegmentIr::from_wire_input(&wire).map_err(|_| {
            UtError::QaThresholdTripped(format!(
                "PLACEHOLDER_DRIFT at '{pointer}': failed to parse source placeholder wire"
            ))
        })?;
        if let Err(tag_errs) = src_ir.parse_wire_output(&checked.wire) {
            let detail = tag_errs
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(UtError::QaThresholdTripped(format!(
                "PLACEHOLDER_DRIFT at '{pointer}': {detail}"
            )));
        }
    }

    let restored = if token_map.is_empty() {
        checked.wire
    } else {
        let mut out = String::with_capacity(checked.wire.len() + text.len());
        let mut i = 0usize;
        while i < checked.wire.len() {
            if checked.wire.as_bytes()[i] == b'<'
                && checked.wire[i..].starts_with("<x")
                && let Some(end_rel) = checked.wire[i..].find("/>")
            {
                let candidate = &checked.wire[i..i + end_rel + 2];
                if let Some(orig) = token_map.get(candidate) {
                    out.push_str(orig);
                    i += candidate.len();
                    continue;
                }
            }
            let ch = checked.wire[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8().max(1);
        }
        out
    };

    if let Err(reason) = verify_placeholder_parity(text, &restored, false) {
        return Err(UtError::QaThresholdTripped(format!(
            "PLACEHOLDER_DRIFT at '{pointer}': {reason}"
        )));
    }
    Ok((restored, true, checked.has_warnings))
}

/// Translate a complex ICU MessageFormat 1.0 string inside a keyed JSON catalog,
/// protecting all catalog placeholders and `#` inside every branch while expanding target
/// CLDR plural slots.
pub fn translate_catalog_icu_strict<F>(
    pointer: &str,
    src: &str,
    target_lang: &str,
    in_plural: bool,
    base_ctx: &SegmentContext,
    translate_fn: &mut F,
) -> UtResult<(String, bool, bool)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    if !is_complex_icu_message(src) {
        return translate_catalog_leaf_strict(pointer, src, in_plural, base_ctx, translate_fn);
    }

    let mut out = String::with_capacity(src.len() + 64);
    let mut i = 0usize;
    let bytes = src.as_bytes();
    let mut plain_buf = String::new();
    let mut any_accepted = false;
    let mut any_warnings = false;

    let flush_plain = |buf: &mut String,
                       out: &mut String,
                       any_accepted: &mut bool,
                       any_warnings: &mut bool,
                       tfn: &mut F|
     -> UtResult<()> {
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
        let (tx, acc, warn) =
            translate_catalog_leaf_strict(pointer, core, in_plural, base_ctx, tfn)?;
        out.push_str(lead);
        out.push_str(&tx);
        out.push_str(trail);
        *any_accepted |= acc;
        *any_warnings |= warn;
        Ok(())
    };

    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(close) = find_matching_brace(src, i)
        {
            let inner = &src[i + 1..close];
            if let Some((var, kind, branches_str)) = split_icu_complex_arg(inner) {
                flush_plain(
                    &mut plain_buf,
                    &mut out,
                    &mut any_accepted,
                    &mut any_warnings,
                    translate_fn,
                )?;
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
                    let mut branch_ctx = base_ctx.clone();
                    branch_ctx.locator_hint = format!("{pointer}:{var}:{key}");
                    let (tx_body, acc, warn) = translate_catalog_icu_strict(
                        pointer,
                        body,
                        target_lang,
                        is_plural || in_plural,
                        &branch_ctx,
                        translate_fn,
                    )?;
                    any_accepted |= acc;
                    any_warnings |= warn;
                    rendered_branches.push((key.clone(), tx_body));
                }

                if is_plural && let Some(fallback_body) = other_src {
                    for &cat in cldr_plural_categories(target_lang) {
                        if !seen_keys.iter().any(|k| k == cat) {
                            let mut branch_ctx = base_ctx.clone();
                            branch_ctx.locator_hint = format!("{pointer}:{var}:{cat}");
                            let (tx_body, acc, warn) = translate_catalog_icu_strict(
                                pointer,
                                &fallback_body,
                                target_lang,
                                true,
                                &branch_ctx,
                                translate_fn,
                            )?;
                            any_accepted |= acc;
                            any_warnings |= warn;
                            let insert_pos = rendered_branches
                                .iter()
                                .position(|(k, _)| k == "other")
                                .unwrap_or(rendered_branches.len());
                            rendered_branches.insert(insert_pos, (cat.to_string(), tx_body));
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
        let ch = src[i..].chars().next().unwrap_or('\0');
        plain_buf.push(ch);
        i += ch.len_utf8().max(1);
    }
    flush_plain(
        &mut plain_buf,
        &mut out,
        &mut any_accepted,
        &mut any_warnings,
        translate_fn,
    )?;

    if let Err(reason) = verify_placeholder_parity(src, &out, true) {
        return Err(UtError::QaThresholdTripped(format!(
            "PLACEHOLDER_DRIFT at '{pointer}': {reason}"
        )));
    }
    Ok((out, any_accepted, any_warnings))
}

/// High-level checked translator for keyed JSON localization catalogs.
/// Preserves keys, nesting, escapes, placeholders, empty strings, unrelated values,
/// and untouched source bytes, refusing duplicate keys, placeholder drift, or invalid output.
pub fn translate_json_catalog_checked<F>(
    src: &str,
    target_lang: &str,
    ctx_map: Option<&CatalogContextMap>,
    mut translate_fn: F,
) -> UtResult<(String, usize)>
where
    F: FnMut(&str, &SegmentContext) -> UtResult<CheckedTranslation>,
{
    let doc = parse_json_catalog_strict(src)?;
    let flat = doc.flat_top_level_keys();
    let mut replacements: BTreeMap<String, String> = BTreeMap::new();
    let mut translated = 0usize;

    for (idx, entry) in doc.entries.iter().enumerate() {
        if entry.is_empty_or_ws {
            continue;
        }
        let key_ctx = ctx_map.and_then(|m| m.resolve(entry, &flat));
        if key_ctx.is_some_and(|c| !c.is_translatable()) {
            continue;
        }
        let next_source = doc.entries[idx + 1..]
            .iter()
            .find(|n| {
                !n.is_empty_or_ws
                    && ctx_map
                        .and_then(|m| m.resolve(n, &flat))
                        .is_none_or(CatalogKeyContext::is_translatable)
            })
            .map(|n| n.value.clone());
        let parent_heading = if entry.path.len() > 1 {
            Some(entry.path[..entry.path.len() - 1].join("/"))
        } else {
            key_ctx
                .and_then(|c| c.normalized_role())
                .map(ToString::to_string)
        };
        let seg_ctx = SegmentContext {
            locator_hint: entry.pointer.clone(),
            translator_note: Some(format_catalog_translator_note(&entry.pointer, key_ctx)),
            section_heading: parent_heading,
            next_source,
        };
        let (tx, accepted, _) = if entry.is_complex_icu {
            translate_catalog_icu_strict(
                &entry.pointer,
                &entry.value,
                target_lang,
                false,
                &seg_ctx,
                &mut translate_fn,
            )?
        } else {
            translate_catalog_leaf_strict(
                &entry.pointer,
                &entry.value,
                false,
                &seg_ctx,
                &mut translate_fn,
            )?
        };
        if accepted {
            replacements.insert(entry.pointer.clone(), tx);
            translated += 1;
        }
    }

    let rendered = splice_json_catalog(src, &doc, &replacements)?;
    verify_json_catalog_output(src, &rendered, ctx_map)?;
    Ok((rendered, translated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_63_catalog_preserves_order_escapes_empty_unrelated_and_placeholders() {
        let src = "{\n  \"goal.start\": \"Start goal\",\n  \"save.changed\": \"Save changed. Review before continuing.\",\n  \"goal.level\": \"Target level: {level}\",\n  \"empty\": \"\",\n  \"spaces\": \"   \",\n  \"version\": 2,\n  \"enabled\": true,\n  \"meta\": null,\n  \"tags\": [\"en\", \"ja\"],\n  \"escaped\\/key\": \"Line 1\\nLine 2\\t\\\"quoted\\\"\"\n}\n";
        let ctx_raw = r#"{
            "goal.start": { "role": "button", "max_chars": 16 },
            "save.changed": { "role": "warning", "note": "Saved data modified externally; review before continuing." },
            "goal.level": { "role": "status", "max_chars": 24 }
        }"#;
        let ctx_map = CatalogContextMap::from_json_str(ctx_raw).expect("ctx");

        let mut seen_notes = Vec::new();
        let (out, count) =
            translate_json_catalog_checked(src, "ja", Some(&ctx_map), |wire, ctx| {
                seen_notes.push((
                    ctx.locator_hint.clone(),
                    ctx.translator_note.clone().unwrap_or_default(),
                ));
                Ok(CheckedTranslation::plain(format!("[ja] {wire}")))
            })
            .expect("translate catalog");

        assert_eq!(count, 4);
        assert!(seen_notes.iter().any(|(loc, note)| {
            loc == "/save.changed"
                && note.contains("Role: warning")
                && note.contains("Saved data modified externally")
        }));
        assert!(seen_notes.iter().any(|(loc, note)| {
            loc == "/goal.start" && note.contains("Role: button") && note.contains("Max chars: 16")
        }));

        // Key order, escaped key literal, empty/space strings, and unrelated values stay verbatim.
        let idx_start = out.find("\"goal.start\"").expect("goal.start");
        let idx_save = out.find("\"save.changed\"").expect("save.changed");
        let idx_level = out.find("\"goal.level\"").expect("goal.level");
        assert!(idx_start < idx_save && idx_save < idx_level);
        assert!(out.contains("\"empty\": \"\""));
        assert!(out.contains("\"spaces\": \"   \""));
        assert!(out.contains("\"version\": 2"));
        assert!(out.contains("\"enabled\": true"));
        assert!(out.contains("\"meta\": null"));
        assert!(out.contains("\"tags\": [\"en\", \"ja\"]"));
        assert!(out.contains("\"escaped\\/key\":"));
        assert!(out.contains("\"[ja] Target level: {level}\""));

        let parsed: Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(parsed["escaped/key"], "[ja] Line 1\nLine 2\t\"quoted\"");
    }

    #[test]
    fn nested_and_flat_keys_use_collision_free_rfc6901_pointers() {
        let src = r#"{
  "goal.start": "Flat start",
  "goal": {
    "start": "Nested start",
    "a/b": "Slash ~ key"
  },
  "a~b": "Tilde key"
}"#;
        let doc = parse_json_catalog_strict(src).expect("parse");
        let pointers: Vec<&str> = doc.entries.iter().map(|e| e.pointer.as_str()).collect();
        assert_eq!(
            pointers,
            vec!["/goal.start", "/goal/start", "/goal/a~1b", "/a~0b"]
        );

        let ctx = CatalogContextMap::from_json_str(
            r#"{
                "/goal.start": {"role": "button"},
                "/goal/start": {"role": "menu"},
                "goal.start": {"role": "status"}
            }"#,
        )
        .expect("ctx");
        let flat = doc.flat_top_level_keys();
        assert_eq!(
            ctx.resolve(&doc.entries[0], &flat)
                .and_then(|c| c.role.as_deref()),
            Some("button")
        );
        assert_eq!(
            ctx.resolve(&doc.entries[1], &flat)
                .and_then(|c| c.role.as_deref()),
            Some("menu")
        );
    }

    #[test]
    fn refuses_duplicate_keys_and_invalid_json_inputs() {
        // Direct duplicate at root
        let err = parse_json_catalog_strict(r#"{"a":"1","a":"2"}"#).expect_err("dup");
        assert!(
            matches!(err, UtError::UnsupportedInput { ref code, .. } if code == "DUPLICATE_JSON_KEY")
        );

        // Escaped equivalent duplicate (`"a"` vs `"\u0061"`)
        let err = parse_json_catalog_strict(r#"{"a":"1","\u0061":"2"}"#).expect_err("esc dup");
        assert!(
            matches!(err, UtError::UnsupportedInput { ref code, .. } if code == "DUPLICATE_JSON_KEY")
        );

        // Nested duplicate
        let err =
            parse_json_catalog_strict(r#"{"nav":{"ok":"OK","ok":"Done"}}"#).expect_err("nested");
        assert!(
            matches!(err, UtError::UnsupportedInput { ref code, .. } if code == "DUPLICATE_JSON_KEY")
        );

        // Duplicate inside an array object
        let err = parse_json_catalog_strict(r#"{"arr":[{"k":1,"k":2}]}"#).expect_err("arr dup");
        assert!(
            matches!(err, UtError::UnsupportedInput { ref code, .. } if code == "DUPLICATE_JSON_KEY")
        );

        // Duplicate key in context file
        let err =
            CatalogContextMap::from_json_str(r#"{"a":{"role":"button"},"a":{"role":"status"}}"#)
                .expect_err("ctx dup");
        assert!(
            matches!(err, UtError::UnsupportedInput { ref code, .. } if code == "DUPLICATE_JSON_KEY")
        );

        // Non-object root, trailing comma, trailing garbage, unpaired surrogate, zero budget
        for bad in [
            r#"["not","an","object"]"#,
            r#""string root""#,
            r#"{"a":"1",}"#,
            r#"{"a":"1"} trailing"#,
            r#"{"a":"\uD800"}"#,
            r#"{"a":01}"#,
        ] {
            let e = parse_json_catalog_strict(bad).expect_err(bad);
            assert!(
                matches!(e, UtError::UnsupportedInput { ref code, .. } if code == "INVALID_JSON_CATALOG"),
                "unexpected error for {bad}: {e:?}"
            );
        }
        assert!(CatalogContextMap::from_json_str(r#"{"a":{"max_chars":0}}"#).is_err());
    }

    #[test]
    fn protects_all_placeholder_families_without_prose_false_positives() {
        let sample = "Use {level}, {0}, {}, {val:?}, {{user.name}}, {{{raw}}}, %{count}, ${env}, %s, %1$s, %(k)s, %@, %%, $1, $APP$, <b>bold</b>, <br/>, <a href=\"https://x\">link</a>, <0>idx</0>";
        let found: Vec<String> = find_catalog_placeholders(sample, false)
            .into_iter()
            .map(|(_, s)| s)
            .collect();
        assert_eq!(
            found,
            vec![
                "{level}",
                "{0}",
                "{}",
                "{val:?}",
                "{{user.name}}",
                "{{{raw}}}",
                "%{count}",
                "${env}",
                "%s",
                "%1$s",
                "%(k)s",
                "%@",
                "%%",
                "$1",
                "$APP$",
                "<b>",
                "</b>",
                "<br/>",
                "<a href=\"https://x\">",
                "</a>",
                "<0>",
                "</0>",
            ]
        );

        // Prose percentages, currencies, and math comparisons must NOT be falsely masked.
        let prose = "Save 20% off $10.50 or $1,000 (US$1, $5k) when a < b && c > d";
        assert!(
            find_catalog_placeholders(prose, false).is_empty(),
            "false positive placeholders: {:?}",
            find_catalog_placeholders(prose, false)
        );
    }

    #[test]
    fn planted_corruption_negative_controls_are_refused() {
        let src = r#"{"goal.level":"Target level: {level}","count":"{n, plural, one {# file} other {# files}}","fixed":"Keep","empty":"","ver":1}"#;
        let ctx =
            CatalogContextMap::from_json_str(r#"{"fixed":{"translatable":false}}"#).expect("ctx");

        // 1. Clean translation passes verification
        let good = r#"{"goal.level":"目標レベル: {level}","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"","ver":1}"#;
        verify_json_catalog_output(src, good, Some(&ctx)).expect("clean passes");

        // 2. Dropped placeholder
        let dropped = r#"{"goal.level":"目標レベル","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"","ver":1}"#;
        assert!(verify_json_catalog_output(src, dropped, Some(&ctx)).is_err());

        // 3. Renamed placeholder
        let renamed = r#"{"goal.level":"目標レベル: {lvl}","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"","ver":1}"#;
        assert!(verify_json_catalog_output(src, renamed, Some(&ctx)).is_err());

        // 4. Duplicated placeholder
        let duplicated = r#"{"goal.level":"目標レベル: {level} {level}","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"","ver":1}"#;
        assert!(verify_json_catalog_output(src, duplicated, Some(&ctx)).is_err());

        // 5. Invented placeholder
        let invented = r#"{"goal.level":"目標レベル: {level} {extra}","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"","ver":1}"#;
        assert!(verify_json_catalog_output(src, invented, Some(&ctx)).is_err());

        // 6. Leaked wire token `<x1/>`
        let leaked = r#"{"goal.level":"目標レベル: {level} <x1/>","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"","ver":1}"#;
        assert!(verify_json_catalog_output(src, leaked, Some(&ctx)).is_err());

        // 7. Reordered keys
        let reordered = r#"{"count":"{n, plural, one {# 件} other {# 件}}","goal.level":"目標レベル: {level}","fixed":"Keep","empty":"","ver":1}"#;
        assert!(verify_json_catalog_output(src, reordered, Some(&ctx)).is_err());

        // 8. Mutated unrelated number
        let mutated_num = r#"{"goal.level":"目標レベル: {level}","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"","ver":2}"#;
        assert!(verify_json_catalog_output(src, mutated_num, Some(&ctx)).is_err());

        // 9. Mutated empty string or non-translatable key
        let mutated_fixed = r#"{"goal.level":"目標レベル: {level}","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Changed","empty":"","ver":1}"#;
        assert!(verify_json_catalog_output(src, mutated_fixed, Some(&ctx)).is_err());

        let mutated_empty = r#"{"goal.level":"目標レベル: {level}","count":"{n, plural, one {# 件} other {# 件}}","fixed":"Keep","empty":"x","ver":1}"#;
        assert!(verify_json_catalog_output(src, mutated_empty, Some(&ctx)).is_err());

        // 10. Invalid/truncated JSON output or duplicate key in output
        assert!(verify_json_catalog_output(src, r#"{"goal.level":"x""#, Some(&ctx)).is_err());
        assert!(
            verify_json_catalog_output(
                src,
                r#"{"goal.level":"a {level}","goal.level":"b {level}"}"#,
                Some(&ctx)
            )
            .is_err()
        );

        // 11. Broken translator dropping placeholder inside translate_json_catalog_checked is refused
        let drift_err = translate_json_catalog_checked(src, "ja", Some(&ctx), |_wire, _ctx| {
            Ok(CheckedTranslation::plain("corrupted without placeholder"))
        })
        .expect_err("placeholder drift refused");
        assert!(matches!(drift_err, UtError::QaThresholdTripped(_)));
    }

    #[test]
    fn review_edit_encoding_accepts_literal_and_wire_placeholders_and_refuses_drift() {
        let ir = build_catalog_segment_ir("Target level: {level} (%1$s)", false);
        assert_eq!(ir.to_wire_string(), "Target level: <x1/> (<x2/>)");

        // Literal placeholder edit (reordered for Japanese grammar)
        let edited = encode_catalog_review_edit(
            &ir,
            "Target level: {level} (%1$s)",
            "%1$s の目標レベル: {level}",
        )
        .expect("literal edit");
        assert_eq!(render_catalog_ir(&edited), "%1$s の目標レベル: {level}");

        // Wire placeholder edit
        let wire_edited = encode_catalog_review_edit(
            &ir,
            "Target level: {level} (%1$s)",
            "<x2/> の目標レベル: <x1/>",
        )
        .expect("wire edit");
        assert_eq!(
            render_catalog_ir(&wire_edited),
            "%1$s の目標レベル: {level}"
        );

        // Dropped placeholder refused
        assert!(
            encode_catalog_review_edit(&ir, "Target level: {level} (%1$s)", "目標レベル: {level}")
                .is_err()
        );
        // Renamed placeholder refused
        assert!(
            encode_catalog_review_edit(
                &ir,
                "Target level: {level} (%1$s)",
                "%1$s の目標レベル: {lvl}"
            )
            .is_err()
        );
    }

    #[test]
    fn unicode_surrogate_pair_and_icu_plural_roundtrip() {
        let src = r#"{"emoji":"Launch \uD83D\uDE80 for {user}","items":"{count, plural, one {# item in {dir}} other {# items in {dir}}}"}"#;
        let (out, n) = translate_json_catalog_checked(src, "pl", None, |wire, _ctx| {
            Ok(CheckedTranslation::plain(format!("[pl] {wire}")))
        })
        .expect("unicode + icu");
        assert_eq!(n, 2);
        let parsed: Value = serde_json::from_str(&out).expect("json");
        assert_eq!(parsed["emoji"], "[pl] Launch \u{1F680} for {user}");
        let items = parsed["items"].as_str().expect("items");
        assert!(items.contains("few {[pl] # items in {dir}}"));
        assert!(items.contains("many {[pl] # items in {dir}}"));
    }
}
