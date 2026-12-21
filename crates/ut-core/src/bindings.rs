//! Cross-lingual propositional argument, quantity, contrastive-scope, and
//! temporal-phase binding checks without external models or dictionaries.
//! Designed to abstain cleanly under syntactic ambiguity, passive voice,
//! symmetric predicates, or tied transliteration candidates.

use std::collections::{BTreeMap, BTreeSet};

use unicode_segmentation::UnicodeSegmentation;

use crate::glossary::primary_lang;
use crate::ir::Locator;
use crate::qa::numbers_in_prose;
use crate::receipt::{Severity, Warning, WarningCode};

const ENGLISH_SENTENCE_INITIAL_STOPWORDS: &[&str] = &[
    "the",
    "a",
    "an",
    "this",
    "that",
    "these",
    "those",
    "he",
    "she",
    "it",
    "they",
    "we",
    "you",
    "i",
    "my",
    "our",
    "your",
    "his",
    "her",
    "their",
    "its",
    "there",
    "here",
    "when",
    "while",
    "where",
    "if",
    "not",
    "no",
    "only",
    "just",
    "all",
    "every",
    "each",
    "some",
    "any",
    "both",
    "neither",
    "either",
    "after",
    "before",
    "during",
    "until",
    "since",
    "because",
    "although",
    "however",
    "please",
    "users",
    "review",
    "visit",
    "local",
    "never",
    "always",
    "on",
    "in",
    "at",
    "by",
    "for",
    "from",
    "to",
    "with",
    "into",
    "one",
    "two",
    "three",
    "four",
    "five",
    "ten",
    "yes",
    "may",
    "can",
    "must",
    "shall",
    "will",
    "would",
    "should",
    "could",
    "do",
    "does",
    "did",
    "are",
    "is",
    "was",
    "were",
    "yesterday",
    "today",
    "tomorrow",
    "later",
    "meanwhile",
    "soon",
    "recently",
    "initially",
    "finally",
    "already",
    "still",
    "first",
    "next",
];

#[derive(Debug, Clone)]
struct EntitySpan {
    entity_idx: usize,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TemporalPhase {
    Origin,
    Destination,
}

/// Verify propositional bindings (agent/recipient roles, clause-local entity->amount,
/// contrastive negation scope, and origin/destination clock phase) between source and target.
pub(crate) fn check_propositional_bindings(
    src_plain: &str,
    tgt_plain: &str,
    src_locale: &str,
    tgt_locale: &str,
    locator: Option<&Locator>,
) -> Option<Warning> {
    let src_lang = primary_lang(src_locale);
    let tgt_lang = primary_lang(tgt_locale);

    // 1. Temporal phase <-> clock time and directional schedule ranges.
    if let Some(msg) = check_temporal_phase_bindings(src_plain, tgt_plain, src_lang, tgt_lang) {
        return Some(binding_warning(locator, msg));
    }

    // 1b. Named proper-entity substitution or omission across supported Latin/Japanese pairs.
    if let Some(msg) = check_entity_preservation(src_plain, tgt_plain, src_lang, tgt_lang) {
        return Some(binding_warning(locator, msg));
    }

    let entities = extract_source_entities(src_plain);
    if entities.len() < 2 {
        return None;
    }

    let src_spans = match_latin_entities(src_plain, &entities);
    let tgt_spans = match_target_entities(tgt_plain, &entities, tgt_lang);

    let src_distinct: BTreeSet<usize> = src_spans.iter().map(|s| s.entity_idx).collect();
    let tgt_distinct: BTreeSet<usize> = tgt_spans.iter().map(|s| s.entity_idx).collect();
    if src_distinct.len() < 2 || src_distinct != tgt_distinct {
        return None;
    }

    // 2. Clause-local entity <-> amount binding check.
    if let Some(msg) = check_entity_amount_bindings(
        src_plain, tgt_plain, &entities, src_locale, tgt_locale, src_lang, tgt_lang,
    ) {
        return Some(binding_warning(locator, msg));
    }

    // 3. Contrastive negation scope ("in Lyon, not in Bonn").
    if let Some(msg) = check_contrastive_negation_scope(
        src_plain, tgt_plain, &src_spans, &tgt_spans, src_lang, tgt_lang,
    ) {
        return Some(binding_warning(locator, msg));
    }

    // 4. Morphosyntactic transfer role ("Mara paid Nora" vs "Nora paid Mara").
    if src_distinct.len() == 2
        && entities.len() == 2
        && let Some(msg) = check_transfer_role_bindings(
            src_plain, tgt_plain, &src_spans, &tgt_spans, src_lang, tgt_lang,
        )
    {
        return Some(binding_warning(locator, msg));
    }

    None
}

fn binding_warning(locator: Option<&Locator>, message: String) -> Warning {
    Warning {
        code: WarningCode::BindingMismatch,
        severity: Severity::Warning,
        locator: locator.cloned(),
        message,
        detail: None,
    }
}

fn is_sentence_start(text: &str, offset: usize) -> bool {
    let prefix = text[..offset].trim_end();
    prefix.is_empty() || prefix.ends_with(['.', '!', '?', '\n', '。', '！', '？', ':'])
}

fn extract_source_entities(src: &str) -> Vec<String> {
    let mut entities = Vec::new();
    let mut seen_lower = BTreeSet::new();
    for (offset, word) in src.unicode_word_indices() {
        if word.len() < 2 || word.chars().any(|c| !c.is_alphabetic()) {
            continue;
        }
        let mut chars = word.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        if !first.is_uppercase() || !chars.any(|c| c.is_lowercase()) {
            continue;
        }
        let lower = word.to_lowercase();
        if is_sentence_start(src, offset)
            && ENGLISH_SENTENCE_INITIAL_STOPWORDS.contains(&lower.as_str())
        {
            continue;
        }
        if seen_lower.insert(lower) {
            entities.push(word.to_string());
        }
    }
    entities
}

fn strip_elision_prefix(word: &str) -> &str {
    for prefix in [
        "d'",
        "d\u{2019}",
        "l'",
        "l\u{2019}",
        "D'",
        "D\u{2019}",
        "L'",
        "L\u{2019}",
    ] {
        if let Some(rest) = word.strip_prefix(prefix)
            && !rest.is_empty()
        {
            return rest;
        }
    }
    word
}

fn match_latin_entities(text: &str, entities: &[String]) -> Vec<EntitySpan> {
    let entity_lowers: Vec<String> = entities.iter().map(|e| e.to_lowercase()).collect();
    let mut spans = Vec::new();
    for (offset, raw_word) in text.unicode_word_indices() {
        let stripped = strip_elision_prefix(raw_word);
        let delta = raw_word.len().saturating_sub(stripped.len());
        let lower = stripped.to_lowercase();
        if let Some(idx) = entity_lowers.iter().position(|e| *e == lower) {
            spans.push(EntitySpan {
                entity_idx: idx,
                start: offset + delta,
                end: offset + raw_word.len(),
            });
        }
    }
    spans
}

fn match_target_entities(text: &str, entities: &[String], lang: &str) -> Vec<EntitySpan> {
    let mut spans = match_latin_entities(text, entities);
    let matched_count: BTreeSet<usize> = spans.iter().map(|s| s.entity_idx).collect();
    if matched_count.len() < entities.len() && (lang == "ja" || contains_katakana(text)) {
        spans.extend(match_katakana_entities(text, entities, &matched_count));
        spans.sort_by_key(|s| s.start);
    }
    spans
}

fn contains_katakana(text: &str) -> bool {
    text.chars().any(|c| ('\u{30A1}'..='\u{30FA}').contains(&c))
}

fn match_katakana_entities(
    text: &str,
    entities: &[String],
    already_matched: &BTreeSet<usize>,
) -> Vec<EntitySpan> {
    let src_keys: Vec<(usize, String)> = entities
        .iter()
        .enumerate()
        .filter(|(i, _)| !already_matched.contains(i))
        .map(|(i, name)| (i, latin_phonetic_skeleton(name)))
        .collect();

    let mut kat_spans = Vec::new();
    let mut run_start: Option<usize> = None;
    for (idx, ch) in text.char_indices() {
        let is_kat = ('\u{30A1}'..='\u{30FA}').contains(&ch) || matches!(ch, 'ー' | '・');
        match (run_start, is_kat) {
            (None, true) => run_start = Some(idx),
            (Some(start), false) => {
                kat_spans.push((start, idx));
                run_start = None;
            }
            _ => {}
        }
    }
    if let Some(start) = run_start {
        kat_spans.push((start, text.len()));
    }

    let mut out = Vec::new();
    for (start, end) in kat_spans {
        let raw_kat = &text[start..end];
        if raw_kat.chars().count() < 2 {
            continue;
        }
        let kat_rom = katakana_to_phonetic(raw_kat);
        let kat_key = latin_phonetic_skeleton(&kat_rom);
        if kat_key.is_empty() {
            continue;
        }
        let mut best: Option<(usize, usize)> = None;
        let mut second_dist = usize::MAX;
        for (entity_idx, src_key) in &src_keys {
            let d = levenshtein(&kat_key, src_key);
            let max_len = kat_key.chars().count().max(src_key.chars().count());
            let limit = (max_len / 3).max(1);
            if d <= limit {
                match best {
                    None => best = Some((*entity_idx, d)),
                    Some((_, best_d)) if d < best_d => {
                        second_dist = best_d;
                        best = Some((*entity_idx, d));
                    }
                    Some((_, _)) => {
                        second_dist = second_dist.min(d);
                    }
                }
            } else {
                second_dist = second_dist.min(d);
            }
        }
        if let Some((entity_idx, best_d)) = best
            && best_d < second_dist
        {
            out.push(EntitySpan {
                entity_idx,
                start,
                end,
            });
        }
    }
    out
}

fn levenshtein(a: &str, b: &str) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=bc.len()).collect();
    let mut curr = vec![0usize; bc.len() + 1];
    for (i, &ca) in ac.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in bc.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (curr[j] + 1).min(prev[j + 1] + 1).min(prev[j] + cost);
        }
        prev.clone_from(&curr);
    }
    prev[bc.len()]
}

fn latin_phonetic_skeleton(raw: &str) -> String {
    let lower = raw.to_lowercase().replace("ph", "f").replace("qu", "k");
    let mut out = String::with_capacity(lower.len());
    let chars: Vec<char> = lower.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphabetic() {
            continue;
        }
        let mapped = match ch {
            'l' => 'r',
            'v' => 'b',
            'j' => 'y',
            'c' => {
                if chars.get(i + 1).is_some_and(|n| matches!(n, 'e' | 'i')) {
                    's'
                } else {
                    'k'
                }
            }
            'z' => 'z',
            other => other,
        };
        if !out.ends_with(mapped) {
            out.push(mapped);
        }
    }
    // Trim Japanese epenthetic trailing '-u' after a consonant (e.g. トマス -> tomasu -> tomas).
    if out.ends_with('u')
        && out.len() >= 4
        && out
            .as_bytes()
            .get(out.len() - 2)
            .is_some_and(|b| !matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'))
    {
        out.pop();
    }
    out
}

fn katakana_to_phonetic(kat: &str) -> String {
    let chars: Vec<char> = kat.chars().collect();
    let mut out = String::with_capacity(chars.len() * 2);
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();
        if let Some(n) = next
            && let Some(digraph) = kat_digraph(ch, n)
        {
            out.push_str(digraph);
            i += 2;
            continue;
        }
        if let Some(syll) = kat_single(ch) {
            out.push_str(syll);
        }
        i += 1;
    }
    out
}

fn kat_digraph(a: char, b: char) -> Option<&'static str> {
    let out = match (a, b) {
        ('キ', 'ャ') => "kya",
        ('キ', 'ュ') => "kyu",
        ('キ', 'ョ') => "kyo",
        ('シ', 'ャ') => "sha",
        ('シ', 'ュ') => "shu",
        ('シ', 'ェ') => "she",
        ('シ', 'ョ') => "sho",
        ('チ', 'ャ') => "cha",
        ('チ', 'ュ') => "chu",
        ('チ', 'ェ') => "che",
        ('チ', 'ョ') => "cho",
        ('ニ', 'ャ') => "nya",
        ('ニ', 'ュ') => "nyu",
        ('ニ', 'ョ') => "nyo",
        ('ヒ', 'ャ') => "hya",
        ('ヒ', 'ュ') => "hyu",
        ('ヒ', 'ョ') => "hyo",
        ('ミ', 'ャ') => "mya",
        ('ミ', 'ュ') => "myu",
        ('ミ', 'ョ') => "myo",
        ('リ', 'ャ') => "rya",
        ('リ', 'ュ') => "ryu",
        ('リ', 'ョ') => "ryo",
        ('ギ', 'ャ') => "gya",
        ('ギ', 'ュ') => "gyu",
        ('ギ', 'ョ') => "gyo",
        ('ジ', 'ャ') => "ja",
        ('ジ', 'ュ') => "ju",
        ('ジ', 'ェ') => "je",
        ('ジ', 'ョ') => "jo",
        ('ビ', 'ャ') => "bya",
        ('ビ', 'ュ') => "byu",
        ('ビ', 'ョ') => "byo",
        ('ピ', 'ャ') => "pya",
        ('ピ', 'ュ') => "pyu",
        ('ピ', 'ョ') => "pyo",
        ('テ', 'ィ') => "ti",
        ('デ', 'ィ') => "di",
        ('テ', 'ュ') => "tyu",
        ('デ', 'ュ') => "dyu",
        ('ト', 'ゥ') => "tu",
        ('ド', 'ゥ') => "du",
        ('フ', 'ァ') => "fa",
        ('フ', 'ィ') => "fi",
        ('フ', 'ェ') => "fe",
        ('フ', 'ォ') => "fo",
        ('ヴ', 'ァ') => "ba",
        ('ヴ', 'ィ') => "bi",
        ('ヴ', 'ェ') => "be",
        ('ヴ', 'ォ') => "bo",
        ('ウ', 'ィ') => "wi",
        ('ウ', 'ェ') => "we",
        ('ウ', 'ォ') => "wo",
        ('ツ', 'ァ') => "tsa",
        _ => return None,
    };
    Some(out)
}

fn kat_single(c: char) -> Option<&'static str> {
    let out = match c {
        'ア' | 'ァ' => "a",
        'イ' | 'ィ' => "i",
        'ウ' | 'ゥ' => "u",
        'エ' | 'ェ' => "e",
        'オ' | 'ォ' => "o",
        'カ' => "ka",
        'キ' => "ki",
        'ク' => "ku",
        'ケ' => "ke",
        'コ' => "ko",
        'サ' => "sa",
        'シ' => "shi",
        'ス' => "su",
        'セ' => "se",
        'ソ' => "so",
        'タ' => "ta",
        'チ' => "chi",
        'ツ' => "tsu",
        'テ' => "te",
        'ト' => "to",
        'ナ' => "na",
        'ニ' => "ni",
        'ヌ' => "nu",
        'ネ' => "ne",
        'ノ' => "no",
        'ハ' => "ha",
        'ヒ' => "hi",
        'フ' => "fu",
        'ヘ' => "he",
        'ホ' => "ho",
        'マ' => "ma",
        'ミ' => "mi",
        'ム' => "mu",
        'メ' => "me",
        'モ' => "mo",
        'ヤ' | 'ャ' => "ya",
        'ユ' | 'ュ' => "yu",
        'ヨ' | 'ョ' => "yo",
        'ラ' => "ra",
        'リ' => "ri",
        'ル' => "ru",
        'レ' => "re",
        'ロ' => "ro",
        'ワ' => "wa",
        'ヲ' => "o",
        'ン' => "n",
        'ガ' => "ga",
        'ギ' => "gi",
        'グ' => "gu",
        'ゲ' => "ge",
        'ゴ' => "go",
        'ザ' => "za",
        'ジ' => "ji",
        'ズ' => "zu",
        'ゼ' => "ze",
        'ゾ' => "zo",
        'ダ' => "da",
        'ヂ' => "ji",
        'ヅ' => "zu",
        'デ' => "de",
        'ド' => "do",
        'バ' => "ba",
        'ビ' => "bi",
        'ブ' => "bu",
        'ベ' => "be",
        'ボ' => "bo",
        'パ' => "pa",
        'ピ' => "pi",
        'プ' => "pu",
        'ペ' => "pe",
        'ポ' => "po",
        'ヴ' => "bu",
        _ => return None,
    };
    Some(out)
}

fn split_clauses(text: &str, lang: &str) -> Vec<String> {
    let mut clauses = Vec::new();
    let mut current = String::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();

    for idx in 0..chars.len() {
        let (byte_pos, ch) = chars[idx];
        let prev = idx.checked_sub(1).map(|p| chars[p].1);
        let next = chars.get(idx + 1).map(|n| n.1);

        let hard_punct = matches!(
            ch,
            ';' | '；' | '!' | '！' | '?' | '？' | '\n' | '、' | '。' | '，'
        );
        let sentence_period = ch == '.'
            && !prev.is_some_and(|p| p.is_ascii_digit())
            && !next.is_some_and(|n| n.is_ascii_digit())
            && !text[..byte_pos].to_ascii_lowercase().ends_with("kl");
        let clause_comma = ch == ','
            && !(prev.is_some_and(|p| p.is_ascii_digit())
                && next.is_some_and(|n| n.is_ascii_digit()));

        if hard_punct || sentence_period || clause_comma {
            if !current.trim().is_empty() {
                clauses.push(current.trim().to_string());
            }
            current.clear();
            continue;
        }
        current.push(ch);
    }
    if !current.trim().is_empty() {
        clauses.push(current.trim().to_string());
    }

    let coordinators: &[&str] = match lang {
        "en" => &["and", "but", "while", "whereas", "then"],
        "de" => &["und", "aber", "während", "sondern", "dann"],
        "fr" => &["et", "mais", "alors", "puis"],
        "es" => &["y", "pero", "mientras", "luego"],
        "it" => &["e", "ma", "mentre", "poi"],
        "pt" => &["e", "mas", "porém", "enquanto", "depois"],
        "nl" => &["en", "maar", "terwijl", "daarna"],
        _ => &[],
    };
    if coordinators.is_empty() {
        return clauses;
    }

    let mut out = Vec::new();
    for clause in clauses {
        let mut buf = String::new();
        for tok in clause.split_whitespace() {
            let clean = tok.to_lowercase();
            if coordinators.contains(&clean.as_str()) {
                if !buf.trim().is_empty() {
                    out.push(buf.trim().to_string());
                    buf.clear();
                }
            } else {
                if !buf.is_empty() {
                    buf.push(' ');
                }
                buf.push_str(tok);
            }
        }
        if !buf.trim().is_empty() {
            out.push(buf.trim().to_string());
        }
    }
    out
}

fn check_entity_amount_bindings(
    src_plain: &str,
    tgt_plain: &str,
    entities: &[String],
    src_locale: &str,
    tgt_locale: &str,
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    let extract_side = |text: &str,
                        locale: &str,
                        lang: &str|
     -> Option<BTreeSet<(usize, String)>> {
        let mut pairs = BTreeSet::new();
        let mut seen_entities = BTreeSet::new();
        let mut seen_nums = BTreeSet::new();
        for clause in split_clauses(text, lang) {
            let spans = match_target_entities(&clause, entities, lang);
            let distinct_ents: BTreeSet<usize> = spans.iter().map(|s| s.entity_idx).collect();
            let (nums_map, _) = numbers_in_prose(&clause, locale);
            // Ignore clock values (`HH:MM`) in amount binding check.
            let non_clock_nums: Vec<(String, usize)> = nums_map
                .into_iter()
                .filter(|(k, _)| !k.contains(':'))
                .collect();
            if distinct_ents.is_empty() && non_clock_nums.is_empty() {
                continue;
            }
            if distinct_ents.len() != 1 || non_clock_nums.len() != 1 || non_clock_nums[0].1 != 1 {
                return None;
            }
            let ent = *distinct_ents.iter().next()?;
            let num = non_clock_nums[0].0.clone();
            seen_entities.insert(ent);
            seen_nums.insert(num.clone());
            pairs.insert((ent, num));
        }
        (pairs.len() >= 2 && seen_entities.len() == pairs.len() && seen_nums.len() == pairs.len())
            .then_some(pairs)
    };

    let src_pairs = extract_side(src_plain, src_locale, src_lang)?;
    let tgt_pairs = extract_side(tgt_plain, tgt_locale, tgt_lang)?;
    let src_ents: BTreeSet<usize> = src_pairs.iter().map(|p| p.0).collect();
    let tgt_ents: BTreeSet<usize> = tgt_pairs.iter().map(|p| p.0).collect();
    let src_nums: BTreeSet<&str> = src_pairs.iter().map(|p| p.1.as_str()).collect();
    let tgt_nums: BTreeSet<&str> = tgt_pairs.iter().map(|p| p.1.as_str()).collect();
    if src_pairs.len() == tgt_pairs.len()
        && src_ents == tgt_ents
        && src_nums == tgt_nums
        && src_pairs != tgt_pairs
    {
        return Some(
            "Check numeric bindings across clauses: an amount appears attached to a different entity."
                .into(),
        );
    }
    None
}

fn check_contrastive_negation_scope(
    src_plain: &str,
    tgt_plain: &str,
    src_spans: &[EntitySpan],
    tgt_spans: &[EntitySpan],
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    let src_neg = find_contrastive_negated_entity(src_plain, src_spans, src_lang)?;
    let tgt_neg = find_contrastive_negated_entity(tgt_plain, tgt_spans, tgt_lang)?;
    if src_neg != tgt_neg {
        return Some(
            "Check contrastive negation: the negated name or place switched between source and translation."
                .into(),
        );
    }
    None
}

fn find_contrastive_negated_entity(text: &str, spans: &[EntitySpan], lang: &str) -> Option<usize> {
    if lang == "ja" {
        let mut found: Option<usize> = None;
        for span in spans {
            let tail = &text[span.end..];
            let trimmed_tail = tail
                .strip_prefix("さん")
                .or_else(|| tail.strip_prefix("様"))
                .or_else(|| tail.strip_prefix("氏"))
                .unwrap_or(tail);
            let after_particle = trimmed_tail
                .strip_prefix('で')
                .or_else(|| trimmed_tail.strip_prefix('に'))
                .or_else(|| trimmed_tail.strip_prefix("から"))
                .or_else(|| trimmed_tail.strip_prefix('へ'))
                .unwrap_or(trimmed_tail);
            let is_neg = trimmed_tail.starts_with("ではなく")
                || trimmed_tail.starts_with("ではない")
                || trimmed_tail.starts_with("ではありません")
                || trimmed_tail.starts_with("じゃなくて")
                || after_particle.starts_with("ではなく")
                || after_particle.starts_with("ではない")
                || after_particle.starts_with("ではありません")
                || after_particle.starts_with("じゃなくて");
            if is_neg {
                match found {
                    None => found = Some(span.entity_idx),
                    Some(prev) if prev != span.entity_idx => return None,
                    _ => {}
                }
            }
        }
        return found;
    }

    let neg_words: &[&str] = match lang {
        "en" => &["not"],
        "de" => &["nicht"],
        "fr" => &["pas"],
        "es" => &["no"],
        "it" => &["non"],
        "pt" => &["não"],
        "nl" => &["niet"],
        _ => return None,
    };
    let preps: &[&str] = &[
        "in", "at", "on", "to", "from", "for", "by", "à", "a", "au", "aux", "en", "dans", "par",
        "de", "du", "em", "no", "na", "nach", "zu", "bei", "aus", "van", "naar", "bij", "aan",
    ];

    let words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    let mut found: Option<usize> = None;
    for (idx, &(neg_off, w)) in words.iter().enumerate() {
        let lower = w.to_lowercase();
        if !neg_words.contains(&lower.as_str()) {
            continue;
        }
        // Scan up to 3 words ahead before any clause break, allowing only prepositions before entity.
        for &(cand_off, _) in words.iter().skip(idx + 1).take(3) {
            let between = &text[neg_off + w.len()..cand_off];
            if between.contains(['.', ',', ';', ':', '!', '?', '\n']) {
                break;
            }
            if let Some(span) = spans.iter().find(|s| s.start == cand_off) {
                let mid_ok = between
                    .split_whitespace()
                    .all(|m| preps.contains(&m.to_lowercase().as_str()));
                if mid_ok {
                    match found {
                        None => found = Some(span.entity_idx),
                        Some(prev) if prev != span.entity_idx => return None,
                        _ => {}
                    }
                }
                break;
            }
            let cand_lower = words
                .iter()
                .find(|&&(o, _)| o == cand_off)
                .map(|(_, s)| s.to_lowercase())
                .unwrap_or_default();
            if !preps.contains(&cand_lower.as_str()) {
                break;
            }
        }
    }
    found
}

fn fold_ascii_latin(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let lower = ch.to_ascii_lowercase();
        match lower {
            'ä' | 'á' | 'à' | 'â' | 'ã' | 'å' => out.push('a'),
            'é' | 'è' | 'ê' | 'ë' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' => out.push('i'),
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ü' => out.push('u'),
            'ñ' => out.push('n'),
            'ç' => out.push('c'),
            'ß' => out.push_str("ss"),
            'ý' | 'ÿ' => out.push('y'),
            'ž' => out.push('z'),
            'š' => out.push('s'),
            'č' => out.push('c'),
            'ł' => out.push('l'),
            _ => {
                for lc in ch.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

fn exonym_cluster(word: &str) -> Option<&'static str> {
    let f = fold_ascii_latin(word.trim());
    match f.as_str() {
        "germany" | "deutschland" | "allemagne" | "alemania" | "germania" | "alemanha"
        | "duitsland" | "ドイツ" => Some("country:de"),
        "france" | "frankreich" | "francia" | "franca" | "frankrijk" | "フランス" => {
            Some("country:fr")
        }
        "spain" | "spanien" | "espagne" | "espana" | "spagna" | "espanha" | "spanje"
        | "スペイン" => Some("country:es"),
        "italy" | "italien" | "italie" | "italia" | "イタリア" => Some("country:it"),
        "japan" | "giappone" | "japao" | "japon" | "日本" | "ニホン" | "ニッポン" => {
            Some("country:jp")
        }
        "england" | "britain" | "grossbritannien" | "royaume-uni" | "イギリス" => {
            Some("country:uk")
        }
        "switzerland" | "schweiz" | "suisse" | "suiza" | "svizzera" | "suica" | "zwitserland"
        | "スイス" => Some("country:ch"),
        "austria" | "osterreich" | "autriche" | "oostenrijk" | "オーストリア" => {
            Some("country:at")
        }
        "netherlands" | "niederlande" | "pays-bas" | "holland" | "nederland" | "オランダ" => {
            Some("country:nl")
        }
        "portugal" | "ポルトガル" => Some("country:pt"),
        "belgium" | "belgien" | "belgique" | "belgica" | "belgio" | "belgie" | "ベルギー" => {
            Some("country:be")
        }
        "london" | "londres" | "londra" | "londen" | "ロンドン" => Some("city:london"),
        "munich" | "munchen" | "monaco" | "munique" | "ミュンヘン" => Some("city:munich"),
        "vienna" | "wien" | "vienne" | "viena" | "wenen" | "ウィーン" => Some("city:vienna"),
        "rome" | "rom" | "roma" | "ローマ" => Some("city:rome"),
        "milan" | "mailand" | "milano" | "milao" | "milaan" | "ミラノ" => Some("city:milan"),
        "venice" | "venedig" | "venise" | "venecia" | "venezia" | "veneza" | "venetie"
        | "ベネチア" | "ヴェネツィア" => Some("city:venice"),
        "cologne" | "koln" | "colonia" | "keulen" | "ケルン" => Some("city:cologne"),
        "nuremberg" | "nurnberg" | "norimberga" => Some("city:nuremberg"),
        "geneva" | "genf" | "geneve" | "ginebra" | "ginevra" | "genebra" | "ジュネーブ"
        | "ジュネーヴ" => Some("city:geneva"),
        "zurich" | "zurigo" | "チューリッヒ" => Some("city:zurich"),
        "brussels" | "brussel" | "bruxelles" | "bruselas" | "bruxelas" | "ブリュッセル" => {
            Some("city:brussels")
        }
        "lisbon" | "lissabon" | "lisbonne" | "lisboa" | "リスボン" => Some("city:lisbon"),
        "athens" | "athen" | "athenes" | "atenas" | "atene" | "athene" | "アテネ" => {
            Some("city:athens")
        }
        "cairo" | "kairo" | "le caire" | "el cairo" | "カイロ" => Some("city:cairo"),
        "moscow" | "moskau" | "moscou" | "moscu" | "mosca" | "moscovo" | "moskou" | "モスクワ" => {
            Some("city:moscow")
        }
        "beijing" | "peking" | "pekin" | "pequim" | "北京" | "ペキン" => Some("city:beijing"),
        "tokyo" | "tokio" | "東京" | "トウキョウ" => Some("city:tokyo"),
        "osaka" | "大阪" | "オオサカ" => Some("city:osaka"),
        "kyoto" | "京都" | "キョウト" => Some("city:kyoto"),
        "warsaw" | "warschau" | "varsovie" | "varsovia" | "varsavia" | "ワルシャワ" => {
            Some("city:warsaw")
        }
        "prague" | "prag" | "praga" | "praag" | "プラハ" => Some("city:prague"),
        "danube" | "donau" | "danubio" => Some("geo:danube"),
        "rhine" | "rhein" | "rhin" | "reno" | "rijn" => Some("geo:rhine"),
        "alps" | "alpen" | "alpes" | "alpi" | "アルプス" => Some("geo:alps"),
        _ => None,
    }
}

fn is_non_entity_capitalized_word(word: &str) -> bool {
    if word.chars().all(|c| !c.is_lowercase()) {
        return true;
    }
    let f = fold_ascii_latin(word);
    matches!(
        f.as_str(),
        "january"
            | "february"
            | "march"
            | "april"
            | "may"
            | "june"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "januar"
            | "februar"
            | "marz"
            | "mai"
            | "juni"
            | "juli"
            | "oktober"
            | "dezember"
            | "janvier"
            | "fevrier"
            | "mars"
            | "avril"
            | "juin"
            | "juillet"
            | "aout"
            | "septembre"
            | "octobre"
            | "novembre"
            | "decembre"
            | "enero"
            | "febrero"
            | "marzo"
            | "abril"
            | "mayo"
            | "junio"
            | "julio"
            | "agosto"
            | "septiembre"
            | "octubre"
            | "noviembre"
            | "diciembre"
            | "monday"
            | "tuesday"
            | "wednesday"
            | "thursday"
            | "friday"
            | "saturday"
            | "sunday"
            | "montag"
            | "dienstag"
            | "mittwoch"
            | "donnerstag"
            | "freitag"
            | "samstag"
            | "sonnabend"
            | "sonntag"
            | "lundi"
            | "mardi"
            | "mercredi"
            | "jeudi"
            | "vendredi"
            | "samedi"
            | "dimanche"
            | "lunes"
            | "martes"
            | "miercoles"
            | "jueves"
            | "viernes"
            | "sabado"
            | "domingo"
            | "lunedi"
            | "martedi"
            | "mercoledi"
            | "giovedi"
            | "venerdi"
            | "sabato"
            | "domenica"
            | "maandag"
            | "dinsdag"
            | "woensdag"
            | "donderdag"
            | "vrijdag"
            | "zaterdag"
            | "zondag"
            | "mr"
            | "mrs"
            | "ms"
            | "dr"
            | "prof"
            | "sir"
            | "madam"
            | "herr"
            | "frau"
            | "monsieur"
            | "madame"
            | "senor"
            | "senora"
            | "signor"
            | "signora"
            | "senhor"
            | "senhora"
            | "english"
            | "german"
            | "french"
            | "spanish"
            | "italian"
            | "portuguese"
            | "dutch"
            | "japanese"
            | "chinese"
            | "korean"
            | "deutsch"
            | "englisch"
            | "franzosisch"
            | "euro"
            | "euros"
            | "dollar"
            | "dollars"
            | "franc"
            | "francs"
            | "yen"
            | "pound"
            | "pounds"
    )
}

fn target_has_entity_or_exonym(tgt_plain: &str, tgt_lang: &str, entity: &str) -> bool {
    let folded_entity = fold_ascii_latin(entity);
    if !match_target_entities(tgt_plain, &[entity.to_string()], tgt_lang).is_empty() {
        return true;
    }
    let cluster = exonym_cluster(entity);
    for (_, raw_word) in tgt_plain.unicode_word_indices() {
        let cleaned = strip_elision_prefix(raw_word)
            .trim_end_matches("'s")
            .trim_end_matches("’s");
        let folded_w = fold_ascii_latin(cleaned);
        if folded_w == folded_entity
            || (folded_entity.len() >= 4
                && folded_w.len() >= folded_entity.len()
                && folded_w.starts_with(&folded_entity))
        {
            return true;
        }
        if let Some(c) = cluster
            && exonym_cluster(cleaned) == Some(c)
        {
            return true;
        }
    }
    if let Some(c) = cluster
        && contains_katakana(tgt_plain)
    {
        for tok in
            tgt_plain.split(|ch: char| !('\u{30A1}'..='\u{30FA}').contains(&ch) && ch != 'ー')
        {
            if !tok.is_empty() && exonym_cluster(tok) == Some(c) {
                return true;
            }
        }
    }
    if let Some(c) = cluster
        && (tgt_lang == "ja"
            || tgt_plain
                .chars()
                .any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch)))
    {
        for kanji_form in [
            "日本",
            "東京",
            "大阪",
            "京都",
            "北京",
            "ドイツ",
            "フランス",
            "イギリス",
        ] {
            if tgt_plain.contains(kanji_form) && exonym_cluster(kanji_form) == Some(c) {
                return true;
            }
        }
    }
    false
}

fn check_entity_preservation(
    src_plain: &str,
    tgt_plain: &str,
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    const LATIN_LANGS: &[&str] = &["en", "de", "fr", "es", "it", "pt", "nl"];
    if src_lang == "de" || !LATIN_LANGS.contains(&src_lang) || !LATIN_LANGS.contains(&tgt_lang) {
        return None;
    }
    let mut all_entities = Vec::new();
    let mut seen = BTreeSet::new();
    for (offset, word) in src_plain.unicode_word_indices() {
        if word.len() < 2 || word.chars().any(|c| !c.is_alphabetic()) {
            continue;
        }
        let mut chars = word.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        if !first.is_uppercase()
            || !chars.any(|c| c.is_lowercase())
            || is_non_entity_capitalized_word(word)
        {
            continue;
        }
        let sent_start = is_sentence_start(src_plain, offset);
        let lower = word.to_lowercase();
        if sent_start && ENGLISH_SENTENCE_INITIAL_STOPWORDS.contains(&lower.as_str()) {
            continue;
        }
        if seen.insert(lower) {
            all_entities.push((word.to_string(), sent_start));
        }
    }
    if all_entities.is_empty() {
        return None;
    }
    let mut missing = Vec::new();
    for (entity, sent_start) in &all_entities {
        // Sentence-initial words in non-German sources can be ordinary nouns, imperatives, or
        // adverbs, so only enforce mid-sentence proper-entity preservation here.
        if *sent_start || target_has_entity_or_exonym(tgt_plain, tgt_lang, entity) {
            continue;
        }
        missing.push(entity.clone());
    }
    if !missing.is_empty() {
        return Some(format!(
            "Check named entity fidelity: `{}` appears in source without a matching name or exonym in target.",
            missing[0]
        ));
    }
    None
}

fn check_temporal_phase_bindings(
    src_plain: &str,
    tgt_plain: &str,
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    if let Some(msg) = check_directional_time_or_day_range(src_plain, tgt_plain, src_lang, tgt_lang)
    {
        return Some(msg);
    }
    let side_phases = |text: &str, lang: &str| -> Option<BTreeMap<String, TemporalPhase>> {
        let mut by_clock: BTreeMap<String, TemporalPhase> = BTreeMap::new();
        for clause in split_clauses(text, lang) {
            let (nums, _) = numbers_in_prose(&clause, lang);
            let clocks: Vec<String> = nums
                .into_iter()
                .filter(|(k, c)| k.contains(':') && *c == 1)
                .map(|(k, _)| k)
                .collect();
            if clocks.len() != 1 {
                if clocks.len() > 1 {
                    return None;
                }
                continue;
            }
            let phase = classify_temporal_phase(&clause, lang)?;
            by_clock.insert(clocks[0].clone(), phase);
        }
        let has_origin = by_clock.values().any(|&p| p == TemporalPhase::Origin);
        let has_dest = by_clock.values().any(|&p| p == TemporalPhase::Destination);
        (by_clock.len() >= 2 && has_origin && has_dest).then_some(by_clock)
    };

    let src_map = side_phases(src_plain, src_lang)?;
    let tgt_map = side_phases(tgt_plain, tgt_lang)?;
    let src_keys: BTreeSet<&str> = src_map.keys().map(String::as_str).collect();
    let tgt_keys: BTreeSet<&str> = tgt_map.keys().map(String::as_str).collect();
    if src_keys == tgt_keys && src_map != tgt_map {
        return Some(
            "Check time bindings: departure/start and arrival/end times swapped between clauses."
                .into(),
        );
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RangeToken {
    key: String,
    start: usize,
    end: usize,
}

fn weekday_canonical(word: &str) -> Option<&'static str> {
    let f = fold_ascii_latin(word);
    match f.as_str() {
        "monday" | "montag" | "lundi" | "lunes" | "lunedi" | "segunda" | "maandag" | "月曜"
        | "月曜日" => Some("day:mon"),
        "tuesday" | "dienstag" | "mardi" | "martes" | "martedi" | "terca" | "dinsdag" | "火曜"
        | "火曜日" => Some("day:tue"),
        "wednesday" | "mittwoch" | "mercredi" | "miercoles" | "mercoledi" | "quarta"
        | "woensdag" | "水曜" | "水曜日" => Some("day:wed"),
        "thursday" | "donnerstag" | "jeudi" | "jueves" | "giovedi" | "quinta" | "donderdag"
        | "木曜" | "木曜日" => Some("day:thu"),
        "friday" | "freitag" | "vendredi" | "viernes" | "venerdi" | "sexta" | "vrijdag"
        | "金曜" | "金曜日" => Some("day:fri"),
        "saturday" | "samstag" | "sonnabend" | "samedi" | "sabado" | "sabato" | "zaterdag"
        | "土曜" | "土曜日" => Some("day:sat"),
        "sunday" | "sonntag" | "dimanche" | "domingo" | "domenica" | "zondag" | "日曜"
        | "日曜日" => Some("day:sun"),
        _ => None,
    }
}

fn extract_clock_tokens(text: &str) -> Vec<RangeToken> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i - start <= 2 && i < bytes.len() && bytes[i] == b':' {
            let min_start = i + 1;
            if min_start + 1 < bytes.len()
                && bytes[min_start].is_ascii_digit()
                && bytes[min_start + 1].is_ascii_digit()
                && !bytes.get(min_start + 2).is_some_and(u8::is_ascii_digit)
            {
                let hh: u32 = text[start..i].parse().unwrap_or(99);
                let mm: u32 = text[min_start..min_start + 2].parse().unwrap_or(99);
                if hh <= 24 && mm <= 59 {
                    out.push(RangeToken {
                        key: format!("{hh:02}:{mm:02}"),
                        start,
                        end: min_start + 2,
                    });
                    i = min_start + 2;
                    continue;
                }
            }
        }
    }
    out
}

fn extract_weekday_tokens(text: &str) -> Vec<RangeToken> {
    let mut out = Vec::new();
    for (offset, word) in text.unicode_word_indices() {
        if let Some(canon) = weekday_canonical(word) {
            out.push(RangeToken {
                key: canon.to_string(),
                start: offset,
                end: offset + word.len(),
            });
            continue;
        }
        if let Some(base) = word.split('-').next()
            && let Some(canon) = weekday_canonical(base)
        {
            out.push(RangeToken {
                key: canon.to_string(),
                start: offset,
                end: offset + word.len(),
            });
        }
    }
    if out.is_empty() {
        for ja_day in [
            "月曜日",
            "火曜日",
            "水曜日",
            "木曜日",
            "金曜日",
            "土曜日",
            "日曜日",
            "月曜",
            "火曜",
            "水曜",
            "木曜",
            "金曜",
            "土曜",
            "日曜",
        ] {
            if let Some(pos) = text.find(ja_day)
                && !out.iter().any(|t| pos >= t.start && pos < t.end)
                && let Some(canon) = weekday_canonical(ja_day)
            {
                out.push(RangeToken {
                    key: canon.to_string(),
                    start: pos,
                    end: pos + ja_day.len(),
                });
            }
        }
        out.sort_by_key(|t| t.start);
    }
    out
}

fn match_directional_range_pair(
    text: &str,
    lang: &str,
    tokens: &[RangeToken],
) -> Option<(String, String)> {
    if tokens.len() != 2 || tokens[0].key == tokens[1].key {
        return None;
    }
    let a = &tokens[0];
    let b = &tokens[1];
    let between_raw = &text[a.end..b.start];
    if between_raw.contains(['.', '!', '?', ';', '\n']) {
        return None;
    }
    let between = between_raw.trim().to_lowercase();
    let after_b = text[b.end..].trim_start();
    let prefix_last = text[..a.start]
        .unicode_words()
        .next_back()
        .map(str::to_lowercase)
        .unwrap_or_default();

    let is_bare_dash = matches!(
        between.as_str(),
        "-" | "–" | "—" | "->" | "〜" | "～" | "to" | "bis" | "until" | "till"
    );
    let directed = if is_bare_dash {
        true
    } else if lang == "ja" {
        between_raw.contains("から") && (after_b.starts_with("まで") || between_raw.contains("〜"))
    } else {
        let valid_start = match lang {
            "en" => matches!(prefix_last.as_str(), "from"),
            "de" => matches!(prefix_last.as_str(), "von" | "vom"),
            "fr" => matches!(prefix_last.as_str(), "de" | "du" | "dès"),
            "es" => matches!(prefix_last.as_str(), "de" | "desde" | "del"),
            "it" => matches!(prefix_last.as_str(), "da" | "dal" | "dalle" | "dall"),
            "pt" => matches!(prefix_last.as_str(), "de" | "das" | "do" | "da"),
            "nl" => matches!(prefix_last.as_str(), "van"),
            _ => false,
        };
        let end_markers: &[&str] = match lang {
            "en" => &["to", "until", "till", "through"],
            "de" => &["bis", "auf", "zu", "zum", "zur"],
            "fr" => &["à", "a", "au", "aux", "jusqu'à", "jusqu'au"],
            "es" => &["a", "al", "hasta"],
            "it" => &["a", "al", "alle", "all", "fino"],
            "pt" => &["a", "ao", "às", "as", "até"],
            "nl" => &["tot", "naar", "op"],
            _ => &[],
        };
        let between_has_end = between
            .unicode_words()
            .any(|w| end_markers.contains(&w.to_lowercase().as_str()));
        valid_start && between_has_end
    };

    directed.then(|| (a.key.clone(), b.key.clone()))
}

fn check_directional_time_or_day_range(
    src_plain: &str,
    tgt_plain: &str,
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    let src_clocks = extract_clock_tokens(src_plain);
    let tgt_clocks = extract_clock_tokens(tgt_plain);
    if let (Some((sa, sb)), Some((ta, tb))) = (
        match_directional_range_pair(src_plain, src_lang, &src_clocks),
        match_directional_range_pair(tgt_plain, tgt_lang, &tgt_clocks),
    ) && sa == tb
        && sb == ta
    {
        return Some(
            "Check time range bounds: start and end times swapped between source and translation."
                .into(),
        );
    }

    let src_days = extract_weekday_tokens(src_plain);
    let tgt_days = extract_weekday_tokens(tgt_plain);
    if let (Some((sa, sb)), Some((ta, tb))) = (
        match_directional_range_pair(src_plain, src_lang, &src_days),
        match_directional_range_pair(tgt_plain, tgt_lang, &tgt_days),
    ) && sa == tb
        && sb == ta
    {
        return Some(
            "Check schedule bounds: original and target weekdays swapped between source and translation."
                .into(),
        );
    }
    None
}

fn classify_temporal_phase(clause: &str, lang: &str) -> Option<TemporalPhase> {
    if lang == "ja" {
        let origin = ["出発", "発車", "開館", "開店", "開演", "開始"]
            .iter()
            .any(|p| clause.contains(p));
        let dest = ["到着", "終着", "閉館", "閉店", "閉演", "終了"]
            .iter()
            .any(|p| clause.contains(p));
        return match (origin, dest) {
            (true, false) => Some(TemporalPhase::Origin),
            (false, true) => Some(TemporalPhase::Destination),
            _ => None,
        };
    }

    let lower = clause.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    let has_any = |list: &[&str]| words.iter().any(|w| list.contains(w));

    let origin = has_any(&[
        "leave",
        "leaves",
        "left",
        "leaving",
        "depart",
        "departs",
        "departed",
        "departure",
        "abfährt",
        "abfahrt",
        "abfahren",
        "start",
        "starts",
        "started",
        "startet",
        "begin",
        "begins",
        "began",
        "beginnt",
        "part",
        "partir",
        "départ",
        "sale",
        "salida",
        "parte",
        "partenza",
        "partida",
        "vertrekt",
        "vertrek",
        "vertrok",
        "commence",
        "empieza",
        "inizia",
        "começa",
        "begint",
        "open",
        "opens",
        "opened",
        "öffnet",
        "ouvre",
        "abre",
        "apre",
        "opent",
    ]) || (lang == "de" && has_any(&["fährt", "fuhr"]) && has_any(&["ab"]));

    let dest = has_any(&[
        "arrive",
        "arrives",
        "arrived",
        "arrival",
        "ankommt",
        "ankunft",
        "reach",
        "reaches",
        "reached",
        "arriver",
        "arrivée",
        "llega",
        "llegada",
        "arriva",
        "arrivo",
        "chega",
        "chegada",
        "aankomst",
        "end",
        "ends",
        "ended",
        "endet",
        "finish",
        "finishes",
        "termine",
        "termina",
        "finisce",
        "close",
        "closes",
        "closed",
        "schließt",
        "ferme",
        "cierra",
        "chiude",
        "fecha",
        "sluit",
    ]) || (lang == "de" && has_any(&["kommt", "kam"]) && has_any(&["an"]))
        || (lang == "nl" && has_any(&["komt", "kwam"]) && has_any(&["aan"]));

    match (origin, dest) {
        (true, false) => Some(TemporalPhase::Origin),
        (false, true) => Some(TemporalPhase::Destination),
        _ => None,
    }
}

fn check_transfer_role_bindings(
    src_plain: &str,
    tgt_plain: &str,
    src_spans: &[EntitySpan],
    tgt_spans: &[EntitySpan],
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    if is_passive_or_ambiguous(src_plain, src_spans, src_lang)
        || is_passive_or_ambiguous(tgt_plain, tgt_spans, tgt_lang)
    {
        return None;
    }
    let src_verb = find_directed_transfer_verb(src_plain, src_lang)?;
    let tgt_verb = find_directed_transfer_verb(tgt_plain, tgt_lang)?;
    let (src_agent, src_recipient) =
        resolve_agent_recipient(src_plain, src_spans, src_lang, src_verb)?;
    let (tgt_agent, tgt_recipient) =
        resolve_agent_recipient(tgt_plain, tgt_spans, tgt_lang, tgt_verb)?;
    if src_agent == tgt_recipient && src_recipient == tgt_agent && src_agent != src_recipient {
        return Some(
            "Check who did what to whom: agent and recipient roles swapped between source and translation."
                .into(),
        );
    }
    None
}

fn is_passive_or_ambiguous(text: &str, spans: &[EntitySpan], lang: &str) -> bool {
    if spans.len() != 2 || spans[0].entity_idx == spans[1].entity_idx {
        return true;
    }
    let between = &text[spans[0].end..spans[1].start];
    let between_lower = between.to_lowercase();
    let compound_conj: &[&str] = match lang {
        "en" => &["and", "or"],
        "de" => &["und", "oder"],
        "fr" => &["et", "ou"],
        "es" => &["y", "o"],
        "it" | "pt" => &["e", "o", "ou"],
        "nl" => &["en", "of"],
        "ja" => &[],
        _ => return true,
    };
    if lang == "ja" {
        if between.trim().starts_with('と') && !text[spans[1].end..].trim_start().starts_with('に')
        {
            return true;
        }
        if text.contains("られ") || text.contains("され") {
            return true;
        }
    } else if between_lower.unicode_words().next().is_some()
        && between_lower
            .unicode_words()
            .all(|w| compound_conj.contains(&w))
    {
        return true;
    }

    let words: Vec<&str> = text.unicode_words().collect();
    let lower_words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    let has_any = |list: &[&str]| lower_words.iter().any(|w| list.contains(&w.as_str()));

    match lang {
        "en" => has_any(&["was", "were", "been", "is", "are"]) && has_any(&["by"]),
        "de" => {
            has_any(&["wurde", "wurden", "wird", "werden", "worden"]) && has_any(&["von", "durch"])
        }
        "fr" => has_any(&["été", "est", "fut"]) && has_any(&["par"]),
        "es" => has_any(&["fue", "fueron", "sido"]) && has_any(&["por"]),
        "it" => has_any(&["stato", "stata", "fu", "furono"]) && has_any(&["da"]),
        "pt" => has_any(&["foi", "foram", "sido"]) && has_any(&["por"]),
        "nl" => has_any(&["werd", "werden", "wordt", "is", "zijn"]) && has_any(&["door"]),
        _ => false,
    }
}

fn find_directed_transfer_verb(text: &str, lang: &str) -> Option<usize> {
    if lang == "ja" {
        for stem in ["支払", "払", "あげ", "渡", "送", "貸", "売", "贈"] {
            if let Some(pos) = text.find(stem) {
                return Some(pos);
            }
        }
        return None;
    }
    let verbs: &[&str] = match lang {
        "en" => &[
            "pay",
            "pays",
            "paid",
            "give",
            "gives",
            "gave",
            "send",
            "sends",
            "sent",
            "lend",
            "lends",
            "lent",
            "sell",
            "sells",
            "sold",
            "hand",
            "hands",
            "handed",
            "wire",
            "wired",
            "deliver",
            "delivered",
            "told",
            "tell",
            "tells",
            "passed",
            "transferred",
        ],
        "de" => &[
            "gezahlt",
            "bezahlt",
            "zahlt",
            "zahlte",
            "bezahlte",
            "gegeben",
            "gibt",
            "gab",
            "geschickt",
            "schickt",
            "schickte",
            "gesandt",
            "geliehen",
            "lieh",
            "verkauft",
            "verkaufte",
            "überwiesen",
            "überwies",
            "übergeben",
            "übergab",
        ],
        "fr" => &[
            "payé",
            "paie",
            "paye",
            "donné",
            "donne",
            "envoyé",
            "envoie",
            "prêté",
            "vendu",
            "remis",
            "transféré",
            "viré",
        ],
        "es" => &[
            "pagó",
            "paga",
            "pagado",
            "dio",
            "da",
            "dado",
            "envió",
            "envía",
            "enviado",
            "mandó",
            "prestó",
            "vendió",
            "entregó",
            "transfirió",
        ],
        "it" => &[
            "pagato",
            "pagò",
            "paga",
            "dato",
            "diede",
            "inviato",
            "mandato",
            "prestato",
            "venduto",
            "consegnato",
            "trasferito",
        ],
        "pt" => &[
            "pagou",
            "paga",
            "pago",
            "deu",
            "dá",
            "enviou",
            "envia",
            "mandou",
            "emprestou",
            "vendeu",
            "entregou",
            "transferiu",
        ],
        "nl" => &[
            "betaald",
            "betaalt",
            "betaalde",
            "gegeven",
            "gaf",
            "geeft",
            "gestuurd",
            "stuurde",
            "stuurt",
            "sturen",
            "gezonden",
            "zond",
            "zendt",
            "geleend",
            "leende",
            "leent",
            "verkocht",
            "overhandigde",
            "overhandigd",
            "overgemaakt",
            "maakte",
            "geschonken",
            "schonk",
            "schenkt",
            "beloofde",
            "beloofd",
            "vertelde",
            "verteld",
            "gereikt",
            "reikte",
            "geleverd",
            "leverde",
            "bezorgde",
            "bezorgd",
        ],
        _ => return None,
    };
    for (offset, w) in text.unicode_word_indices() {
        if verbs.contains(&w.to_lowercase().as_str()) {
            return Some(offset);
        }
    }
    None
}

fn preceding_word_lower(text: &str, byte_offset: usize) -> Option<String> {
    let prefix = text[..byte_offset].trim_end();
    prefix
        .unicode_words()
        .next_back()
        .filter(|w| prefix.ends_with(w))
        .map(str::to_lowercase)
}

fn resolve_agent_recipient(
    text: &str,
    spans: &[EntitySpan],
    lang: &str,
    verb_pos: usize,
) -> Option<(usize, usize)> {
    let s0 = &spans[0];
    let s1 = &spans[1];
    if lang == "ja" {
        let role_of = |s: &EntitySpan| -> Option<bool> {
            let tail = &text[s.end..];
            let trimmed = tail
                .strip_prefix("さん")
                .or_else(|| tail.strip_prefix("様"))
                .or_else(|| tail.strip_prefix("氏"))
                .unwrap_or(tail);
            if trimmed.starts_with('に') || trimmed.starts_with('へ') {
                Some(false) // recipient
            } else if trimmed.starts_with('は') || trimmed.starts_with('が') {
                Some(true) // agent
            } else {
                None
            }
        };
        return match (role_of(s0)?, role_of(s1)?) {
            (true, false) => Some((s0.entity_idx, s1.entity_idx)),
            (false, true) => Some((s1.entity_idx, s0.entity_idx)),
            _ => None,
        };
    }

    let dative_preps: &[&str] = match lang {
        "en" => &["to", "for"],
        "de" => &["an", "für", "zu"],
        "fr" => &["à", "pour"],
        "es" => &["a", "para"],
        "it" => &["a", "per"],
        "pt" => &["a", "para"],
        "nl" => &["aan", "voor", "naar"],
        _ => &[],
    };
    let p0 =
        preceding_word_lower(text, s0.start).is_some_and(|w| dative_preps.contains(&w.as_str()));
    let p1 =
        preceding_word_lower(text, s1.start).is_some_and(|w| dative_preps.contains(&w.as_str()));
    match (p0, p1) {
        (false, true) => return Some((s0.entity_idx, s1.entity_idx)),
        (true, false) => return Some((s1.entity_idx, s0.entity_idx)),
        (true, true) => return None,
        (false, false) => {}
    }

    // Bare double-object word order ("Mara paid Nora 40 euros", "Mara hat Nora 40 Euro gezahlt").
    // Require `s0` before the verb (or auxiliary right after `s0`) and `s1` after `s0` cleanly.
    if matches!(lang, "en" | "de" | "nl")
        && s0.end < s1.start
        && (s0.start < verb_pos || (matches!(lang, "de" | "nl") && verb_pos < s0.start))
    {
        return Some((s0.entity_idx, s1.entity_idx));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::SegmentIr;
    use crate::qa::{QaConfig, check_segment_qa};

    #[test]
    fn katakana_matcher_generalizes_to_unseen_names() {
        let src = "Soren paid Klara 85 francs.";
        let good = "ソレンさんはクララさんに85フランを支払いました。";
        let swapped = "クララさんはソレンさんに85フランを支払いました。";
        let cfg = QaConfig::new("en", "ja");

        let ok = check_segment_qa(
            &SegmentIr::plain(src),
            &SegmentIr::plain(good),
            None,
            None,
            &cfg,
        );
        assert!(
            !ok.warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "unexpected binding mismatch on good JA: {:?}",
            ok.warnings
        );

        let bad = check_segment_qa(
            &SegmentIr::plain(src),
            &SegmentIr::plain(swapped),
            None,
            None,
            &cfg,
        );
        assert!(
            bad.warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "failed to catch unseen Japanese role swap: {:?}",
            bad.warnings
        );
    }

    #[test]
    fn abstains_on_passive_symmetric_verbs_and_compound_subjects() {
        let cfg_de = QaConfig::new("en", "de");
        for (src, tgt) in [
            (
                "Nora was paid 40 euros by Mara.",
                "Nora wurde von Mara 40 Euro gezahlt.",
            ),
            ("Mara met Nora in Lyon.", "Nora traf Mara in Lyon."),
            (
                "Mara and Nora paid 40 euros.",
                "Mara und Nora zahlten 40 Euro.",
            ),
        ] {
            let rep = check_segment_qa(
                &SegmentIr::plain(src),
                &SegmentIr::plain(tgt),
                None,
                None,
                &cfg_de,
            );
            assert!(
                !rep.warnings
                    .iter()
                    .any(|w| w.code == WarningCode::BindingMismatch),
                "false alarm on '{src}' -> '{tgt}': {:?}",
                rep.warnings
            );
        }
    }

    #[test]
    fn catches_unseen_clause_amount_contrastive_place_and_time_swaps() {
        let cfg_de = QaConfig::new("en", "de");
        let cfg_fr = QaConfig::new("en", "fr");

        // Reordered amount clauses are equivalent (zero false alarms).
        let amt_ok = check_segment_qa(
            &SegmentIr::plain("Soren owes 80 francs and Klara owes 95 francs."),
            &SegmentIr::plain("Klara schuldet 95 Franken und Soren schuldet 80 Franken."),
            None,
            None,
            &cfg_de,
        );
        assert!(amt_ok.warnings.is_empty(), "{:?}", amt_ok.warnings);

        // Swapped amounts must fail cleanly.
        let amt_bad = check_segment_qa(
            &SegmentIr::plain("Soren owes 80 francs and Klara owes 95 francs."),
            &SegmentIr::plain("Klara schuldet 80 Franken und Soren schuldet 95 Franken."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            amt_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        // Swapped contrastive places ("in Bern, not in Osaka" -> "in Osaka, pas à Bern").
        let place_bad = check_segment_qa(
            &SegmentIr::plain("Soren will visit Klara in Bern, not in Osaka."),
            &SegmentIr::plain("Soren rendra visite à Klara à Osaka, pas à Bern."),
            None,
            None,
            &cfg_fr,
        );
        assert!(
            place_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        // Harmless time clause reversal passes; swapped phases fail.
        let time_ok = check_segment_qa(
            &SegmentIr::plain("The ferry departs at 06:20 and arrives at 08:45."),
            &SegmentIr::plain("Le ferry arrive à 08:45 ; il part à 06:20."),
            None,
            None,
            &cfg_fr,
        );
        assert!(time_ok.warnings.is_empty(), "{:?}", time_ok.warnings);

        let time_bad = check_segment_qa(
            &SegmentIr::plain("The ferry departs at 06:20 and arrives at 08:45."),
            &SegmentIr::plain("Le ferry part à 08:45 et arrive à 06:20."),
            None,
            None,
            &cfg_fr,
        );
        assert!(
            time_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );
    }

    #[test]
    fn catches_directional_ranges_entity_substitution_and_dutch_v2_while_keeping_exonyms_clean() {
        let cfg_de = QaConfig::new("en", "de");
        let cfg_nl = QaConfig::new("en", "nl");
        let cfg_fr = QaConfig::new("en", "fr");

        // 1. Directional clock & weekday ranges
        let ok_range = check_segment_qa(
            &SegmentIr::plain("Hours run from 08:30 to 16:45 on Monday through Friday."),
            &SegmentIr::plain("Geöffnet von 08:30 bis 16:45."),
            None,
            None,
            &cfg_de,
        );
        assert!(ok_range.warnings.is_empty(), "{:?}", ok_range.warnings);

        let bad_clock_range = check_segment_qa(
            &SegmentIr::plain("Desk is open from 08:30 to 16:45."),
            &SegmentIr::plain("Der Schalter ist von 16:45 bis 08:30 geöffnet."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            bad_clock_range
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let bad_day_range = check_segment_qa(
            &SegmentIr::plain("The workshop moved from Monday to Thursday."),
            &SegmentIr::plain("Der Workshop wurde von Donnerstag auf Montag verschoben."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            bad_day_range
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        // 2. Named entity substitution caught; common exonyms & German nouns abstain cleanly
        let ok_exonym = check_segment_qa(
            &SegmentIr::plain("Soren traveled from Munich to Zurich in June."),
            &SegmentIr::plain("Soren ist im Juni von München nach Zürich gereist."),
            None,
            None,
            &cfg_de,
        );
        assert!(ok_exonym.warnings.is_empty(), "{:?}", ok_exonym.warnings);

        let bad_entity = check_segment_qa(
            &SegmentIr::plain("Please meet Clara in Basel on June 4."),
            &SegmentIr::plain("Bitte treffen Sie Clara am 4. Juni in Bern."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            bad_entity
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let bad_pair_sub = check_segment_qa(
            &SegmentIr::plain("Soren sent Klara the draft in Lyon."),
            &SegmentIr::plain("Soren a envoyé le brouillon à Jonas à Lyon."),
            None,
            None,
            &cfg_fr,
        );
        assert!(
            bad_pair_sub
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        // 3. Dutch active V2 transfer swap vs passive abstention
        let nl_v2_swap = check_segment_qa(
            &SegmentIr::plain("Yesterday Mara sent Nora the signed contract."),
            &SegmentIr::plain("Gisteren stuurde Nora Mara het ondertekende contract."),
            None,
            None,
            &cfg_nl,
        );
        assert!(
            nl_v2_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let nl_passive_ok = check_segment_qa(
            &SegmentIr::plain("Nora was paid 40 euros by Mara."),
            &SegmentIr::plain("Nora werd door Mara 40 euro betaald."),
            None,
            None,
            &cfg_nl,
        );
        assert!(
            !nl_passive_ok
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        // 4. Multi-byte UTF-8 prose around multiple clock values never panics on char boundaries.
        let hi_utf8 = check_segment_qa(
            &SegmentIr::plain("From 09:30 to 11:15."),
            &SegmentIr::plain("यात्रियों की ट्रेन आज सुबह 09:30 से 11:15 तक जाएगी।"),
            None,
            None,
            &QaConfig::new("en", "hi"),
        );
        assert!(hi_utf8.warnings.is_empty(), "{:?}", hi_utf8.warnings);
    }
}
