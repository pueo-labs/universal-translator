//! Zero-dependency pure-Rust GBNF constrained-decoding compiler and token-uncertainty telemetry.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use ut_core::TranslationRequest;
use ut_core::prompt::FathEnvelope;

/// Maximum number of sibling items in a single scope before switching from full bitmask
/// permutation (`2^N` states) to bounded sliding windows of size `WINDOW_SIZE`.
const MAX_PERMUTED_ITEMS: usize = 4;
const WINDOW_SIZE: usize = 3;

/// Token log-probability below which a generated token is counted as low-confidence
/// (`exp(-1.5) ≈ 0.223`).
pub const LOW_CONFIDENCE_LOGPROB_THRESHOLD: f64 = -1.5;
/// Mean chosen-token logprob threshold triggering `entropy_flag` (`exp(-0.9) ≈ 0.407`).
pub const ENTROPY_FLAG_MEAN_LOGPROB: f64 = -0.9;
/// Minimum single-token logprob threshold triggering `entropy_flag` (`exp(-3.0) ≈ 0.050`).
pub const ENTROPY_FLAG_MIN_LOGPROB: f64 = -3.0;
/// Mean top-k Shannon entropy (nats) threshold triggering `entropy_flag`.
pub const ENTROPY_FLAG_MEAN_ENTROPY: f64 = 1.0;

/// Token-level logprob and entropy summary parsed from optional `llama-server` responses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SegmentUncertainty {
    pub token_count: usize,
    pub mean_logprob: f64,
    pub min_logprob: f64,
    pub low_confidence_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean_entropy: Option<f64>,
    pub entropy_flag: bool,
}

fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Pure helper evaluating whether GBNF constrained decoding should activate for `req`.
pub fn should_use_gbnf_with(
    gbnf_enabled: bool,
    gbnf_on_retry: bool,
    req: &TranslationRequest,
) -> bool {
    gbnf_enabled || (gbnf_on_retry && req.retry_feedback.is_some())
}

/// Check `UT_LLAMA_GBNF=1` environment toggle.
pub fn gbnf_env_enabled() -> bool {
    env_flag("UT_LLAMA_GBNF")
}

/// Check `UT_LLAMA_GBNF_ON_RETRY=1` environment toggle.
pub fn gbnf_on_retry_env_enabled() -> bool {
    env_flag("UT_LLAMA_GBNF_ON_RETRY")
}

/// Check `UT_LLAMA_GBNF=1` and `UT_LLAMA_GBNF_ON_RETRY=1` gating for `req`.
pub fn should_use_gbnf(req: &TranslationRequest) -> bool {
    should_use_gbnf_with(gbnf_env_enabled(), gbnf_on_retry_env_enabled(), req)
}

/// Check whether `UT_LLAMA_LOGPROBS=1` is enabled for `n_probs: 4` / `logprobs` capture.
pub fn logprobs_enabled() -> bool {
    env_flag("UT_LLAMA_LOGPROBS")
}

/// Compute a conservative character budget for short segments (e.g. PPTX table cells, labels,
/// single sentences <= 120 plain chars) to block runaway multi-paragraph spillover while allowing
/// cross-linguistic expansion. Returns `None` for longer prose so long passages are never clipped.
pub fn recommended_max_chars(req: &TranslationRequest) -> Option<usize> {
    let plain = strip_wire_tags(&req.source_wire);
    let plain_chars = plain.trim().chars().count();
    if plain_chars == 0 || plain_chars > 120 {
        return None;
    }
    let primary = |loc: &str| {
        loc.split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let src_cjk = matches!(primary(&req.source_lang).as_str(), "zh" | "ja" | "ko");
    let tgt_cjk = matches!(primary(&req.target_lang).as_str(), "zh" | "ja" | "ko");
    let factor = if src_cjk && !tgt_cjk { 6 } else { 4 };
    Some((plain_chars * factor).clamp(40, 512))
}

fn has_decimal_digits(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_ascii_digit() || matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
    })
}

fn is_short_zero_digit_source(req: &TranslationRequest) -> (bool, bool) {
    let plain_src = strip_wire_tags(&req.source_wire);
    let plain_trimmed = plain_src.trim();
    let short_zero_digit =
        plain_trimmed.chars().count() <= 80 && !has_decimal_digits(plain_trimmed);
    let ends_sentence = plain_trimmed.ends_with(['.', '?', '!']);
    (short_zero_digit, ends_sentence)
}

fn pair_has_decimal_digits(pair: &ut_core::prompt::ContextPair) -> bool {
    has_decimal_digits(&strip_wire_tags(&pair.source))
        || has_decimal_digits(&strip_wire_tags(&pair.target))
}

/// Filter `req.next_source` lookahead to stop cross-cell digit bleed into short zero-digit cells
/// (e.g. `"Zero network egress"` seeing `"Slide 7"` or `"مخرج 7"` -> `'7'`), while preserving
/// lookahead for longer prose (`> 80` plain chars) or digit-bearing segments.
pub fn filter_lookahead_next_source(req: &TranslationRequest) -> Option<&str> {
    let next_src = req
        .next_source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let (short_zero_digit, _) = is_short_zero_digit_source(req);
    if short_zero_digit && has_decimal_digits(next_src) {
        return None;
    }
    Some(next_src)
}

/// Return a filtered request that suppresses digit-bearing `next_source` lookahead on short
/// zero-digit segments and strips digit-bearing `past_context` pairs on short zero-digit
/// non-sentence cells (e.g. `"Zero network egress"` seeing `("مخرج 7", "Ausgang 7")`).
pub(crate) fn with_filtered_lookahead(
    req: &TranslationRequest,
) -> std::borrow::Cow<'_, TranslationRequest> {
    let drop_next = req
        .next_source
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        && filter_lookahead_next_source(req).is_none();
    let (short_zero_digit, ends_sentence) = is_short_zero_digit_source(req);
    let drop_past =
        short_zero_digit && !ends_sentence && req.past_context.iter().any(pair_has_decimal_digits);
    if !drop_next && !drop_past {
        return std::borrow::Cow::Borrowed(req);
    }
    let mut cloned = req.clone();
    if drop_next {
        cloned.next_source = None;
    }
    if drop_past {
        cloned.past_context.retain(|p| !pair_has_decimal_digits(p));
    }
    std::borrow::Cow::Owned(cloned)
}

/// Compile a per-segment `llama.cpp` GBNF grammar enforcing:
/// - non-deletable inline wire tags (`<gN>...</gN>`, `<xN/>`) with valid nesting and target-order
///   reordering,
/// - locked URLs, emails, clocks, structured tokens, and locale-flexible numbers inside their
///   exact enclosing spans,
/// - optional `max_chars` character budget and single-line spillover guard.
///
/// Returns `None` when the segment has no inline tags, no locked tokens, and no positive
/// `max_chars` budget (or if source wire tag nesting is malformed).
pub fn compile_segment_gbnf(req: &TranslationRequest, max_chars: Option<usize>) -> Option<String> {
    if req.source_wire.trim().is_empty() {
        return None;
    }
    let effective_budget = max_chars.filter(|&n| n > 0);
    let root_scope = parse_wire_scope(&req.source_wire).ok()?;
    let plain = strip_wire_tags(&req.source_wire);
    let multiline = req.source_wire.contains(['\n', '\r']);
    let allow_literal_lt = plain.contains('<');

    let has_constraints = !root_scope.is_empty();
    if !has_constraints && effective_budget.is_none() {
        return None;
    }

    let mut compiler = GbnfCompiler::new(multiline, allow_literal_lt);
    let grammar = compiler.compile(&root_scope, effective_budget);
    Some(grammar)
}

/// Wrap an inner GBNF grammar inside FATH randomized nonce delimiters (`<tgt_...>` ... `</tgt_...>`)
/// so `/completion` enforces the FATH output envelope alongside structural tag/length constraints.
pub fn wrap_grammar_with_fath(grammar: &str, env: &FathEnvelope) -> String {
    let open = escape_gbnf_literal(&env.tgt_open());
    let close = escape_gbnf_literal(&env.tgt_close());
    if let Some(rest) = grammar.strip_prefix("root ::= ") {
        format!("root ::= \"{open}\" fath-body \"{close}\"\nfath-body ::= {rest}")
    } else {
        grammar.to_string()
    }
}

/// Parse token-level logprobs and top-k probabilities from `llama-server` `/completion` or
/// `/v1/chat/completions` JSON payloads into [`SegmentUncertainty`].
pub fn parse_segment_uncertainty(response: &serde_json::Value) -> Option<SegmentUncertainty> {
    let token_items = response
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c0| {
            c0.get("logprobs")
                .and_then(|lp| lp.get("content"))
                .and_then(|v| v.as_array())
                .or_else(|| {
                    c0.get("completion_probabilities")
                        .and_then(|v| v.as_array())
                })
        })
        .or_else(|| {
            response
                .get("completion_probabilities")
                .and_then(|v| v.as_array())
        })
        .or_else(|| response.get("probs").and_then(|v| v.as_array()))?;

    let mut sum_lp = 0.0_f64;
    let mut min_lp = f64::INFINITY;
    let mut count = 0usize;
    let mut low_conf = 0usize;
    let mut entropy_sum = 0.0_f64;
    let mut entropy_count = 0usize;

    for entry in token_items {
        let Some(chosen_lp) = extract_chosen_logprob(entry) else {
            continue;
        };
        if !chosen_lp.is_finite() {
            continue;
        }
        sum_lp += chosen_lp;
        if chosen_lp < min_lp {
            min_lp = chosen_lp;
        }
        if chosen_lp < LOW_CONFIDENCE_LOGPROB_THRESHOLD {
            low_conf += 1;
        }
        count += 1;

        if let Some(h) = extract_token_entropy(entry) {
            entropy_sum += h;
            entropy_count += 1;
        }
    }

    if count == 0 {
        return None;
    }

    let mean_logprob = sum_lp / count as f64;
    let mean_entropy = if entropy_count > 0 {
        Some(entropy_sum / entropy_count as f64)
    } else {
        None
    };
    let entropy_flag = mean_logprob < ENTROPY_FLAG_MEAN_LOGPROB
        || min_lp < ENTROPY_FLAG_MIN_LOGPROB
        || low_conf >= 2
        || mean_entropy.is_some_and(|h| h > ENTROPY_FLAG_MEAN_ENTROPY);

    Some(SegmentUncertainty {
        token_count: count,
        mean_logprob,
        min_logprob: min_lp,
        low_confidence_tokens: low_conf,
        mean_entropy,
        entropy_flag,
    })
}

fn extract_chosen_logprob(entry: &serde_json::Value) -> Option<f64> {
    if let Some(lp) = entry.get("logprob").and_then(|v| v.as_f64())
        && lp.is_finite()
    {
        return Some(lp.min(0.0));
    }
    if let Some(p) = entry.get("prob").and_then(|v| v.as_f64())
        && p.is_finite()
        && p >= 0.0
    {
        return Some(p.clamp(1e-12, 1.0).ln());
    }
    let chosen_tok = entry
        .get("token")
        .or_else(|| entry.get("content"))
        .and_then(|v| v.as_str());
    let probs = entry.get("probs").and_then(|v| v.as_array())?;
    let matched = chosen_tok.and_then(|tok| {
        probs.iter().find(|item| {
            item.get("tok_str")
                .or_else(|| item.get("token"))
                .and_then(|v| v.as_str())
                == Some(tok)
        })
    });
    let target = matched.or_else(|| probs.first())?;
    if let Some(lp) = target.get("logprob").and_then(|v| v.as_f64())
        && lp.is_finite()
    {
        return Some(lp.min(0.0));
    }
    let p = target.get("prob").and_then(|v| v.as_f64())?;
    if p.is_finite() && p >= 0.0 {
        Some(p.clamp(1e-12, 1.0).ln())
    } else {
        None
    }
}

fn extract_token_entropy(entry: &serde_json::Value) -> Option<f64> {
    let candidates = entry
        .get("top_logprobs")
        .and_then(|v| v.as_array())
        .or_else(|| entry.get("probs").and_then(|v| v.as_array()))?;

    let mut probs = Vec::with_capacity(candidates.len());
    for item in candidates {
        let p = if let Some(lp) = item.get("logprob").and_then(|v| v.as_f64()) {
            if !lp.is_finite() {
                continue;
            }
            lp.min(0.0).exp()
        } else if let Some(pr) = item.get("prob").and_then(|v| v.as_f64()) {
            if !pr.is_finite() || pr < 0.0 {
                continue;
            }
            pr.clamp(0.0, 1.0)
        } else {
            continue;
        };
        if p > 0.0 {
            probs.push(p);
        }
    }
    if probs.is_empty() {
        return None;
    }

    let mut sum_p = 0.0_f64;
    let mut entropy = 0.0_f64;
    for p in probs {
        let bounded = p.min(1.0);
        sum_p += bounded;
        entropy -= bounded * bounded.ln();
    }
    // Lower-bound residual entropy when top-k probabilities sum to < 1.0
    if sum_p < 1.0 - 1e-6 {
        let tail = 1.0 - sum_p;
        entropy -= tail * tail.ln();
    }
    Some(entropy.max(0.0))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScopeItem {
    Paired { id: u32, scope: ScopeNode },
    Placeholder(u32),
    Locked(LockedToken),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ScopeNode {
    items: Vec<ScopeItem>,
    has_text: bool,
}

impl ScopeNode {
    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct LockedToken {
    alternatives: Vec<String>,
}

impl LockedToken {
    fn exact(literal: String) -> Self {
        Self {
            alternatives: vec![literal],
        }
    }

    fn min_len(&self) -> usize {
        self.alternatives
            .iter()
            .map(|s| s.chars().count())
            .min()
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy)]
enum WireTok {
    Open(u32),
    Close(u32),
    Placeholder(u32),
}

fn try_parse_wire_tag(s: &str, start: usize) -> Option<(WireTok, usize)> {
    let rest = &s[start..];
    let (after, suffix, kind): (&str, &str, fn(u32) -> WireTok) =
        if let Some(after) = rest.strip_prefix("</g") {
            (after, ">", WireTok::Close)
        } else if let Some(after) = rest.strip_prefix("<g") {
            (after, ">", WireTok::Open)
        } else {
            (rest.strip_prefix("<x")?, "/>", WireTok::Placeholder)
        };
    let end = after.bytes().take_while(u8::is_ascii_digit).count();
    if end == 0 {
        return None;
    }
    let tail = after[end..].strip_prefix(suffix)?;
    let id = after[..end].parse::<u32>().ok()?;
    Some((kind(id), s.len() - tail.len()))
}

pub(crate) fn strip_wire_tags(wire: &str) -> String {
    let mut out = String::with_capacity(wire.len());
    let bytes = wire.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some((_, next)) = try_parse_wire_tag(wire, i)
        {
            i = next;
            continue;
        }
        let ch = wire[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn parse_wire_scope(wire: &str) -> Result<ScopeNode, ()> {
    let mut stack: Vec<(Option<u32>, ScopeNode)> = vec![(None, ScopeNode::default())];
    let mut text_buf = String::new();
    let bytes = wire.as_bytes();
    let mut i = 0;

    let flush_text = |buf: &mut String, current: &mut ScopeNode| {
        if buf.is_empty() {
            return;
        }
        if buf.chars().any(|c| !c.is_whitespace()) {
            current.has_text = true;
        }
        for tok in extract_locked_tokens(buf) {
            current.items.push(ScopeItem::Locked(tok));
        }
        buf.clear();
    };

    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some((tok, next_idx)) = try_parse_wire_tag(wire, i)
        {
            if let Some((_, top)) = stack.last_mut() {
                flush_text(&mut text_buf, top);
            }
            match tok {
                WireTok::Open(id) => {
                    stack.push((Some(id), ScopeNode::default()));
                }
                WireTok::Close(id) => {
                    let Some((open_id, finished)) = stack.pop() else {
                        return Err(());
                    };
                    if open_id != Some(id) {
                        return Err(());
                    }
                    let Some((_, parent)) = stack.last_mut() else {
                        return Err(());
                    };
                    parent.items.push(ScopeItem::Paired {
                        id,
                        scope: finished,
                    });
                }
                WireTok::Placeholder(id) => {
                    if let Some((_, top)) = stack.last_mut() {
                        top.items.push(ScopeItem::Placeholder(id));
                    }
                }
            }
            i = next_idx;
            continue;
        }
        let ch = wire[i..].chars().next().unwrap_or('\0');
        text_buf.push(ch);
        i += ch.len_utf8();
    }

    if stack.len() != 1 {
        return Err(());
    }
    let (_, mut root) = stack.pop().ok_or(())?;
    flush_text(&mut text_buf, &mut root);
    Ok(root)
}

fn overlaps(ranges: &[(usize, usize)], start: usize, end: usize) -> bool {
    ranges.iter().any(|&(s, e)| start < e && end > s)
}

fn extract_locked_tokens(text: &str) -> Vec<LockedToken> {
    let mut claimed: Vec<(usize, usize)> = Vec::new();
    let mut found: Vec<(usize, LockedToken)> = Vec::new();

    // 1. URLs (http:// or https://)
    let is_url_char = |c: char| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '-' | '_'
                    | '.'
                    | '~'
                    | ':'
                    | '/'
                    | '?'
                    | '#'
                    | '['
                    | ']'
                    | '@'
                    | '!'
                    | '$'
                    | '&'
                    | '\''
                    | '('
                    | ')'
                    | '*'
                    | '+'
                    | ','
                    | ';'
                    | '='
                    | '%'
            )
    };
    let mut cursor = 0usize;
    for (start, _) in text.match_indices(['h', 'H']) {
        if start < cursor {
            continue;
        }
        let rest = &text[start..];
        if !["https://", "http://"].iter().any(|s| {
            rest.get(..s.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(s))
        }) {
            continue;
        }
        let mut end = start;
        for ch in rest.chars() {
            if is_url_char(ch) {
                end += ch.len_utf8();
            } else {
                break;
            }
        }
        let url = text[start..end].trim_end_matches(|c: char| {
            matches!(
                c,
                '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '"' | '\''
            )
        });
        if url.len() > 8 {
            let url_end = start + url.len();
            claimed.push((start, url_end));
            found.push((start, LockedToken::exact(url.to_string())));
        }
        cursor = end.max(start + 1);
    }

    // 2. Email addresses
    let is_email_local =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-');
    let is_email_domain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    for (at_idx, _) in text.match_indices('@') {
        if overlaps(&claimed, at_idx, at_idx + 1) {
            continue;
        }
        let mut lstart = at_idx;
        for ch in text[..at_idx].chars().rev() {
            if is_email_local(ch) {
                lstart -= ch.len_utf8();
            } else {
                break;
            }
        }
        let mut dend = at_idx + 1;
        for ch in text[at_idx + 1..].chars() {
            if is_email_domain(ch) {
                dend += ch.len_utf8();
            } else {
                break;
            }
        }
        let local = text[lstart..at_idx].trim_start_matches('.');
        let domain = text[at_idx + 1..dend].trim_end_matches('.');
        let preceded_by_scheme = text[..lstart].ends_with("://");
        if !preceded_by_scheme
            && !local.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && domain
                .split('.')
                .next_back()
                .is_some_and(|tld| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
        {
            let e_start = at_idx - local.len();
            let e_end = at_idx + 1 + domain.len();
            if !overlaps(&claimed, e_start, e_end) {
                let exact = format!("{local}@{domain}");
                let lowered = format!("{local}@{}", domain.to_ascii_lowercase());
                let alts = if exact == lowered {
                    vec![exact]
                } else {
                    vec![exact, lowered]
                };
                claimed.push((e_start, e_end));
                found.push((e_start, LockedToken { alternatives: alts }));
            }
        }
    }

    // 3. Structured tokens & clock values & standalone / CJK-embedded numbers
    scan_structured_clocks_and_numbers(text, &mut claimed, &mut found);

    found.sort_by_key(|(pos, _)| *pos);
    found.into_iter().map(|(_, tok)| tok).collect()
}

fn scan_structured_clocks_and_numbers(
    text: &str,
    claimed: &mut Vec<(usize, usize)>,
    found: &mut Vec<(usize, LockedToken)>,
) {
    let bytes = text.as_bytes();
    // 3a. Clock values HH:MM(:SS)
    for (colon, _) in text.match_indices(':') {
        if colon == 0 || !bytes[colon - 1].is_ascii_digit() {
            continue;
        }
        let start = if colon > 1 && bytes[colon - 2].is_ascii_digit() {
            colon - 2
        } else {
            colon - 1
        };
        if start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b':') {
            continue;
        }
        let Ok(hour) = text[start..colon].parse::<u8>() else {
            continue;
        };
        let pair = |at: usize| {
            matches!(bytes.get(at..at + 2), Some([b'0'..=b'5', b'0'..=b'9']))
                && !bytes.get(at + 2).is_some_and(u8::is_ascii_digit)
        };
        if hour > 23 || !pair(colon + 1) {
            continue;
        }
        let mut end = colon + 3;
        if bytes.get(end) == Some(&b':') && pair(end + 1) {
            end += 3;
        }
        if !overlaps(claimed, start, end) {
            let raw = text[start..end].to_string();
            let mut alts = vec![raw.clone()];
            if let Some(stripped) = raw.strip_prefix('0')
                && stripped.starts_with(|c: char| c.is_ascii_digit())
            {
                alts.push(stripped.to_string());
            }
            claimed.push((start, end));
            found.push((start, LockedToken { alternatives: alts }));
        }
    }

    // 3b. Whitespace-delimited structured tokens (CLI flags, snake_case, version vX.Y.Z, IPv4)
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap_or('\0');
        if ch.is_whitespace() {
            i += ch.len_utf8();
            continue;
        }
        let tok_start = i;
        while i < bytes.len() {
            let c = text[i..].chars().next().unwrap_or('\0');
            if c.is_whitespace() {
                break;
            }
            i += c.len_utf8();
        }
        let tok_end = i;
        let raw_tok = &text[tok_start..tok_end];
        let trimmed = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '"'
                    | '\''
                    | ';'
                    | ':'
                    | '!'
                    | '?'
                    | '.'
                    | ','
                    | '。'
                    | '、'
                    | '，'
                    | '！'
                    | '？'
            )
        });
        if trimmed.is_empty() {
            continue;
        }
        let rel = raw_tok.find(trimmed).unwrap_or(0);
        let s_idx = tok_start + rel;
        let e_idx = s_idx + trimmed.len();
        if overlaps(claimed, s_idx, e_idx) {
            continue;
        }
        let dot_count = trimmed.chars().filter(|&c| c == '.').count();
        let is_flag = trimmed.starts_with("--")
            && trimmed.len() > 2
            && trimmed[2..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let is_snake = trimmed.contains('_')
            && trimmed.len() >= 3
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && trimmed.bytes().any(|b| b.is_ascii_alphabetic());
        let is_version = trimmed.starts_with('v')
            && dot_count >= 1
            && trimmed[1..]
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_digit())
            && trimmed[1..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
        let is_dotted_quad = dot_count >= 2
            && trimmed.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            && !is_dotted_calendar_date(trimmed);
        if is_flag || is_snake || is_version || is_dotted_quad {
            claimed.push((s_idx, e_idx));
            found.push((s_idx, LockedToken::exact(trimmed.to_string())));
        }
    }

    // 3c. Numeric spans (standalone or embedded next to currency/percent/CJK), skipping dates and claimed spans
    let mut pos = 0usize;
    while pos < bytes.len() {
        let is_neg_start = bytes[pos] == b'-'
            && bytes.get(pos + 1).is_some_and(u8::is_ascii_digit)
            && (pos == 0
                || !text[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric()));
        if !(bytes[pos].is_ascii_digit() || is_neg_start) {
            let ch = text[pos..].chars().next().unwrap_or('\0');
            pos += ch.len_utf8();
            continue;
        }
        // Do not start inside an alphanumeric identifier (e.g. Q4, UTF-8, v2)
        if pos > 0
            && text[..pos]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            let ch = text[pos..].chars().next().unwrap_or('\0');
            pos += ch.len_utf8();
            continue;
        }

        let start = pos;
        pos += 1;
        while pos < bytes.len() {
            let b = bytes[pos];
            if b.is_ascii_digit() || matches!(b, b',' | b'.' | b'\'' | b'/' | b'-') {
                pos += 1;
            } else {
                break;
            }
        }
        let mut span = &text[start..pos];
        while let Some(last) = span.chars().next_back() {
            if matches!(last, '.' | ',' | '\'' | '/' | '-') {
                span = &span[..span.len() - last.len_utf8()];
            } else {
                break;
            }
        }
        let end = start + span.len();
        // Ensure not immediately glued to trailing ASCII alphabetic identifier (like "3D" or "2nd"? Keep digits before units like "10kg" or "30Hz" or "%")
        let trailing_alpha_ident = text[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let allowed_unit_suffix = [
            "%", "kg", "mg", "km", "cm", "mm", "ms", "hz", "khz", "mhz", "ghz", "kb", "mb", "gb",
            "tb", "kw", "mw", "kwh", "mwh",
        ]
        .iter()
        .any(|u| {
            text[end..]
                .get(..u.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(u))
                && !text[end + u.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
        });
        if span.is_empty()
            || overlaps(claimed, start, end)
            || (trailing_alpha_ident && !allowed_unit_suffix)
            || span.contains('/')
            || (span.contains('-') && !span.starts_with('-'))
            || is_dotted_calendar_date(span)
        {
            continue;
        }
        if let Some(alts) = number_surface_alternatives(span) {
            claimed.push((start, end));
            found.push((start, LockedToken { alternatives: alts }));
        }
    }
}

fn is_dotted_calendar_date(tok: &str) -> bool {
    let parts: Vec<&str> = tok.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    let (Ok(a), Ok(b), Ok(c)) = (
        parts[0].parse::<u32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return false;
    };
    (parts[2].len() == 4
        && (1900..=2199).contains(&c)
        && (1..=31).contains(&a)
        && (1..=12).contains(&b))
        || (parts[0].len() == 4
            && (1900..=2199).contains(&a)
            && (1..=12).contains(&b)
            && (1..=31).contains(&c))
}

fn group_thousands(digits: &str, sep: &str) -> String {
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, &b) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(b as char);
    }
    out
}

fn number_surface_alternatives(raw: &str) -> Option<Vec<String>> {
    if raw.is_empty() || !raw.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let (neg, body) = match raw.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, raw),
    };
    if !body
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b',' | b'.' | b'\''))
    {
        return None;
    }
    let compact: String = body.chars().filter(|&c| c != '\'').collect();
    let last_dot = compact.rfind('.');
    let last_comma = compact.rfind(',');
    let decimal_sep = match (last_dot, last_comma) {
        (Some(d), Some(c)) => Some(if d > c { '.' } else { ',' }),
        (Some(d), None) => {
            let after = compact.len() - d - 1;
            let dot_count = compact.matches('.').count();
            let int_part = &compact[..d];
            let int_is_zero = int_part.is_empty() || int_part.bytes().all(|b| b == b'0');
            if dot_count == 1 && (after != 3 || int_is_zero) {
                Some('.')
            } else {
                None
            }
        }
        (None, Some(c)) => {
            let after = compact.len() - c - 1;
            let comma_count = compact.matches(',').count();
            let int_part = &compact[..c];
            let int_is_zero = int_part.is_empty() || int_part.bytes().all(|b| b == b'0');
            if comma_count == 1 && (after != 3 || int_is_zero) {
                Some(',')
            } else {
                None
            }
        }
        (None, None) => None,
    };

    let (int_digits, frac_digits): (String, Option<String>) = if let Some(sep) = decimal_sep {
        let idx = compact.rfind(sep)?;
        let int_d: String = compact[..idx]
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        let frac_d: String = compact[idx + 1..]
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        (
            int_d,
            if frac_d.is_empty() {
                None
            } else {
                Some(frac_d)
            },
        )
    } else {
        (compact.chars().filter(char::is_ascii_digit).collect(), None)
    };
    if int_digits.is_empty() {
        return None;
    }

    let mut alts = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push_alt = |s: String| {
        if seen.insert(s.clone()) {
            alts.push(s);
        }
    };
    push_alt(raw.to_string());

    let sign = if neg { "-" } else { "" };
    let is_plain_year = !neg
        && frac_digits.is_none()
        && int_digits.len() == 4
        && int_digits
            .parse::<u32>()
            .is_ok_and(|y| (1900..=2199).contains(&y));

    if let Some(frac) = frac_digits {
        if int_digits.len() >= 4 {
            for (g_sep, d_sep) in [
                (",", "."),
                (".", ","),
                (" ", ","),
                (" ", "."),
                ("\u{00A0}", ","),
                ("'", "."),
                ("'", ","),
            ] {
                push_alt(format!(
                    "{sign}{}{d_sep}{frac}",
                    group_thousands(&int_digits, g_sep)
                ));
            }
        }
        push_alt(format!("{sign}{int_digits}.{frac}"));
        push_alt(format!("{sign}{int_digits},{frac}"));
    } else if int_digits.len() >= 4 && !is_plain_year {
        for g_sep in [",", ".", " ", "\u{00A0}", "'"] {
            push_alt(format!("{sign}{}", group_thousands(&int_digits, g_sep)));
        }
        push_alt(format!("{sign}{int_digits}"));
    }

    Some(alts)
}

struct GbnfCompiler {
    multiline: bool,
    allow_literal_lt: bool,
    rules: Vec<String>,
    next_id: usize,
    locked_rules: BTreeMap<Vec<String>, String>,
}

impl GbnfCompiler {
    fn new(multiline: bool, allow_literal_lt: bool) -> Self {
        Self {
            multiline,
            allow_literal_lt,
            rules: Vec::new(),
            next_id: 0,
            locked_rules: BTreeMap::new(),
        }
    }

    fn fresh_id(&mut self) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn compile(&mut self, root_scope: &ScopeNode, max_chars: Option<usize>) -> String {
        let mut out = String::new();
        if root_scope.is_empty() {
            let budget = max_chars.unwrap_or(64).max(1);
            if budget == 1 {
                let _ = writeln!(out, "root ::= prose-nonws");
            } else {
                let _ = writeln!(
                    out,
                    "root ::= prose-nonws prose-unit{{0,{}}} | prose-ws prose-nonws prose-unit{{0,{}}}",
                    budget - 1,
                    budget - 2
                );
            }
        } else {
            let fixed_len = scope_min_fixed_len(root_scope);
            let gap_budget = max_chars.map(|m| m.saturating_sub(fixed_len).max(8));
            let gap_rule = self.ensure_gap_rule(gap_budget);
            let root_rule = self.compile_scope(root_scope, &gap_rule, gap_budget);
            let _ = writeln!(out, "root ::= {root_rule}");
        }

        for rule in &self.rules {
            let _ = writeln!(out, "{rule}");
        }
        self.append_prose_primitives(&mut out);
        out
    }

    fn ensure_gap_rule(&mut self, budget: Option<usize>) -> String {
        match budget {
            None => "prose-opt".to_string(),
            Some(n) => {
                let name = format!("prose-gap-{n}");
                let decl = format!("{name} ::= prose-unit{{0,{n}}}");
                if !self
                    .rules
                    .iter()
                    .any(|r| r.starts_with(&format!("{name} ::=")))
                {
                    self.rules.push(decl);
                }
                name
            }
        }
    }

    fn compile_scope(
        &mut self,
        scope: &ScopeNode,
        gap_rule: &str,
        gap_budget: Option<usize>,
    ) -> String {
        let item_rules: Vec<String> = scope
            .items
            .iter()
            .map(|it| self.compile_item(it, gap_rule, gap_budget))
            .collect();

        if item_rules.is_empty() {
            return if scope.has_text {
                match gap_budget {
                    None => "prose-req".to_string(),
                    Some(1) => "prose-nonws".to_string(),
                    Some(n) => {
                        let name = format!("prose-req-{n}");
                        if !self
                            .rules
                            .iter()
                            .any(|r| r.starts_with(&format!("{name} ::=")))
                        {
                            self.rules.push(format!(
                                "{name} ::= prose-nonws prose-unit{{0,{}}} | prose-ws prose-nonws prose-unit{{0,{}}}",
                                n - 1,
                                n - 2
                            ));
                        }
                        name
                    }
                }
            } else {
                gap_rule.to_string()
            };
        }

        let scope_id = self.fresh_id();
        if item_rules.len() <= MAX_PERMUTED_ITEMS {
            self.emit_permuted_window(scope_id, 0, &item_rules, gap_rule, None)
        } else {
            let chunks: Vec<&[String]> = item_rules.chunks(WINDOW_SIZE).collect();
            let mut next_rule: Option<String> = None;
            for (win_idx, chunk) in chunks.iter().enumerate().rev() {
                let entry = self.emit_permuted_window(
                    scope_id,
                    win_idx,
                    chunk,
                    gap_rule,
                    next_rule.as_deref(),
                );
                next_rule = Some(entry);
            }
            next_rule.unwrap_or_else(|| gap_rule.to_string())
        }
    }

    fn emit_permuted_window(
        &mut self,
        scope_id: usize,
        window_idx: usize,
        items: &[String],
        gap_rule: &str,
        continuation: Option<&str>,
    ) -> String {
        let k = items.len();
        let full_mask = (1usize << k) - 1;
        for mask in 0..=full_mask {
            let state_name = format!("s-{scope_id}-{window_idx}-{mask}");
            if mask == full_mask {
                let rhs = match continuation {
                    Some(next) => next.to_string(),
                    None => gap_rule.to_string(),
                };
                self.rules.push(format!("{state_name} ::= {rhs}"));
                continue;
            }
            let mut branches = Vec::new();
            for i in 0..k {
                if (mask & (1 << i)) != 0 {
                    continue;
                }
                // Symmetry breaking: if an earlier identical item rule is still unemitted, require it first.
                let earlier_identical_pending =
                    (0..i).any(|j| (mask & (1 << j)) == 0 && items[j] == items[i]);
                if earlier_identical_pending {
                    continue;
                }
                let next_mask = mask | (1 << i);
                let next_state = format!("s-{scope_id}-{window_idx}-{next_mask}");
                branches.push(format!("{gap_rule} {} {next_state}", items[i]));
            }
            self.rules
                .push(format!("{state_name} ::= {}", branches.join(" | ")));
        }
        format!("s-{scope_id}-{window_idx}-0")
    }

    fn compile_item(
        &mut self,
        item: &ScopeItem,
        gap_rule: &str,
        gap_budget: Option<usize>,
    ) -> String {
        match item {
            ScopeItem::Placeholder(id) => {
                let name = format!("tag-x{id}");
                let decl = format!("{name} ::= \"<x{id}/>\"");
                if !self
                    .rules
                    .iter()
                    .any(|r| r.starts_with(&format!("{name} ::=")))
                {
                    self.rules.push(decl);
                }
                name
            }
            ScopeItem::Locked(tok) => {
                if let Some(existing) = self.locked_rules.get(&tok.alternatives) {
                    return existing.clone();
                }
                let idx = self.locked_rules.len();
                let name = format!("lock-{idx}");
                let body = tok
                    .alternatives
                    .iter()
                    .map(|alt| format!("\"{}\"", escape_gbnf_literal(alt)))
                    .collect::<Vec<_>>()
                    .join(" | ");
                self.rules.push(format!("{name} ::= {body}"));
                self.locked_rules
                    .insert(tok.alternatives.clone(), name.clone());
                name
            }
            ScopeItem::Paired { id, scope } => {
                let inner_rule = self.compile_scope(scope, gap_rule, gap_budget);
                let uid = self.fresh_id();
                let name = format!("tag-g{id}-{uid}");
                self.rules
                    .push(format!("{name} ::= \"<g{id}>\" {inner_rule} \"</g{id}>\""));
                name
            }
        }
    }

    fn append_prose_primitives(&mut self, out: &mut String) {
        let _ = writeln!(out, "prose-opt ::= prose-unit*");
        let _ = writeln!(out, "prose-req ::= prose-ws? prose-nonws prose-unit*");
        if self.multiline {
            let _ = writeln!(out, "prose-ws ::= [ \\t\\n]");
        } else {
            let _ = writeln!(out, "prose-ws ::= [ \\t]");
        }
        let nonws_char = "[^< \\t\\n\\r\\x01-\\x08\\x0b\\x0c\\x0e-\\x1f\\x7f]";
        let base_char = if self.multiline {
            "[^<\\r\\x01-\\x08\\x0b\\x0c\\x0e-\\x1f\\x7f]"
        } else {
            "[^<\\n\\r\\x01-\\x08\\x0b\\x0c\\x0e-\\x1f\\x7f]"
        };
        if self.allow_literal_lt {
            let safe_after_lt = if self.multiline {
                "\"<\" [^g/xt|\\r\\x01-\\x08\\x0b\\x0c\\x0e-\\x1f\\x7f]"
            } else {
                "\"<\" [^g/xt|\\n\\r\\x01-\\x08\\x0b\\x0c\\x0e-\\x1f\\x7f]"
            };
            let _ = writeln!(out, "prose-nonws ::= {nonws_char} | {safe_after_lt}");
            let _ = writeln!(out, "prose-unit ::= {base_char} | {safe_after_lt}");
        } else {
            let _ = writeln!(out, "prose-nonws ::= {nonws_char}");
            let _ = writeln!(out, "prose-unit ::= {base_char}");
        }
    }
}

fn scope_min_fixed_len(scope: &ScopeNode) -> usize {
    scope
        .items
        .iter()
        .map(|it| match it {
            ScopeItem::Placeholder(id) => format!("<x{id}/>").len(),
            ScopeItem::Locked(tok) => tok.min_len(),
            ScopeItem::Paired { id, scope } => {
                format!("<g{id}></g{id}>").len() + scope_min_fixed_len(scope)
            }
        })
        .sum()
}

/// Escape a string literal for `llama.cpp` GBNF `"..."` quotes.
pub fn escape_gbnf_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7F => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_core::{JobId, StyleProfile};

    fn make_req(wire: &str) -> TranslationRequest {
        TranslationRequest {
            job_id: JobId::new(),
            segment_id: "seg-1".into(),
            source_lang: "en".into(),
            target_lang: "de".into(),
            source_wire: wire.into(),
            matched_terms: vec![],
            style: StyleProfile::default_for("de"),
            past_context: vec![],
            fuzzy_examples: vec![],
            retry_feedback: None,
            section_heading: None,
            next_source: None,
            translator_notes: vec![],
        }
    }

    // Minimal recursive-descent / backtracking GBNF parser + matcher used to prove
    // generated grammars are syntactically valid and accept/reject exact test strings.
    #[derive(Debug, Clone)]
    enum Atom {
        Rule(String),
        Literal(String),
        CharClass {
            negated: bool,
            ranges: Vec<(u32, u32)>,
        },
        Group(Vec<Vec<Term>>),
    }

    #[derive(Debug, Clone)]
    struct Term {
        atom: Atom,
        min: usize,
        max: Option<usize>,
    }

    struct ParsedGbnf {
        rules: BTreeMap<String, Vec<Vec<Term>>>,
    }

    impl ParsedGbnf {
        fn parse(src: &str) -> Result<Self, String> {
            let mut rules = BTreeMap::new();
            for raw_line in src.lines() {
                let line = raw_line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((lhs, rhs)) = line.split_once("::=") else {
                    return Err(format!("missing ::= in line: {line}"));
                };
                let name = lhs.trim();
                if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return Err(format!("invalid rule name: {name}"));
                }
                if rules.contains_key(name) {
                    return Err(format!("duplicate rule: {name}"));
                }
                let alts = parse_alts(rhs.trim())?;
                rules.insert(name.to_string(), alts);
            }
            if !rules.contains_key("root") {
                return Err("missing root rule".into());
            }
            for (name, alts) in &rules {
                validate_refs(name, alts, &rules)?;
            }
            Ok(Self { rules })
        }

        fn matches(&self, input: &str) -> bool {
            self.match_rule("root", input, 0)
                .into_iter()
                .any(|end| end == input.len())
        }

        fn match_rule(&self, name: &str, input: &str, pos: usize) -> Vec<usize> {
            let Some(alts) = self.rules.get(name) else {
                return vec![];
            };
            self.match_alts(alts, input, pos)
        }

        fn match_alts(&self, alts: &[Vec<Term>], input: &str, pos: usize) -> Vec<usize> {
            let mut ends = Vec::new();
            for seq in alts {
                ends.extend(self.match_seq(seq, input, pos));
            }
            ends.sort_unstable();
            ends.dedup();
            ends
        }

        fn match_seq(&self, seq: &[Term], input: &str, pos: usize) -> Vec<usize> {
            let mut positions = vec![pos];
            for term in seq {
                let mut next = Vec::new();
                for p in positions {
                    next.extend(self.match_term(term, input, p));
                }
                next.sort_unstable();
                next.dedup();
                positions = next;
                if positions.is_empty() {
                    break;
                }
            }
            positions
        }

        fn match_term(&self, term: &Term, input: &str, pos: usize) -> Vec<usize> {
            if term.min == 1 && term.max == Some(1) {
                return self.match_atom(&term.atom, input, pos);
            }
            if term.min == 0 && term.max == Some(1) {
                let mut results = vec![pos];
                results.extend(self.match_atom(&term.atom, input, pos));
                results.sort_unstable();
                results.dedup();
                return results;
            }
            let mut results = Vec::new();
            let mut frontier = vec![pos];
            if term.min == 0 {
                results.push(pos);
            }
            let limit = term.max.unwrap_or(input.len() - pos + 1);
            for rep in 1..=limit {
                let mut next = Vec::new();
                for p in frontier {
                    for end in self.match_atom(&term.atom, input, p) {
                        if end > p {
                            next.push(end);
                        }
                    }
                }
                next.sort_unstable();
                next.dedup();
                if next.is_empty() {
                    break;
                }
                if rep >= term.min {
                    results.extend(next.iter().copied());
                }
                frontier = next;
            }
            results.sort_unstable();
            results.dedup();
            results
        }

        fn match_atom(&self, atom: &Atom, input: &str, pos: usize) -> Vec<usize> {
            match atom {
                Atom::Rule(name) => self.match_rule(name, input, pos),
                Atom::Literal(lit) => {
                    if input[pos..].starts_with(lit) {
                        vec![pos + lit.len()]
                    } else {
                        vec![]
                    }
                }
                Atom::CharClass { negated, ranges } => {
                    let Some(ch) = input[pos..].chars().next() else {
                        return vec![];
                    };
                    let cp = ch as u32;
                    let in_ranges = ranges.iter().any(|&(lo, hi)| cp >= lo && cp <= hi);
                    let ok = if *negated { !in_ranges } else { in_ranges };
                    if ok {
                        vec![pos + ch.len_utf8()]
                    } else {
                        vec![]
                    }
                }
                Atom::Group(alts) => self.match_alts(alts, input, pos),
            }
        }
    }

    fn validate_refs(
        owner: &str,
        alts: &[Vec<Term>],
        rules: &BTreeMap<String, Vec<Vec<Term>>>,
    ) -> Result<(), String> {
        for seq in alts {
            for term in seq {
                match &term.atom {
                    Atom::Rule(r) if !rules.contains_key(r) => {
                        return Err(format!("rule {owner} references undefined rule {r}"));
                    }
                    Atom::Group(inner) => validate_refs(owner, inner, rules)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn parse_alts(s: &str) -> Result<Vec<Vec<Term>>, String> {
        let mut idx = 0;
        let alts = parse_alts_slice(s.as_bytes(), &mut idx)?;
        if idx != s.len() {
            return Err(format!("trailing unparsed GBNF: {}", &s[idx..]));
        }
        Ok(alts)
    }

    fn skip_ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    }

    fn parse_alts_slice(b: &[u8], i: &mut usize) -> Result<Vec<Vec<Term>>, String> {
        let mut alts = Vec::new();
        alts.push(parse_seq_slice(b, i)?);
        while *i < b.len() {
            skip_ws(b, i);
            if *i < b.len() && b[*i] == b'|' {
                *i += 1;
                alts.push(parse_seq_slice(b, i)?);
            } else {
                break;
            }
        }
        Ok(alts)
    }

    fn parse_seq_slice(b: &[u8], i: &mut usize) -> Result<Vec<Term>, String> {
        let mut seq = Vec::new();
        loop {
            skip_ws(b, i);
            if *i >= b.len() || b[*i] == b'|' || b[*i] == b')' {
                break;
            }
            let atom = if b[*i] == b'"' {
                Atom::Literal(parse_quoted(b, i)?)
            } else if b[*i] == b'[' {
                parse_char_class(b, i)?
            } else if b[*i] == b'(' {
                *i += 1;
                let inner = parse_alts_slice(b, i)?;
                skip_ws(b, i);
                if *i >= b.len() || b[*i] != b')' {
                    return Err("unclosed '('".into());
                }
                *i += 1;
                Atom::Group(inner)
            } else {
                let start = *i;
                while *i < b.len() && (b[*i].is_ascii_alphanumeric() || b[*i] == b'-') {
                    *i += 1;
                }
                if *i == start {
                    return Err(format!("unexpected byte '{}'", b[*i] as char));
                }
                Atom::Rule(String::from_utf8_lossy(&b[start..*i]).into_owned())
            };

            let (min, max) = if *i < b.len() && b[*i] == b'*' {
                *i += 1;
                (0, None)
            } else if *i < b.len() && b[*i] == b'+' {
                *i += 1;
                (1, None)
            } else if *i < b.len() && b[*i] == b'?' {
                *i += 1;
                (0, Some(1))
            } else if *i < b.len() && b[*i] == b'{' {
                *i += 1;
                let start = *i;
                while *i < b.len() && b[*i] != b'}' {
                    *i += 1;
                }
                if *i >= b.len() {
                    return Err("unclosed '{'".into());
                }
                let body = std::str::from_utf8(&b[start..*i]).map_err(|e| e.to_string())?;
                *i += 1;
                let (lo_s, hi_s) = body
                    .split_once(',')
                    .ok_or_else(|| format!("bad repeat {{{body}}}"))?;
                let lo = lo_s.trim().parse::<usize>().map_err(|e| e.to_string())?;
                let hi = hi_s.trim().parse::<usize>().map_err(|e| e.to_string())?;
                (lo, Some(hi))
            } else {
                (1, Some(1))
            };
            seq.push(Term { atom, min, max });
        }
        Ok(seq)
    }

    fn parse_escaped_char(b: &[u8], i: &mut usize) -> Result<char, String> {
        if *i >= b.len() {
            return Err("dangling escape".into());
        }
        let esc = b[*i];
        *i += 1;
        Ok(match esc {
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'\\' => '\\',
            b'"' => '"',
            b'[' => '[',
            b']' => ']',
            b'-' => '-',
            b'x' => {
                if *i + 2 > b.len() {
                    return Err("short \\x escape".into());
                }
                let hex = std::str::from_utf8(&b[*i..*i + 2]).map_err(|e| e.to_string())?;
                *i += 2;
                let v = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
                char::from_u32(v).ok_or_else(|| "invalid codepoint".to_string())?
            }
            other => other as char,
        })
    }

    fn parse_quoted(b: &[u8], i: &mut usize) -> Result<String, String> {
        *i += 1;
        let mut s = String::new();
        while *i < b.len() && b[*i] != b'"' {
            if b[*i] == b'\\' {
                *i += 1;
                s.push(parse_escaped_char(b, i)?);
            } else {
                let tail = std::str::from_utf8(&b[*i..]).map_err(|e| e.to_string())?;
                let ch = tail.chars().next().ok_or_else(|| "eof".to_string())?;
                s.push(ch);
                *i += ch.len_utf8();
            }
        }
        if *i >= b.len() {
            return Err("unclosed string literal".into());
        }
        *i += 1;
        Ok(s)
    }

    fn parse_char_class(b: &[u8], i: &mut usize) -> Result<Atom, String> {
        *i += 1;
        let negated = *i < b.len() && b[*i] == b'^';
        if negated {
            *i += 1;
        }
        let mut ranges = Vec::new();
        while *i < b.len() && b[*i] != b']' {
            let start_c = if b[*i] == b'\\' {
                *i += 1;
                parse_escaped_char(b, i)?
            } else {
                let tail = std::str::from_utf8(&b[*i..]).map_err(|e| e.to_string())?;
                let ch = tail.chars().next().ok_or_else(|| "eof".to_string())?;
                *i += ch.len_utf8();
                ch
            };
            if *i + 1 < b.len() && b[*i] == b'-' && b[*i + 1] != b']' {
                *i += 1;
                let end_c = if b[*i] == b'\\' {
                    *i += 1;
                    parse_escaped_char(b, i)?
                } else {
                    let tail = std::str::from_utf8(&b[*i..]).map_err(|e| e.to_string())?;
                    let ch = tail.chars().next().ok_or_else(|| "eof".to_string())?;
                    *i += ch.len_utf8();
                    ch
                };
                ranges.push((start_c as u32, end_c as u32));
            } else {
                ranges.push((start_c as u32, start_c as u32));
            }
        }
        if *i >= b.len() || b[*i] != b']' {
            return Err("unclosed '['".into());
        }
        *i += 1;
        Ok(Atom::CharClass { negated, ranges })
    }

    #[test]
    fn unconstrained_plain_text_without_budget_returns_none() {
        let req = make_req("Review the quarterly summary.");
        assert!(compile_segment_gbnf(&req, None).is_none());
        assert!(compile_segment_gbnf(&make_req("   "), Some(32)).is_none());
        assert!(compile_segment_gbnf(&req, Some(0)).is_none());
    }

    #[test]
    fn short_table_cells_enforce_budget_and_block_multiline_spillover() {
        for cell in ["Status", "Check"] {
            let req = make_req(cell);
            let max = recommended_max_chars(&req);
            assert_eq!(max, Some(40));
            let gbnf = compile_segment_gbnf(&req, max).expect("short cell grammar");
            let parsed = ParsedGbnf::parse(&gbnf).expect("valid GBNF");
            assert!(parsed.matches("Status"));
            assert!(parsed.matches("Überprüfen"));
            assert!(parsed.matches(" Statut"));
            assert!(!parsed.matches(""));
            assert!(!parsed.matches("   "));
            assert!(!parsed.matches("Status\n\nHere is a multi-paragraph explanation."));
            assert!(!parsed.matches(&"a".repeat(41)));
            assert!(!parsed.matches("<think>Status</think>"));
        }
    }

    #[test]
    fn inline_tags_and_locked_currency_number_enforce_structure_and_allow_reordering() {
        let req = make_req("Review the <g1>important budget</g1> ($1,250.50).");
        let gbnf = compile_segment_gbnf(&req, recommended_max_chars(&req)).expect("grammar");
        let parsed = ParsedGbnf::parse(&gbnf).expect("valid GBNF");

        // Valid English, German, and reordered translations
        assert!(parsed.matches("Überprüfen Sie das <g1>wichtige Budget</g1> (1.250,50 $)."));
        assert!(parsed.matches("Überprüfen Sie (1.250,50 $) das <g1>wichtige Budget</g1>."));
        assert!(parsed.matches("Bitte das <g1>wichtige Budget</g1> ($1,250.50) prüfen."));
        assert!(parsed.matches("检查<g1>重要预算</g1>（1,250.50美元）。"));

        // Invalid: dropped tag, empty tag, invented tag, mutated number, number moved inside <g1>
        assert!(!parsed.matches("Überprüfen Sie das wichtige Budget (1.250,50 $)."));
        assert!(!parsed.matches("Überprüfen Sie das <g1></g1> (1.250,50 $)."));
        assert!(
            !parsed.matches("Überprüfen Sie das <g1>wichtige <g2>Budget</g2></g1> (1.250,50 $).")
        );
        assert!(!parsed.matches("Überprüfen Sie das <g1>wichtige Budget</g1> (9.999,00 $)."));
        assert!(!parsed.matches("Überprüfen Sie das <g1>wichtige Budget (1.250,50 $)</g1>."));
        assert!(!parsed.matches("<think>thinking</think> <g1>Budget</g1> 1,250.50"));
    }

    #[test]
    fn nested_tags_and_placeholders_preserve_hierarchy_and_allow_sibling_reordering() {
        let req = make_req("Click <g1>Settings <g2>now</g2></g1> on slide <x3/>");
        let gbnf = compile_segment_gbnf(&req, None).expect("grammar");
        let parsed = ParsedGbnf::parse(&gbnf).expect("valid GBNF");

        assert!(parsed.matches("Auf Folie <x3/> <g1><g2>jetzt</g2> Einstellungen</g1> klicken"));
        assert!(
            parsed.matches("Klicken Sie auf <g1>Einstellungen <g2>jetzt</g2></g1> auf Folie <x3/>")
        );

        // Overlapping / cross-nested tags or missing placeholder must fail
        assert!(!parsed.matches("Auf Folie <x3/> <g1>Einstellungen <g2>jetzt</g1></g2>"));
        assert!(!parsed.matches("Klicken Sie auf <g1>Einstellungen <g2>jetzt</g2></g1>"));
        assert!(!parsed.matches("Auf Folie <x3/> <x3/> <g1>Einstellungen <g2>jetzt</g2></g1>"));
    }

    #[test]
    fn urls_emails_versions_and_clocks_are_locked_and_dates_remain_localizable() {
        let req = make_req(
            "Visit https://example.org/docs?q=1&v=2 or email Support@Example.COM before 15.09.2026 at 09:30 (v2.4.1).",
        );
        let gbnf = compile_segment_gbnf(&req, None).expect("grammar");
        let parsed = ParsedGbnf::parse(&gbnf).expect("valid GBNF");

        assert!(parsed.matches(
            "Besuchen Sie https://example.org/docs?q=1&v=2 oder mailen Sie Support@example.com vor dem 15. September 2026 um 09:30 Uhr (v2.4.1)."
        ));
        assert!(!parsed.matches(
            "Besuchen Sie https://evil.example/docs oder mailen Sie Support@example.com vor dem 15. September 2026 um 09:30 Uhr (v2.4.1)."
        ));
        assert!(!parsed.matches(
            "Besuchen Sie https://example.org/docs?q=1&v=2 oder mailen Sie other@example.com vor dem 15. September 2026 um 09:30 Uhr (v2.4.1)."
        ));
    }

    #[test]
    fn literal_angle_brackets_and_escaping_and_many_tags_work_cleanly() {
        // Literal < in math expression
        let lt_req = make_req("Value < 10 and > 2");
        let lt_gbnf = compile_segment_gbnf(&lt_req, None).expect("budgetless locked 10 & 2");
        let parsed_lt = ParsedGbnf::parse(&lt_gbnf).expect("valid GBNF");
        assert!(parsed_lt.matches("Wert < 10 und > 2"));
        assert!(!parsed_lt.matches("Wert <g1>10</g1> und > 2"));

        // Many tags (> MAX_PERMUTED_ITEMS) stay compact via sliding windows
        let many_req = make_req("<g1>a</g1> <g2>b</g2> <g3>c</g3> <g4>d</g4> <g5>e</g5> <x6/>");
        let many_gbnf = compile_segment_gbnf(&many_req, None).expect("many tags");
        assert!(many_gbnf.lines().count() < 120);
        let parsed_many = ParsedGbnf::parse(&many_gbnf).expect("valid GBNF");
        assert!(
            parsed_many.matches("<g3>C</g3> <g1>A</g1> <g2>B</g2> <x6/> <g4>D</g4> <g5>E</g5>")
        );

        // Malformed wire nesting safely returns None instead of emitting broken grammar
        assert!(compile_segment_gbnf(&make_req("<g1>unclosed"), None).is_none());
        assert!(compile_segment_gbnf(&make_req("</g1>orphan"), None).is_none());
        assert!(compile_segment_gbnf(&make_req("<g1><g2></g1></g2>"), None).is_none());

        // Literal escaping check
        assert_eq!(
            escape_gbnf_literal("a\"b\\c\nd\te\x07"),
            "a\\\"b\\\\c\\nd\\te\\x07"
        );
    }

    #[test]
    fn fath_envelope_wrapper_produces_valid_fath_constrained_grammar() {
        let req = make_req("Status");
        let inner = compile_segment_gbnf(&req, Some(32)).expect("inner");
        let env = FathEnvelope::for_job(&req.job_id, &req.segment_id);
        let wrapped = wrap_grammar_with_fath(&inner, &env);
        let parsed = ParsedGbnf::parse(&wrapped).expect("valid wrapped GBNF");

        assert!(parsed.matches(&format!("{}Status{}", env.tgt_open(), env.tgt_close())));
        assert!(!parsed.matches("Status"));
        assert!(!parsed.matches(&format!(
            "preamble {}Status{}",
            env.tgt_open(),
            env.tgt_close()
        )));
    }

    #[test]
    fn parses_segment_uncertainty_from_completion_and_chat_logprobs_json() {
        // 1. OpenAI-compatible /v1/chat/completions logprobs payload (confident)
        let chat_ok = serde_json::json!({
            "choices": [{
                "finish_reason": "stop",
                "message": {"role": "assistant", "content": "Status"},
                "logprobs": {
                    "content": [
                        {
                            "token": "Stat",
                            "logprob": -0.02,
                            "top_logprobs": [
                                {"token": "Stat", "logprob": -0.02},
                                {"token": "Zust", "logprob": -4.2}
                            ]
                        },
                        {
                            "token": "us",
                            "logprob": -0.01,
                            "top_logprobs": [
                                {"token": "us", "logprob": -0.01},
                                {"token": "e", "logprob": -5.0}
                            ]
                        }
                    ]
                }
            }]
        });
        let u_ok = parse_segment_uncertainty(&chat_ok).expect("uncertainty");
        assert_eq!(u_ok.token_count, 2);
        assert!((u_ok.mean_logprob - (-0.015)).abs() < 1e-6);
        assert!((u_ok.min_logprob - (-0.02)).abs() < 1e-6);
        assert_eq!(u_ok.low_confidence_tokens, 0);
        assert!(!u_ok.entropy_flag);

        // 2. /completion `completion_probabilities` payload (uncertain / high entropy)
        let comp_uncertain = serde_json::json!({
            "content": "Foo bar",
            "completion_probabilities": [
                {
                    "content": "Foo",
                    "probs": [
                        {"tok_str": "Foo", "prob": 0.18},
                        {"tok_str": "Bar", "prob": 0.16},
                        {"tok_str": "Baz", "prob": 0.14},
                        {"tok_str": "Qux", "prob": 0.12}
                    ]
                },
                {
                    "content": " bar",
                    "probs": [
                        {"tok_str": " bar", "prob": 0.10},
                        {"tok_str": " baz", "prob": 0.09},
                        {"tok_str": " foo", "prob": 0.08},
                        {"tok_str": " qux", "prob": 0.07}
                    ]
                }
            ]
        });
        let u_bad = parse_segment_uncertainty(&comp_uncertain).expect("uncertain");
        assert_eq!(u_bad.token_count, 2);
        assert_eq!(u_bad.low_confidence_tokens, 2);
        assert!(u_bad.mean_logprob < -1.5);
        assert!(u_bad.min_logprob < -2.2);
        assert!(u_bad.mean_entropy.expect("entropy") > 1.0);
        assert!(u_bad.entropy_flag);

        // 3. Legacy `probs` empty / missing / non-finite handled safely without panic
        assert!(parse_segment_uncertainty(&serde_json::json!({"content": "hi"})).is_none());
        assert!(parse_segment_uncertainty(&serde_json::json!({"probs": []})).is_none());
        assert!(
            parse_segment_uncertainty(&serde_json::json!({
                "completion_probabilities": [{"logprob": null, "prob": -1.0}]
            }))
            .is_none()
        );
    }

    #[test]
    fn gbnf_gating_respects_flags_and_retry_mode() {
        let mut req = make_req("Status");
        assert!(!should_use_gbnf_with(false, false, &req));
        assert!(!should_use_gbnf_with(false, true, &req));
        assert!(should_use_gbnf_with(true, false, &req));
        req.retry_feedback = Some("Missing <g1>".into());
        assert!(should_use_gbnf_with(false, true, &req));
    }

    #[test]
    fn recommended_max_chars_handles_cjk_short_cells_and_long_paragraphs() {
        let mut cjk = make_req("状态");
        cjk.source_lang = "zh".into();
        cjk.target_lang = "en".into();
        assert_eq!(recommended_max_chars(&cjk), Some(40));

        let mut cjk_sentence = make_req(&"中".repeat(25));
        cjk_sentence.source_lang = "zh".into();
        cjk_sentence.target_lang = "en".into();
        assert_eq!(recommended_max_chars(&cjk_sentence), Some(150));

        let long = make_req(&"word ".repeat(35));
        assert_eq!(recommended_max_chars(&long), None);
        assert_eq!(recommended_max_chars(&make_req("")), None);
    }

    #[test]
    fn negative_numbers_duplicate_locks_and_legacy_probs_are_handled_safely() {
        let req = make_req("Delta is -12.5 vs 5 and 5 (UTF-8 Q4).");
        let gbnf = compile_segment_gbnf(&req, None).expect("grammar");
        let parsed = ParsedGbnf::parse(&gbnf).expect("valid GBNF");
        assert!(parsed.matches("Delta ist -12,5 vs 5 und 5 (UTF-8 Q4)."));
        assert!(!parsed.matches("Delta ist -12,5 vs 5 und 9 (UTF-8 Q4)."));
        assert!(!parsed.matches("Delta ist 12,5 vs 5 und 5 (UTF-8 Q4)."));

        let legacy = serde_json::json!({
            "content": "Status",
            "probs": [
                { "tok_str": "Stat", "prob": 0.9 },
                { "tok_str": "us", "prob": 0.85 }
            ]
        });
        let u = parse_segment_uncertainty(&legacy).expect("legacy probs");
        assert_eq!(u.token_count, 2);
        assert_eq!(u.low_confidence_tokens, 0);
        assert!(!u.entropy_flag);
    }

    #[test]
    fn lookahead_filter_strips_digit_bleed_on_short_zero_digit_cells_and_preserves_long_prose() {
        let mut short_cell = make_req("Zero network egress");
        short_cell.next_source = Some("Slide 7".into());
        assert_eq!(filter_lookahead_next_source(&short_cell), None);
        assert!(with_filtered_lookahead(&short_cell).next_source.is_none());

        short_cell.next_source = Some("مخرج 7".into());
        assert_eq!(filter_lookahead_next_source(&short_cell), None);

        let mut tagged_short = make_req("<g1>Zero network egress</g1>");
        tagged_short.next_source = Some("Slide 7".into());
        assert_eq!(filter_lookahead_next_source(&tagged_short), None);

        let mut short_no_digits = make_req("Back");
        short_no_digits.next_source = Some("Finish".into());
        assert_eq!(
            filter_lookahead_next_source(&short_no_digits),
            Some("Finish")
        );

        let mut short_with_digits = make_req("Step 1: Verify");
        short_with_digits.next_source = Some("Slide 7".into());
        assert_eq!(
            filter_lookahead_next_source(&short_with_digits),
            Some("Slide 7")
        );

        let mut long_prose = make_req(
            "Local verification confirms strict offline operation across all enterprise document workflows without external network telemetry.",
        );
        long_prose.next_source = Some("Slide 7".into());
        assert_eq!(filter_lookahead_next_source(&long_prose), Some("Slide 7"));
        assert_eq!(
            with_filtered_lookahead(&long_prose).next_source.as_deref(),
            Some("Slide 7")
        );
    }

    #[test]
    fn past_context_filter_drops_digit_pairs_on_short_cells_and_preserves_prose_sentences() {
        use ut_core::prompt::ContextPair;

        let clean_pair = ContextPair {
            source: "Check".into(),
            target: "Prüfung".into(),
        };
        let clean_tagged_pair = ContextPair {
            source: "<g1>Back</g1>".into(),
            target: "<g1>Zurück</g1>".into(),
        };
        let arabic_digit_pair = ContextPair {
            source: "مخرج 7".into(),
            target: "Ausgang 7".into(),
        };
        let target_only_digit_pair = ContextPair {
            source: "Exit".into(),
            target: "Ausgang 7".into(),
        };

        let mut short_cell = make_req("Zero network egress");
        short_cell.past_context = vec![
            clean_pair.clone(),
            arabic_digit_pair.clone(),
            clean_tagged_pair.clone(),
            target_only_digit_pair.clone(),
        ];
        let filtered_short = with_filtered_lookahead(&short_cell);
        assert!(matches!(filtered_short, std::borrow::Cow::Owned(_)));
        assert_eq!(
            filtered_short.past_context,
            vec![clean_pair.clone(), clean_tagged_pair.clone()]
        );

        let mut tagged_short_cell = make_req("<g1>Zero network egress</g1>");
        tagged_short_cell.past_context = vec![clean_pair.clone(), arabic_digit_pair.clone()];
        assert_eq!(
            with_filtered_lookahead(&tagged_short_cell).past_context,
            vec![clean_pair.clone()]
        );

        let mut clean_only_cell = make_req("Zero network egress");
        clean_only_cell.past_context = vec![clean_pair.clone(), clean_tagged_pair.clone()];
        assert!(matches!(
            with_filtered_lookahead(&clean_only_cell),
            std::borrow::Cow::Borrowed(_)
        ));

        for prose in [
            "Zero network egress.",
            "Is network egress zero?",
            "Zero network egress!",
            "Step 1: Verify",
            "Local verification confirms strict offline operation across all enterprise document workflows without external telemetry",
        ] {
            let mut req = make_req(prose);
            req.past_context = vec![clean_pair.clone(), arabic_digit_pair.clone()];
            let filtered = with_filtered_lookahead(&req);
            assert!(
                matches!(filtered, std::borrow::Cow::Borrowed(_)),
                "expected Borrowed for {prose:?}"
            );
            assert_eq!(filtered.past_context.len(), 2, "for {prose:?}");
        }
    }
}
