//! Linguistic corpus interoperability: lossless CoNLL-U, bounded XXE-safe TEI-XML and
//! deterministic bilingual JSONL/NDJSON with `source_sha256` provenance.
//!
//! Everything here is pure Rust, offline, and bounded: every reader takes explicit limits and
//! refuses oversized or hostile input instead of allocating without bound.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use ut_core::{UtError, UtResult, sha256_bytes};

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const TEI_NS: &str = "http://www.tei-c.org/ns/1.0";

fn refuse(code: &str, message: impl Into<String>) -> UtError {
    UtError::UnsupportedInput {
        code: code.into(),
        message: message.into(),
    }
}

fn limit_exceeded(code: &str, message: impl Into<String>) -> UtError {
    UtError::SecurityRefusal {
        code: code.into(),
        message: message.into(),
    }
}

/// Lower-case hex SHA-256 of `bytes`, the provenance format used throughout this module.
pub fn source_sha256_of(bytes: &[u8]) -> String {
    sha256_bytes(bytes).to_string()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_valid_lang_tag(tag: &str) -> bool {
    let mut chars = tag.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && tag.len() <= 35
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !tag.ends_with('-')
        && !tag.contains("--")
}

// ---------------------------------------------------------------------------------------------
// CoNLL-U
// ---------------------------------------------------------------------------------------------

/// Hard bounds for [`parse_conllu`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConlluLimits {
    pub max_bytes: usize,
    pub max_sentences: usize,
    pub max_tokens_per_sentence: usize,
    pub max_total_tokens: usize,
}

impl Default for ConlluLimits {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_sentences: 500_000,
            max_tokens_per_sentence: 10_000,
            max_total_tokens: 5_000_000,
        }
    }
}

/// Parsed form of the ID column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConlluId {
    /// `3`
    Word(u32),
    /// `1-2` multiword token range.
    Range(u32, u32),
    /// `1.1` empty node.
    Empty(u32, u32),
}

impl ConlluId {
    pub fn parse(raw: &str) -> Option<Self> {
        fn num(s: &str) -> Option<u32> {
            if s.is_empty() || s.len() > 9 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        }
        if let Some((a, b)) = raw.split_once('-') {
            let (a, b) = (num(a)?, num(b)?);
            return (a >= 1 && a < b).then_some(Self::Range(a, b));
        }
        if let Some((a, b)) = raw.split_once('.') {
            let (a, b) = (num(a)?, num(b)?);
            return (b >= 1).then_some(Self::Empty(a, b));
        }
        let n = num(raw)?;
        (n >= 1).then_some(Self::Word(n))
    }
}

/// One CoNLL-U token line. All ten columns are kept verbatim as strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConlluToken {
    pub id: String,
    pub form: String,
    pub lemma: String,
    pub upos: String,
    pub xpos: String,
    pub feats: String,
    pub head: String,
    pub deprel: String,
    pub deps: String,
    pub misc: String,
}

impl ConlluToken {
    pub fn id_kind(&self) -> Option<ConlluId> {
        ConlluId::parse(&self.id)
    }

    pub fn is_word(&self) -> bool {
        matches!(self.id_kind(), Some(ConlluId::Word(_)))
    }

    pub fn is_multiword(&self) -> bool {
        matches!(self.id_kind(), Some(ConlluId::Range(..)))
    }

    pub fn is_empty_node(&self) -> bool {
        matches!(self.id_kind(), Some(ConlluId::Empty(..)))
    }

    /// True when MISC carries `SpaceAfter=No`.
    pub fn space_after_no(&self) -> bool {
        self.misc.split('|').any(|f| f == "SpaceAfter=No")
    }

    fn columns(&self) -> [&str; 10] {
        [
            &self.id,
            &self.form,
            &self.lemma,
            &self.upos,
            &self.xpos,
            &self.feats,
            &self.head,
            &self.deprel,
            &self.deps,
            &self.misc,
        ]
    }
}

/// One sentence: verbatim comment lines (including the leading `#`) plus its token lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConlluSentence {
    pub comments: Vec<String>,
    pub tokens: Vec<ConlluToken>,
}

/// One `# key = value` comment lookup (`# sent_id = x`, `#text=...` are both accepted).
fn comment_value<'a>(comments: &'a [String], key: &str) -> Option<&'a str> {
    comments.iter().find_map(|c| {
        let body = c.strip_prefix('#')?.trim_start();
        let rest = body.strip_prefix(key)?;
        let rest = rest.trim_start().strip_prefix('=')?;
        Some(rest.strip_prefix(' ').unwrap_or(rest))
    })
}

impl ConlluSentence {
    pub fn sent_id(&self) -> Option<&str> {
        comment_value(&self.comments, "sent_id")
    }

    /// Tokens as they appear in running text: multiword token lines stand in for the words they
    /// cover and empty nodes are dropped.
    pub fn surface_tokens(&self) -> Vec<&ConlluToken> {
        let mut out = Vec::new();
        let mut skip_until = 0u32;
        for token in &self.tokens {
            match token.id_kind() {
                Some(ConlluId::Range(_, end)) => {
                    skip_until = end;
                    out.push(token);
                }
                Some(ConlluId::Word(n)) if n > skip_until => {
                    out.push(token);
                }
                _ => {}
            }
        }
        out
    }

    fn reconstructed_text(&self) -> String {
        let surface = self.surface_tokens();
        let mut text = String::new();
        for (i, token) in surface.iter().enumerate() {
            text.push_str(&token.form);
            if i + 1 < surface.len() && !token.space_after_no() {
                text.push(' ');
            }
        }
        text
    }

    /// `# text` when present, otherwise reconstructed from surface forms honouring
    /// `SpaceAfter=No`.
    pub fn text(&self) -> String {
        match comment_value(&self.comments, "text") {
            Some(t) => t.to_string(),
            None => self.reconstructed_text(),
        }
    }

    /// Interlinear-glossed-text view of this sentence.
    pub fn to_igt(&self) -> IgtSentence {
        fn gloss_of(t: &ConlluToken) -> String {
            if t.feats != "_" {
                t.feats.clone()
            } else {
                t.upos.clone()
            }
        }
        let mut tokens = Vec::new();
        let mut i = 0;
        let surface = self.surface_tokens();
        while i < surface.len() {
            let token = surface[i];
            if let Some(ConlluId::Range(start, end)) = token.id_kind() {
                let words: Vec<&ConlluToken> = self
                    .tokens
                    .iter()
                    .filter(|w| matches!(w.id_kind(), Some(ConlluId::Word(n)) if n >= start && n <= end))
                    .collect();
                tokens.push(IgtToken {
                    form: token.form.clone(),
                    lemma: words
                        .iter()
                        .map(|w| w.lemma.as_str())
                        .collect::<Vec<_>>()
                        .join("+"),
                    gloss: words
                        .iter()
                        .map(|w| gloss_of(w))
                        .collect::<Vec<_>>()
                        .join("+"),
                });
            } else {
                tokens.push(IgtToken {
                    form: token.form.clone(),
                    lemma: token.lemma.clone(),
                    gloss: gloss_of(token),
                });
            }
            i += 1;
        }
        IgtSentence {
            sent_id: self.sent_id().map(str::to_string),
            text: self.text(),
            tokens,
        }
    }
}

/// A whole CoNLL-U file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConlluDocument {
    pub sentences: Vec<ConlluSentence>,
}

/// Summary counts for [`ConlluDocument::stats`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConlluStats {
    pub sentences: usize,
    pub words: usize,
    pub multiword_tokens: usize,
    pub empty_nodes: usize,
}

impl ConlluDocument {
    pub fn stats(&self) -> ConlluStats {
        let mut s = ConlluStats {
            sentences: self.sentences.len(),
            ..ConlluStats::default()
        };
        for token in self.sentences.iter().flat_map(|x| &x.tokens) {
            match token.id_kind() {
                Some(ConlluId::Word(_)) => s.words += 1,
                Some(ConlluId::Range(..)) => s.multiword_tokens += 1,
                Some(ConlluId::Empty(..)) => s.empty_nodes += 1,
                None => {}
            }
        }
        s
    }

    /// One sentence per line, newline-terminated.
    pub fn to_plain_text(&self) -> String {
        let mut out = String::new();
        for s in &self.sentences {
            out.push_str(&s.text());
            out.push('\n');
        }
        out
    }

    pub fn to_igt(&self) -> Vec<IgtSentence> {
        self.sentences.iter().map(ConlluSentence::to_igt).collect()
    }
}

/// One interlinear token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgtToken {
    pub form: String,
    pub lemma: String,
    pub gloss: String,
}

/// IGT token sequence of one sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgtSentence {
    pub sent_id: Option<String>,
    pub text: String,
    pub tokens: Vec<IgtToken>,
}

/// Column-aligned three-tier rendering (forms / lemmas / glosses), blank line between sentences.
pub fn render_igt_text(sentences: &[IgtSentence]) -> String {
    let mut out = String::new();
    for (i, s) in sentences.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if let Some(id) = &s.sent_id {
            out.push_str("# ");
            out.push_str(id);
            out.push('\n');
        }
        let widths: Vec<usize> = s
            .tokens
            .iter()
            .map(|t| {
                t.form
                    .chars()
                    .count()
                    .max(t.lemma.chars().count())
                    .max(t.gloss.chars().count())
            })
            .collect();
        for tier in 0..3 {
            let mut line = String::new();
            for (t, w) in s.tokens.iter().zip(&widths) {
                let cell = match tier {
                    0 => &t.form,
                    1 => &t.lemma,
                    _ => &t.gloss,
                };
                line.push_str(cell);
                for _ in cell.chars().count()..*w + 1 {
                    line.push(' ');
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
    out
}

fn conllu_err(line: usize, message: impl Into<String>) -> UtError {
    refuse(
        "CONLLU_MALFORMED",
        format!("line {line}: {}", message.into()),
    )
}

struct SentenceBuilder {
    comments: Vec<String>,
    tokens: Vec<ConlluToken>,
    next_word: u32,
    pending_ranges: Vec<(u32, usize)>,
}

impl SentenceBuilder {
    fn new() -> Self {
        Self {
            comments: Vec::new(),
            tokens: Vec::new(),
            next_word: 1,
            pending_ranges: Vec::new(),
        }
    }

    fn is_blank(&self) -> bool {
        self.comments.is_empty() && self.tokens.is_empty()
    }

    fn finish(self, last_line: usize) -> UtResult<ConlluSentence> {
        if self.tokens.is_empty() {
            return Err(conllu_err(
                last_line,
                "comment block without any token lines",
            ));
        }
        for (end, line) in &self.pending_ranges {
            if *end >= self.next_word {
                return Err(conllu_err(
                    *line,
                    format!("multiword range end {end} exceeds the last word of the sentence"),
                ));
            }
        }
        Ok(ConlluSentence {
            comments: self.comments,
            tokens: self.tokens,
        })
    }
}

/// Parse CoNLL-U losslessly: comments and every column are preserved verbatim, so
/// `format_conllu(parse_conllu(x))` is byte-identical to canonical (LF, blank-line terminated)
/// input and idempotent for everything else.
pub fn parse_conllu(input: &str, limits: &ConlluLimits) -> UtResult<ConlluDocument> {
    if input.len() > limits.max_bytes {
        return Err(limit_exceeded(
            "CONLLU_TOO_LARGE",
            format!("CoNLL-U input exceeds {} bytes", limits.max_bytes),
        ));
    }
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut doc = ConlluDocument::default();
    let mut current = SentenceBuilder::new();
    let mut total_tokens = 0usize;
    let mut line_no = 0usize;

    for raw in input.split('\n') {
        line_no += 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() {
            if !current.is_blank() {
                let done = std::mem::replace(&mut current, SentenceBuilder::new());
                push_sentence(&mut doc, done.finish(line_no)?, limits)?;
            }
            continue;
        }
        if line.starts_with('#') {
            if !current.tokens.is_empty() {
                return Err(conllu_err(line_no, "comment line after token lines"));
            }
            current.comments.push(line.to_string());
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 10 {
            return Err(conllu_err(
                line_no,
                format!("expected 10 tab-separated columns, found {}", cols.len()),
            ));
        }
        if cols.iter().any(|c| c.is_empty()) {
            return Err(conllu_err(
                line_no,
                "empty column (use `_` for unspecified)",
            ));
        }
        let id = ConlluId::parse(cols[0])
            .ok_or_else(|| conllu_err(line_no, format!("invalid ID `{}`", cols[0])))?;
        match id {
            ConlluId::Word(n) => {
                if n != current.next_word {
                    return Err(conllu_err(
                        line_no,
                        format!(
                            "word ID {n} out of sequence (expected {})",
                            current.next_word
                        ),
                    ));
                }
                current.next_word += 1;
            }
            ConlluId::Range(start, end) => {
                if start != current.next_word {
                    return Err(conllu_err(
                        line_no,
                        format!(
                            "multiword range starts at {start} (expected {})",
                            current.next_word
                        ),
                    ));
                }
                current.pending_ranges.push((end, line_no));
            }
            ConlluId::Empty(anchor, _) => {
                if anchor + 1 != current.next_word {
                    return Err(conllu_err(
                        line_no,
                        format!("empty node anchored at {anchor} must follow word {anchor}"),
                    ));
                }
            }
        }
        if current.tokens.len() >= limits.max_tokens_per_sentence {
            return Err(limit_exceeded(
                "CONLLU_SENTENCE_TOO_LONG",
                format!(
                    "line {line_no}: sentence exceeds {} token lines",
                    limits.max_tokens_per_sentence
                ),
            ));
        }
        total_tokens += 1;
        if total_tokens > limits.max_total_tokens {
            return Err(limit_exceeded(
                "CONLLU_TOO_MANY_TOKENS",
                format!("more than {} token lines", limits.max_total_tokens),
            ));
        }
        current.tokens.push(ConlluToken {
            id: cols[0].into(),
            form: cols[1].into(),
            lemma: cols[2].into(),
            upos: cols[3].into(),
            xpos: cols[4].into(),
            feats: cols[5].into(),
            head: cols[6].into(),
            deprel: cols[7].into(),
            deps: cols[8].into(),
            misc: cols[9].into(),
        });
    }
    if !current.is_blank() {
        push_sentence(&mut doc, current.finish(line_no)?, limits)?;
    }
    Ok(doc)
}

fn push_sentence(
    doc: &mut ConlluDocument,
    sentence: ConlluSentence,
    limits: &ConlluLimits,
) -> UtResult<()> {
    if doc.sentences.len() >= limits.max_sentences {
        return Err(limit_exceeded(
            "CONLLU_TOO_MANY_SENTENCES",
            format!("more than {} sentences", limits.max_sentences),
        ));
    }
    doc.sentences.push(sentence);
    Ok(())
}

/// Deterministic CoNLL-U serialisation (LF line endings, blank line after every sentence).
pub fn format_conllu(doc: &ConlluDocument) -> String {
    let mut out = String::new();
    for sentence in &doc.sentences {
        for comment in &sentence.comments {
            out.push_str(comment);
            out.push('\n');
        }
        for token in &sentence.tokens {
            out.push_str(&token.columns().join("\t"));
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------------------------------------
// XML helpers
// ---------------------------------------------------------------------------------------------

fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

/// Strict XML text/attribute escaping. Characters illegal in XML 1.0 are refused, never silently
/// dropped.
pub fn escape_xml(text: &str) -> UtResult<String> {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if !is_xml_char(c) {
            return Err(refuse(
                "XML_INVALID_CHAR",
                format!("character U+{:04X} is not allowed in XML 1.0", c as u32),
            ));
        }
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Bilingual records (JSONL)
// ---------------------------------------------------------------------------------------------

/// One parallel sentence pair with provenance of the document it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BilingualRecord {
    pub id: String,
    pub source_lang: String,
    pub target_lang: String,
    pub source: String,
    pub target: String,
    /// Lower-case hex SHA-256 of the originating source document.
    pub source_sha256: String,
}

impl BilingualRecord {
    pub fn new(
        id: impl Into<String>,
        source_lang: impl Into<String>,
        target_lang: impl Into<String>,
        source: impl Into<String>,
        target: impl Into<String>,
        source_sha256: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            source_lang: source_lang.into(),
            target_lang: target_lang.into(),
            source: source.into(),
            target: target.into(),
            source_sha256: source_sha256.into(),
        }
    }

    /// Structural validation; returns `(code, message)` on failure.
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        if self.id.is_empty() || self.id.chars().count() > 256 {
            return Err(("JSONL_BAD_ID", "id must be 1..=256 characters".into()));
        }
        for (name, tag) in [
            ("source_lang", &self.source_lang),
            ("target_lang", &self.target_lang),
        ] {
            if !is_valid_lang_tag(tag) {
                return Err((
                    "JSONL_BAD_LANG",
                    format!("{name} `{tag}` is not a language tag"),
                ));
            }
        }
        if self.source.trim().is_empty() || self.target.trim().is_empty() {
            return Err((
                "JSONL_EMPTY_TEXT",
                "source and target must be non-empty".into(),
            ));
        }
        if !is_sha256_hex(&self.source_sha256) {
            return Err((
                "JSONL_BAD_SHA256",
                "source_sha256 must be 64 lower-case hex characters".into(),
            ));
        }
        Ok(())
    }
}

/// Hard bounds for [`read_bilingual_jsonl`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonlLimits {
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_line_bytes: usize,
    /// Malformed lines tolerated (and reported) before the read is refused.
    pub max_malformed: usize,
}

impl Default for JsonlLimits {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_lines: 1_000_000,
            max_line_bytes: 1024 * 1024,
            max_malformed: 100,
        }
    }
}

/// One rejected JSONL line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonlIssue {
    pub line: usize,
    pub code: String,
    pub message: String,
}

/// Result of a tolerant JSONL read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonlReport {
    pub records: Vec<BilingualRecord>,
    pub issues: Vec<JsonlIssue>,
    pub lines_read: usize,
    pub blank_lines: usize,
}

/// Read NDJSON bilingual records, collecting up to `max_malformed` bad lines.
pub fn read_bilingual_jsonl(input: &str, limits: &JsonlLimits) -> UtResult<JsonlReport> {
    if input.len() > limits.max_bytes {
        return Err(limit_exceeded(
            "JSONL_TOO_LARGE",
            format!("JSONL input exceeds {} bytes", limits.max_bytes),
        ));
    }
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut report = JsonlReport::default();
    let mut seen_ids = BTreeSet::new();
    for (idx, raw) in input.split('\n').enumerate() {
        let line_no = idx + 1;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.trim().is_empty() {
            report.blank_lines += 1;
            continue;
        }
        report.lines_read += 1;
        if report.lines_read > limits.max_lines {
            return Err(limit_exceeded(
                "JSONL_TOO_MANY_LINES",
                format!("more than {} non-blank lines", limits.max_lines),
            ));
        }
        let outcome: Result<BilingualRecord, (String, String)> =
            if line.len() > limits.max_line_bytes {
                Err((
                    "JSONL_LINE_TOO_LONG".into(),
                    format!("line exceeds {} bytes", limits.max_line_bytes),
                ))
            } else {
                serde_json::from_str::<BilingualRecord>(line)
                    .map_err(|e| ("JSONL_PARSE".to_string(), e.to_string()))
                    .and_then(|rec| {
                        rec.validate()
                            .map(|()| rec)
                            .map_err(|(code, msg)| (code.to_string(), msg))
                    })
                    .and_then(|rec| {
                        if seen_ids.insert(rec.id.clone()) {
                            Ok(rec)
                        } else {
                            Err((
                                "JSONL_DUPLICATE_ID".to_string(),
                                format!("duplicate id `{}`", rec.id),
                            ))
                        }
                    })
            };
        match outcome {
            Ok(rec) => report.records.push(rec),
            Err((code, message)) => {
                if report.issues.len() >= limits.max_malformed {
                    return Err(limit_exceeded(
                        "JSONL_TOO_MANY_MALFORMED",
                        format!(
                            "more than {} malformed lines (stopped at line {line_no}: {code})",
                            limits.max_malformed
                        ),
                    ));
                }
                report.issues.push(JsonlIssue {
                    line: line_no,
                    code,
                    message,
                });
            }
        }
    }
    Ok(report)
}

/// Deterministic NDJSON: fixed key order, one record per line, trailing newline, no extras.
pub fn write_bilingual_jsonl(records: &[BilingualRecord]) -> UtResult<String> {
    let mut out = String::new();
    let mut seen = BTreeSet::new();
    for (i, rec) in records.iter().enumerate() {
        rec.validate()
            .map_err(|(code, msg)| refuse(code, format!("record {}: {msg}", i + 1)))?;
        if !seen.insert(rec.id.as_str()) {
            return Err(refuse(
                "JSONL_DUPLICATE_ID",
                format!("record {}: duplicate id `{}`", i + 1, rec.id),
            ));
        }
        out.push_str(&serde_json::to_string(rec)?);
        out.push('\n');
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// TEI-XML
// ---------------------------------------------------------------------------------------------

/// Hard bounds for [`extract_tei_segments`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeiLimits {
    pub max_bytes: usize,
    pub max_nodes: u32,
    pub max_segments: usize,
    pub max_segment_chars: usize,
}

impl Default for TeiLimits {
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_nodes: 2_000_000,
            max_segments: 500_000,
            max_segment_chars: 100_000,
        }
    }
}

/// One extracted text unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeiSegment {
    pub id: String,
    pub lang: Option<String>,
    /// Local element name the text came from (`s`, `u`, `seg` or `p`).
    pub element: String,
    pub text: String,
}

/// Extraction result for one TEI document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeiExtraction {
    pub title: Option<String>,
    pub lang: Option<String>,
    pub source_sha256: String,
    pub segments: Vec<TeiSegment>,
}

fn local_is(node: roxmltree::Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn collect_text(node: roxmltree::Node<'_, '_>, out: &mut String) {
    for child in node.children() {
        if child.is_text() {
            out.push_str(child.text().unwrap_or_default());
        } else if child.is_element() {
            let name = child.tag_name().name();
            if name == "note" || name == "teiHeader" {
                continue;
            }
            if name == "lb" || name == "pb" {
                out.push(' ');
            }
            collect_text(child, out);
        }
    }
}

fn nearest_lang(node: roxmltree::Node<'_, '_>) -> Option<String> {
    node.ancestors()
        .find_map(|n| n.attribute((XML_NS, "lang")))
        .map(str::to_string)
}

/// Extract text units from a TEI document.
///
/// DTDs and entity declarations are refused outright (no XXE, no billion-laughs, nothing is ever
/// fetched), node count and segment sizes are bounded, and `teiHeader`/`note` content is excluded.
/// The most granular available unit is chosen in the order `s`, `u`, `seg`, `p`.
pub fn extract_tei_segments(xml: &str, limits: &TeiLimits) -> UtResult<TeiExtraction> {
    if xml.len() > limits.max_bytes {
        return Err(limit_exceeded(
            "TEI_TOO_LARGE",
            format!("TEI input exceeds {} bytes", limits.max_bytes),
        ));
    }
    let lowered = xml.to_ascii_lowercase();
    if lowered.contains("<!doctype") || lowered.contains("<!entity") {
        return Err(limit_exceeded(
            "TEI_DTD_REFUSED",
            "DTD / entity declarations are refused (XXE and entity-expansion protection)",
        ));
    }
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: limits.max_nodes,
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, options)
        .map_err(|e| refuse("TEI_MALFORMED", e.to_string()))?;
    let root = doc.root_element();
    let root_name = root.tag_name().name();
    if root_name != "TEI" && root_name != "teiCorpus" {
        return Err(refuse(
            "TEI_NOT_TEI",
            format!("root element is `{root_name}`, expected TEI or teiCorpus"),
        ));
    }
    if let Some(ns) = root.tag_name().namespace() {
        if ns != TEI_NS {
            return Err(refuse(
                "TEI_BAD_NAMESPACE",
                format!("unexpected namespace `{ns}`"),
            ));
        }
    }

    let title = doc
        .descendants()
        .find(|n| local_is(*n, "teiHeader"))
        .and_then(|h| h.descendants().find(|n| local_is(*n, "title")))
        .map(|t| {
            let mut s = String::new();
            collect_text(t, &mut s);
            s.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .filter(|t| !t.is_empty());

    let in_header = |n: &roxmltree::Node<'_, '_>| n.ancestors().any(|a| local_is(a, "teiHeader"));
    let mut segments = Vec::new();
    for unit in ["s", "u", "seg", "p"] {
        let has_unit = doc
            .descendants()
            .any(|n| local_is(n, unit) && !in_header(&n));
        if !has_unit {
            continue;
        }
        for node in doc.descendants() {
            if !local_is(node, unit) || in_header(&node) {
                continue;
            }
            if node.ancestors().skip(1).any(|a| local_is(a, unit)) {
                continue;
            }
            let mut raw = String::new();
            collect_text(node, &mut raw);
            let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            if text.chars().count() > limits.max_segment_chars {
                return Err(limit_exceeded(
                    "TEI_SEGMENT_TOO_LARGE",
                    format!("a segment exceeds {} characters", limits.max_segment_chars),
                ));
            }
            if segments.len() >= limits.max_segments {
                return Err(limit_exceeded(
                    "TEI_TOO_MANY_SEGMENTS",
                    format!("more than {} segments", limits.max_segments),
                ));
            }
            let id = node
                .attribute((XML_NS, "id"))
                .map_or_else(|| format!("{unit}-{}", segments.len() + 1), str::to_string);
            segments.push(TeiSegment {
                id,
                lang: nearest_lang(node),
                element: unit.to_string(),
                text,
            });
        }
        break;
    }

    Ok(TeiExtraction {
        title,
        lang: nearest_lang(root),
        source_sha256: source_sha256_of(xml.as_bytes()),
        segments,
    })
}

/// Write a parallel bilingual TEI document from JSONL-style records.
///
/// Output is deterministic, uses only escaped text, declares no DTD and references nothing
/// external. Each pair becomes a `div` holding a source `seg` and a target `seg`, and a trailing
/// `linkGrp type="translation"` aligns them.
pub fn write_bilingual_tei(records: &[BilingualRecord], title: &str) -> UtResult<String> {
    let mut seen = BTreeSet::new();
    for (i, rec) in records.iter().enumerate() {
        rec.validate()
            .map_err(|(code, msg)| refuse(code, format!("record {}: {msg}", i + 1)))?;
        if !seen.insert(rec.id.as_str()) {
            return Err(refuse(
                "JSONL_DUPLICATE_ID",
                format!("record {}: duplicate id `{}`", i + 1, rec.id),
            ));
        }
    }
    let langs: BTreeSet<&str> = records
        .iter()
        .flat_map(|r| [r.source_lang.as_str(), r.target_lang.as_str()])
        .collect();
    let hashes: BTreeSet<&str> = records.iter().map(|r| r.source_sha256.as_str()).collect();

    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!("<TEI xmlns=\"{TEI_NS}\">\n"));
    out.push_str("  <teiHeader>\n    <fileDesc>\n");
    out.push_str(&format!(
        "      <titleStmt><title>{}</title></titleStmt>\n",
        escape_xml(title)?
    ));
    out.push_str("      <publicationStmt><p>Generated by universal-translator linguistic interop</p></publicationStmt>\n");
    out.push_str("      <sourceDesc>\n        <listBibl>\n");
    for hash in &hashes {
        out.push_str(&format!(
            "          <bibl><idno type=\"sha256\">{hash}</idno></bibl>\n"
        ));
    }
    out.push_str("        </listBibl>\n      </sourceDesc>\n    </fileDesc>\n");
    out.push_str("    <profileDesc><langUsage>\n");
    for lang in &langs {
        out.push_str(&format!("      <language ident=\"{lang}\"/>\n"));
    }
    out.push_str("    </langUsage></profileDesc>\n  </teiHeader>\n");
    out.push_str("  <text>\n    <body>\n");
    for (i, rec) in records.iter().enumerate() {
        let n = i + 1;
        out.push_str(&format!(
            "      <div type=\"aligned-pair\" xml:id=\"pair-{n}\" n=\"{}\">\n",
            escape_xml(&rec.id)?
        ));
        out.push_str(&format!(
            "        <seg xml:id=\"pair-{n}-src\" xml:lang=\"{}\" type=\"source\">{}</seg>\n",
            rec.source_lang,
            escape_xml(&rec.source)?
        ));
        out.push_str(&format!(
            "        <seg xml:id=\"pair-{n}-tgt\" xml:lang=\"{}\" type=\"target\">{}</seg>\n",
            rec.target_lang,
            escape_xml(&rec.target)?
        ));
        out.push_str("      </div>\n");
    }
    out.push_str("      <div type=\"alignment\">\n        <linkGrp type=\"translation\">\n");
    for n in 1..=records.len() {
        out.push_str(&format!(
            "          <link target=\"#pair-{n}-src #pair-{n}-tgt\"/>\n"
        ));
    }
    out.push_str("        </linkGrp>\n      </div>\n");
    out.push_str("    </body>\n  </text>\n</TEI>\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# sent_id = s1\n# text = Vámonos al mar.\n1-2\tVámonos\t_\t_\t_\t_\t_\t_\t_\t_\n1\tVamos\tir\tVERB\t_\tMood=Imp\t0\troot\t_\t_\n2\tnos\tnosotros\tPRON\t_\t_\t1\tobj\t_\tSpaceAfter=No\n2.1\tx\tx\tX\t_\t_\t_\t_\t_\t_\n3\tal\ta\tADP\t_\t_\t4\tcase\t_\t_\n4\tmar\tmar\tNOUN\t_\tGender=Masc\t1\tobl\t_\tSpaceAfter=No\n\n# sent_id = s2\n1\tHi\thi\tINTJ\t_\t_\t0\troot\t_\tSpaceAfter=No\n2\t!\t!\tPUNCT\t_\t_\t1\tpunct\t_\t_\n\n";

    fn lim() -> ConlluLimits {
        ConlluLimits::default()
    }

    #[test]
    fn conllu_round_trip_is_lossless_and_deterministic() {
        let doc = parse_conllu(SAMPLE, &lim()).expect("parse");
        assert_eq!(format_conllu(&doc), SAMPLE);
        let again = parse_conllu(&format_conllu(&doc), &lim()).expect("reparse");
        assert_eq!(doc, again);
        let st = doc.stats();
        assert_eq!(
            (st.sentences, st.words, st.multiword_tokens, st.empty_nodes),
            (2, 6, 1, 1)
        );
    }

    #[test]
    fn conllu_normalises_crlf_missing_final_blank_and_preserves_misc() {
        let crlf = SAMPLE.replace('\n', "\r\n");
        let doc = parse_conllu(crlf.trim_end(), &lim()).expect("parse");
        assert_eq!(format_conllu(&doc), SAMPLE);
        assert_eq!(doc.sentences[0].tokens[2].misc, "SpaceAfter=No");
    }

    #[test]
    fn conllu_text_and_surface_tokens() {
        let doc = parse_conllu(SAMPLE, &lim()).expect("parse");
        assert_eq!(doc.sentences[0].sent_id(), Some("s1"));
        assert_eq!(doc.sentences[0].text(), "Vámonos al mar.");
        let surface: Vec<&str> = doc.sentences[0]
            .surface_tokens()
            .iter()
            .map(|t| t.form.as_str())
            .collect();
        assert_eq!(surface, ["Vámonos", "al", "mar"]);
        // No `# text` -> reconstructed with SpaceAfter=No.
        assert_eq!(doc.sentences[1].text(), "Hi!");
        assert_eq!(doc.to_plain_text(), "Vámonos al mar.\nHi!\n");
    }

    #[test]
    fn conllu_igt_merges_multiword_words() {
        let doc = parse_conllu(SAMPLE, &lim()).expect("parse");
        let igt = doc.sentences[0].to_igt();
        assert_eq!(igt.tokens.len(), 3);
        assert_eq!(igt.tokens[0].form, "Vámonos");
        assert_eq!(igt.tokens[0].lemma, "ir+nosotros");
        assert_eq!(igt.tokens[0].gloss, "Mood=Imp+PRON");
        let text = render_igt_text(&doc.to_igt());
        assert!(
            text.starts_with("# s1\nVámonos       al  mar\nir+nosotros   a   mar\n"),
            "{text}"
        );
    }

    #[test]
    fn conllu_rejects_malformed_input() {
        for bad in [
            "1\ta\tb\n",
            "1\ta\tb\tc\td\te\tf\tg\th\ti\tj\n",
            "2\ta\ta\tX\t_\t_\t0\troot\t_\t_\n",
            "1\t\ta\tX\t_\t_\t0\troot\t_\t_\n",
            "1-1\ta\t_\t_\t_\t_\t_\t_\t_\t_\n",
            "1-3\ta\t_\t_\t_\t_\t_\t_\t_\t_\n1\ta\ta\tX\t_\t_\t0\troot\t_\t_\n",
            "# only a comment\n\n",
            "1\ta\ta\tX\t_\t_\t0\troot\t_\t_\n# late\n",
            "x\ta\ta\tX\t_\t_\t0\troot\t_\t_\n",
        ] {
            let err = parse_conllu(bad, &lim()).expect_err(bad);
            assert!(
                err.to_string().contains("CONLLU_MALFORMED"),
                "{bad:?}: {err}"
            );
        }
    }

    #[test]
    fn conllu_limits_are_enforced() {
        let tight = ConlluLimits {
            max_sentences: 1,
            ..lim()
        };
        assert!(parse_conllu(SAMPLE, &tight).is_err());
        let tight = ConlluLimits {
            max_tokens_per_sentence: 2,
            ..lim()
        };
        assert!(parse_conllu(SAMPLE, &tight).is_err());
        let tight = ConlluLimits {
            max_bytes: 10,
            ..lim()
        };
        assert!(
            parse_conllu(SAMPLE, &tight)
                .expect_err("size")
                .to_string()
                .contains("CONLLU_TOO_LARGE")
        );
        let tight = ConlluLimits {
            max_total_tokens: 3,
            ..lim()
        };
        assert!(parse_conllu(SAMPLE, &tight).is_err());
    }

    fn rec(id: &str, s: &str, t: &str) -> BilingualRecord {
        BilingualRecord::new(id, "en", "fr", s, t, source_sha256_of(b"doc"))
    }

    #[test]
    fn jsonl_round_trip_is_deterministic() {
        let recs = vec![
            rec("a", "Hello", "Bonjour"),
            rec("b", "Cat \"x\"", "Chat é"),
        ];
        let text = write_bilingual_jsonl(&recs).expect("write");
        assert_eq!(text, write_bilingual_jsonl(&recs).expect("write"));
        assert!(text.starts_with("{\"id\":\"a\",\"source_lang\":\"en\",\"target_lang\":\"fr\""));
        let back = read_bilingual_jsonl(&text, &JsonlLimits::default()).expect("read");
        assert_eq!(back.records, recs);
        assert!(back.issues.is_empty());
    }

    #[test]
    fn jsonl_reports_and_bounds_malformed_lines() {
        let good = write_bilingual_jsonl(&[rec("a", "x", "y")]).expect("write");
        let input = format!("{good}not json\n\n{{\"id\":\"z\"}}\n{good}");
        let report = read_bilingual_jsonl(&input, &JsonlLimits::default()).expect("read");
        assert_eq!(report.records.len(), 1);
        let codes: Vec<&str> = report.issues.iter().map(|i| i.code.as_str()).collect();
        assert_eq!(codes, ["JSONL_PARSE", "JSONL_PARSE", "JSONL_DUPLICATE_ID"]);
        assert_eq!(report.issues[0].line, 2);
        assert_eq!(report.blank_lines, 2);

        let strict = JsonlLimits {
            max_malformed: 1,
            ..JsonlLimits::default()
        };
        assert!(
            read_bilingual_jsonl(&input, &strict)
                .expect_err("bound")
                .to_string()
                .contains("JSONL_TOO_MANY_MALFORMED")
        );
        let short = JsonlLimits {
            max_line_bytes: 20,
            ..JsonlLimits::default()
        };
        let r = read_bilingual_jsonl(&good, &short).expect("read");
        assert_eq!(r.issues[0].code, "JSONL_LINE_TOO_LONG");
        let few = JsonlLimits {
            max_lines: 1,
            ..JsonlLimits::default()
        };
        assert!(read_bilingual_jsonl(&format!("{good}{good}"), &few).is_err());
    }

    #[test]
    fn jsonl_requires_valid_provenance() {
        let mut r = rec("a", "x", "y");
        r.source_sha256 = "ABC".into();
        assert!(write_bilingual_jsonl(&[r]).is_err());
        let mut r = rec("a", "x", "y");
        r.source_lang = "e n".into();
        assert!(write_bilingual_jsonl(&[r]).is_err());
        assert!(write_bilingual_jsonl(&[rec("a", "x", "y"), rec("a", "p", "q")]).is_err());
    }

    const TEI: &str = r#"<?xml version="1.0"?>
<TEI xmlns="http://www.tei-c.org/ns/1.0" xml:lang="en">
  <teiHeader><fileDesc><titleStmt><title>Sample  corpus</title></titleStmt></fileDesc></teiHeader>
  <text><body>
    <p><s xml:id="s1">Hello <hi>big</hi> world.<note>skip me</note></s>
    <s xml:id="s2" xml:lang="fr">Bonjour<lb/>monde.</s><s>   </s></p>
  </body></text>
</TEI>"#;

    #[test]
    fn tei_extracts_bounded_segments() {
        let ex = extract_tei_segments(TEI, &TeiLimits::default()).expect("extract");
        assert_eq!(ex.title.as_deref(), Some("Sample corpus"));
        assert_eq!(ex.lang.as_deref(), Some("en"));
        assert_eq!(ex.segments.len(), 2);
        assert_eq!(ex.segments[0].id, "s1");
        assert_eq!(ex.segments[0].text, "Hello big world.");
        assert_eq!(ex.segments[0].lang.as_deref(), Some("en"));
        assert_eq!(ex.segments[1].text, "Bonjour monde.");
        assert_eq!(ex.segments[1].lang.as_deref(), Some("fr"));
        assert_eq!(ex.source_sha256, source_sha256_of(TEI.as_bytes()));
    }

    #[test]
    fn tei_refuses_xxe_dtd_and_hostile_shapes() {
        let xxe = "<?xml version=\"1.0\"?><!DOCTYPE TEI [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><TEI><text><body><p>&x;</p></body></text></TEI>";
        assert!(
            extract_tei_segments(xxe, &TeiLimits::default())
                .expect_err("xxe")
                .to_string()
                .contains("TEI_DTD_REFUSED")
        );
        let lol = "<!doctype TEI [<!entity a \"aaaa\">]><TEI/>";
        assert!(extract_tei_segments(lol, &TeiLimits::default()).is_err());
        assert!(extract_tei_segments("<html/>", &TeiLimits::default()).is_err());
        assert!(extract_tei_segments("<TEI><p>", &TeiLimits::default()).is_err());
        let ns = "<TEI xmlns=\"urn:evil\"><p>x</p></TEI>";
        assert!(extract_tei_segments(ns, &TeiLimits::default()).is_err());
        let small = TeiLimits {
            max_segments: 1,
            ..TeiLimits::default()
        };
        assert!(extract_tei_segments(TEI, &small).is_err());
        let small = TeiLimits {
            max_nodes: 5,
            ..TeiLimits::default()
        };
        assert!(extract_tei_segments(TEI, &small).is_err());
        let small = TeiLimits {
            max_bytes: 10,
            ..TeiLimits::default()
        };
        assert!(extract_tei_segments(TEI, &small).is_err());
        let small = TeiLimits {
            max_segment_chars: 3,
            ..TeiLimits::default()
        };
        assert!(extract_tei_segments(TEI, &small).is_err());
    }

    #[test]
    fn tei_writer_escapes_and_round_trips() {
        let recs = vec![
            rec("a&1", "5 < 6 & \"q\" 'x' </seg>", "5 &lt; 6 > 4"),
            rec("b", "Two", "Deux"),
        ];
        let xml = write_bilingual_tei(&recs, "T <&> \"t\"").expect("write");
        assert_eq!(
            xml,
            write_bilingual_tei(&recs, "T <&> \"t\"").expect("write")
        );
        assert!(!xml.to_ascii_lowercase().contains("<!doctype"));
        assert!(xml.contains("5 &lt; 6 &amp; &quot;q&quot; &apos;x&apos; &lt;/seg&gt;"));
        let ex = extract_tei_segments(&xml, &TeiLimits::default()).expect("extract");
        assert_eq!(ex.title.as_deref(), Some("T <&> \"t\""));
        assert_eq!(ex.segments.len(), 4);
        assert_eq!(ex.segments[0].text, "5 < 6 & \"q\" 'x' </seg>");
        assert_eq!(ex.segments[1].text, "5 &lt; 6 > 4");
        assert_eq!(ex.segments[1].lang.as_deref(), Some("fr"));
        assert_eq!(ex.segments[3].id, "pair-2-tgt");
        assert!(xml.contains(&source_sha256_of(b"doc")));
    }

    #[test]
    fn xml_escape_refuses_control_characters() {
        assert!(escape_xml("ok\ttext\n").is_ok());
        assert_eq!(escape_xml("a\rb").expect("cr"), "a&#13;b");
        assert!(escape_xml("bad\u{0}nul").is_err());
        assert!(escape_xml("bad\u{b}vt").is_err());
        assert!(write_bilingual_tei(&[rec("a", "x\u{1}", "y")], "t").is_err());
    }
}
