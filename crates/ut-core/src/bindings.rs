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

    // 1a. Clause-local schedule bindings (weekday/month <-> clock/amount) independent of named entities.
    if let Some(msg) = check_schedule_pair_bindings(
        src_plain, tgt_plain, src_locale, tgt_locale, src_lang, tgt_lang,
    ) {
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
    let shared_distinct: BTreeSet<usize> =
        src_distinct.intersection(&tgt_distinct).copied().collect();
    if shared_distinct.len() < 2 {
        return None;
    }

    let shared_src_spans: Vec<EntitySpan> = src_spans
        .iter()
        .filter(|s| shared_distinct.contains(&s.entity_idx))
        .cloned()
        .collect();
    let shared_tgt_spans: Vec<EntitySpan> = tgt_spans
        .iter()
        .filter(|s| shared_distinct.contains(&s.entity_idx))
        .cloned()
        .collect();

    // 2. Clause-local entity <-> amount / clock / weekday / month binding checks.
    if let Some(msg) = check_entity_amount_bindings(
        src_plain, tgt_plain, &entities, src_locale, tgt_locale, src_lang, tgt_lang,
    ) {
        return Some(binding_warning(locator, msg));
    }
    if let Some(msg) =
        check_entity_temporal_bindings(src_plain, tgt_plain, &entities, src_lang, tgt_lang)
    {
        return Some(binding_warning(locator, msg));
    }

    // 3. Contrastive negation scope ("in Lyon, not in Bonn", "instead of X", post-entity negation).
    if let Some(msg) = check_contrastive_negation_scope(
        src_plain,
        tgt_plain,
        &shared_src_spans,
        &shared_tgt_spans,
        src_lang,
        tgt_lang,
    ) {
        return Some(binding_warning(locator, msg));
    }
    if let Some(msg) = check_replacement_contrast_scope(
        src_plain,
        tgt_plain,
        &shared_src_spans,
        &shared_tgt_spans,
        src_lang,
        tgt_lang,
    ) {
        return Some(binding_warning(locator, msg));
    }
    if let Some(msg) = check_clause_entity_polarity(
        src_plain, tgt_plain, &entities, src_locale, tgt_locale, src_lang, tgt_lang,
    ) {
        return Some(binding_warning(locator, msg));
    }

    // 3b. Directional origin -> destination place/entity bindings ("from Lyon to Bern").
    if let Some(msg) = check_directional_place_bindings(
        src_plain,
        tgt_plain,
        &shared_src_spans,
        &shared_tgt_spans,
        src_lang,
        tgt_lang,
    ) {
        return Some(binding_warning(locator, msg));
    }

    // 4. Morphosyntactic transfer role ("Mara paid Nora" vs "Nora paid Mara").
    if src_distinct.len() == 2
        && tgt_distinct == src_distinct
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
        if !first.is_uppercase()
            || !chars.any(|c| c.is_lowercase())
            || is_non_entity_capitalized_word(word)
        {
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
    let mut matched_count: BTreeSet<usize> = spans.iter().map(|s| s.entity_idx).collect();

    if matched_count.len() < entities.len() {
        let folded_entities: Vec<String> = entities.iter().map(|e| fold_ascii_latin(e)).collect();
        let entity_clusters: Vec<Option<&'static str>> =
            entities.iter().map(|e| exonym_cluster(e)).collect();
        for (offset, raw_word) in text.unicode_word_indices() {
            let stripped = strip_elision_prefix(raw_word)
                .trim_end_matches("'s")
                .trim_end_matches("’s");
            let delta = raw_word.len().saturating_sub(stripped.len());
            let folded = fold_ascii_latin(stripped);
            let cluster = exonym_cluster(stripped);
            for idx in 0..entities.len() {
                if matched_count.contains(&idx) {
                    continue;
                }
                let exact_folded = folded == folded_entities[idx];
                let exonym_hit = cluster.is_some() && cluster == entity_clusters[idx];
                if exact_folded || exonym_hit {
                    spans.push(EntitySpan {
                        entity_idx: idx,
                        start: offset + delta,
                        end: offset + delta + stripped.len(),
                    });
                    matched_count.insert(idx);
                    break;
                }
            }
        }
    }

    if matched_count.len() < entities.len()
        && (lang == "ja"
            || text
                .chars()
                .any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch)))
    {
        for kanji_form in ["日本", "東京", "大阪", "京都", "北京"] {
            if let Some(kc) = exonym_cluster(kanji_form)
                && let Some(pos) = text.find(kanji_form)
            {
                for (idx, ent) in entities.iter().enumerate() {
                    if !matched_count.contains(&idx) && exonym_cluster(ent) == Some(kc) {
                        spans.push(EntitySpan {
                            entity_idx: idx,
                            start: pos,
                            end: pos + kanji_form.len(),
                        });
                        matched_count.insert(idx);
                        break;
                    }
                }
            }
        }
    }

    if matched_count.len() < entities.len() && (lang == "ja" || contains_katakana(text)) {
        spans.extend(match_katakana_entities(text, entities, &matched_count));
    }
    spans.sort_by_key(|s| s.start);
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
        let is_kat = ('\u{30A1}'..='\u{30FA}').contains(&ch) || ch == 'ー';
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

    let entity_clusters: Vec<Option<&'static str>> =
        entities.iter().map(|e| exonym_cluster(e)).collect();
    let mut matched_entities = already_matched.clone();

    let mut out = Vec::new();
    for (start, end) in kat_spans {
        let raw_kat = &text[start..end];
        if raw_kat.chars().count() < 2 {
            continue;
        }
        if let Some(kc) = exonym_cluster(raw_kat)
            && let Some(idx) = (0..entities.len())
                .find(|&i| !matched_entities.contains(&i) && entity_clusters[i] == Some(kc))
        {
            matched_entities.insert(idx);
            out.push(EntitySpan {
                entity_idx: idx,
                start,
                end,
            });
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
            if matched_entities.contains(entity_idx) {
                continue;
            }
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
            matched_entities.insert(entity_idx);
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

fn collect_clause_pairs_with_splitter<FA, FV>(
    text: &str,
    lang: &str,
    temporal_split: bool,
    mut extract_anchor: FA,
    mut extract_value: FV,
) -> Option<BTreeSet<(String, String)>>
where
    FA: FnMut(&str, &str) -> Option<Vec<String>>,
    FV: FnMut(&str, &str) -> Option<Vec<String>>,
{
    let clauses = if temporal_split {
        split_temporal_clauses(text, lang)
    } else {
        split_clauses(text, lang)
    };
    let mut pairs = BTreeSet::new();
    let mut seen_anchors = BTreeSet::new();
    let mut seen_values = BTreeSet::new();
    for clause in clauses {
        let anchors = extract_anchor(&clause, lang)?;
        let values = extract_value(&clause, lang)?;
        if anchors.is_empty() && values.is_empty() {
            continue;
        }
        if anchors.len() != 1 || values.len() != 1 {
            return None;
        }
        let anchor = anchors.into_iter().next()?;
        let value = values.into_iter().next()?;
        seen_anchors.insert(anchor.clone());
        seen_values.insert(value.clone());
        pairs.insert((anchor, value));
    }
    (pairs.len() >= 2 && seen_anchors.len() == pairs.len() && seen_values.len() == pairs.len())
        .then_some(pairs)
}

fn collect_clause_pairs<FA, FV>(
    text: &str,
    lang: &str,
    extract_anchor: FA,
    extract_value: FV,
) -> Option<BTreeSet<(String, String)>>
where
    FA: FnMut(&str, &str) -> Option<Vec<String>>,
    FV: FnMut(&str, &str) -> Option<Vec<String>>,
{
    collect_clause_pairs_with_splitter(text, lang, false, extract_anchor, extract_value)
}

fn check_clause_pair_bindings_with_splitter<FA, FV>(
    src_plain: &str,
    tgt_plain: &str,
    src_lang: &str,
    tgt_lang: &str,
    temporal_split: bool,
    mut extract_anchor: FA,
    mut extract_value: FV,
) -> bool
where
    FA: FnMut(&str, &str) -> Option<Vec<String>>,
    FV: FnMut(&str, &str) -> Option<Vec<String>>,
{
    let Some(src_pairs) = collect_clause_pairs_with_splitter(
        src_plain,
        src_lang,
        temporal_split,
        &mut extract_anchor,
        &mut extract_value,
    ) else {
        return false;
    };
    let Some(tgt_pairs) = collect_clause_pairs_with_splitter(
        tgt_plain,
        tgt_lang,
        temporal_split,
        &mut extract_anchor,
        &mut extract_value,
    ) else {
        return false;
    };
    let src_anchors: BTreeSet<&str> = src_pairs.iter().map(|p| p.0.as_str()).collect();
    let tgt_anchors: BTreeSet<&str> = tgt_pairs.iter().map(|p| p.0.as_str()).collect();
    let src_vals: BTreeSet<&str> = src_pairs.iter().map(|p| p.1.as_str()).collect();
    let tgt_vals: BTreeSet<&str> = tgt_pairs.iter().map(|p| p.1.as_str()).collect();
    src_pairs.len() == tgt_pairs.len()
        && src_anchors == tgt_anchors
        && src_vals == tgt_vals
        && src_pairs != tgt_pairs
}

fn check_clause_pair_bindings<FA, FV>(
    src_plain: &str,
    tgt_plain: &str,
    src_lang: &str,
    tgt_lang: &str,
    extract_anchor: FA,
    extract_value: FV,
) -> bool
where
    FA: FnMut(&str, &str) -> Option<Vec<String>>,
    FV: FnMut(&str, &str) -> Option<Vec<String>>,
{
    check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        false,
        extract_anchor,
        extract_value,
    )
}

fn extract_entity_keys_in_clause(
    clause: &str,
    entities: &[String],
    lang: &str,
) -> Option<Vec<String>> {
    let spans = match_target_entities(clause, entities, lang);
    let distinct: BTreeSet<usize> = spans.iter().map(|s| s.entity_idx).collect();
    Some(distinct.into_iter().map(|i| format!("ent:{i}")).collect())
}

fn extract_non_clock_amount_keys(clause: &str, locale: &str) -> Option<Vec<String>> {
    let (nums_map, _) = numbers_in_prose(clause, locale);
    let non_clock: Vec<(String, usize)> = nums_map
        .into_iter()
        .filter(|(k, _)| !k.contains(':'))
        .collect();
    if non_clock.iter().any(|(_, c)| *c != 1) {
        return None;
    }
    Some(non_clock.into_iter().map(|(k, _)| k).collect())
}

fn extract_clock_keys(clause: &str, lang: &str) -> Option<Vec<String>> {
    let mut keys: Vec<String> = extract_clock_tokens(clause)
        .into_iter()
        .map(|t| t.key)
        .collect();
    if keys.is_empty() {
        let (nums_map, _) = numbers_in_prose(clause, lang);
        for (k, c) in nums_map {
            if k.contains(':') {
                if c != 1 {
                    return None;
                }
                keys.push(k);
            }
        }
    }
    if !keys.is_empty() {
        let uniq: BTreeSet<&str> = keys.iter().map(String::as_str).collect();
        if uniq.len() != keys.len() {
            return None;
        }
    }
    Some(keys)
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
    let src_pairs = collect_clause_pairs(
        src_plain,
        src_lang,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, _| extract_non_clock_amount_keys(c, src_locale),
    )?;
    let tgt_pairs = collect_clause_pairs(
        tgt_plain,
        tgt_lang,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, _| extract_non_clock_amount_keys(c, tgt_locale),
    )?;
    let src_ents: BTreeSet<&str> = src_pairs.iter().map(|p| p.0.as_str()).collect();
    let tgt_ents: BTreeSet<&str> = tgt_pairs.iter().map(|p| p.0.as_str()).collect();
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

fn check_entity_temporal_bindings(
    src_plain: &str,
    tgt_plain: &str,
    entities: &[String],
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    if check_clause_pair_bindings(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        extract_clock_keys,
    ) {
        return Some(
            "Check time bindings across clauses: a clock time appears attached to a different person, event, or place."
                .into(),
        );
    }
    if check_clause_pair_bindings(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, _| {
            Some(
                extract_weekday_tokens(c)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    ) {
        return Some(
            "Check schedule bindings across clauses: a weekday appears attached to a different entity or place."
                .into(),
        );
    }
    if check_clause_pair_bindings(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, _| Some(extract_month_tokens(c).into_iter().map(|t| t.key).collect()),
    ) {
        return Some(
            "Check schedule bindings across clauses: a month appears attached to a different entity or place."
                .into(),
        );
    }
    None
}

fn extract_schedule_event_keys(clause: &str, lang: &str) -> Option<Vec<String>> {
    const TABLE: &[(&str, &[&str])] = &[
        (
            "ev:breakfast",
            &[
                "breakfast",
                "frühstück",
                "petit-déjeuner",
                "desayuno",
                "colazione",
                "pequeno-almoço",
                "desjejum",
                "ontbijt",
                "朝食",
                "朝ごはん",
            ],
        ),
        (
            "ev:lunch",
            &[
                "lunch",
                "mittagessen",
                "déjeuner",
                "almuerzo",
                "pranzo",
                "almoço",
                "昼食",
                "ランチ",
            ],
        ),
        (
            "ev:dinner",
            &[
                "dinner",
                "abendessen",
                "dîner",
                "cena",
                "jantar",
                "diner",
                "夕食",
                "ディナー",
            ],
        ),
        (
            "ev:meeting",
            &[
                "meeting",
                "besprechung",
                "sitzung",
                "konferenz",
                "réunion",
                "reunión",
                "riunione",
                "reunião",
                "vergadering",
                "overleg",
                "会議",
                "ミーティング",
            ],
        ),
        (
            "ev:call",
            &[
                "call",
                "telefonat",
                "anruf",
                "appel",
                "llamada",
                "chiamata",
                "chamada",
                "ligação",
                "telefoongesprek",
                "通話",
                "電話",
            ],
        ),
        (
            "ev:tour",
            &[
                "tour",
                "führung",
                "visite",
                "recorrido",
                "visita",
                "passeio",
                "rondleiding",
                "ツアー",
                "見学",
            ],
        ),
        (
            "ev:train",
            &[
                "train",
                "zug",
                "expresszug",
                "trén",
                "tren",
                "treno",
                "trem",
                "comboio",
                "trein",
                "列車",
                "電車",
            ],
        ),
        (
            "ev:flight",
            &[
                "flight",
                "flug",
                "vol",
                "vuelo",
                "volo",
                "voo",
                "vlucht",
                "フライト",
                "航空便",
                "飛行機",
            ],
        ),
        (
            "ev:bus",
            &[
                "bus",
                "shuttle",
                "autobus",
                "autobús",
                "autocarro",
                "ônibus",
                "バス",
                "シャトル",
            ],
        ),
        (
            "ev:ferry",
            &[
                "ferry",
                "fähre",
                "ferri",
                "traghetto",
                "balsa",
                "veerboot",
                "フェリー",
            ],
        ),
        (
            "ev:clinic",
            &[
                "clinic",
                "klinik",
                "praxis",
                "clinique",
                "clínica",
                "clinica",
                "kliniek",
                "クリニック",
                "診療所",
            ],
        ),
        (
            "ev:office",
            &[
                "office",
                "büro",
                "bureau",
                "oficina",
                "ufficio",
                "escritório",
                "kantoor",
                "オフィス",
                "事務所",
            ],
        ),
        (
            "ev:library",
            &[
                "library",
                "bibliothek",
                "bibliothèque",
                "biblioteca",
                "bibliotheek",
                "図書館",
            ],
        ),
        (
            "ev:museum",
            &["museum", "musée", "museo", "museu", "博物館", "美術館"],
        ),
        (
            "ev:pharmacy",
            &[
                "pharmacy",
                "apotheke",
                "pharmacie",
                "farmacia",
                "farmácia",
                "apotheek",
                "薬局",
            ],
        ),
        (
            "ev:exam",
            &[
                "exam", "prüfung", "klausur", "examen", "esame", "exame", "tentamen", "試験",
            ],
        ),
        (
            "ev:class",
            &[
                "class",
                "lecture",
                "vorlesung",
                "unterricht",
                "cours",
                "clase",
                "lezione",
                "aula",
                "les",
                "授業",
                "講義",
            ],
        ),
        (
            "ev:shift",
            &[
                "shift",
                "schicht",
                "équipe",
                "turno",
                "dienst",
                "シフト",
                "勤務",
            ],
        ),
        (
            "ev:delivery",
            &[
                "delivery",
                "lieferung",
                "zustellung",
                "livraison",
                "entrega",
                "consegna",
                "levering",
                "bezorging",
                "配達",
                "配送",
            ],
        ),
        (
            "ev:pickup",
            &[
                "pickup",
                "abholung",
                "retrait",
                "recogida",
                "ritiro",
                "recolha",
                "retirada",
                "ophalen",
                "afhalen",
                "受け取り",
                "受取",
            ],
        ),
        (
            "ev:inspection",
            &[
                "inspection",
                "inspektion",
                "contrôle",
                "inspección",
                "ispezione",
                "inspeção",
                "inspectie",
                "点検",
                "検査",
            ],
        ),
        (
            "ev:rehearsal",
            &[
                "rehearsal",
                "probe",
                "répétition",
                "ensayo",
                "ensaio",
                "repetitie",
                "リハーサル",
                "稽古",
            ],
        ),
        (
            "ev:concert",
            &["concert", "konzert", "concierto", "concerto", "コンサート"],
        ),
        (
            "ev:ceremony",
            &[
                "ceremony",
                "zeremonie",
                "cérémonie",
                "ceremonia",
                "cerimonia",
                "cerimônia",
                "ceremonie",
                "式典",
            ],
        ),
        (
            "ev:interview",
            &[
                "interview",
                "vorstellungsgespräch",
                "entretien",
                "entrevista",
                "colloquio",
                "sollicitatiegesprek",
                "面接",
            ],
        ),
        (
            "ev:deadline",
            &[
                "deadline",
                "frist",
                "échéance",
                "plazo",
                "scadenza",
                "prazo",
                "締切",
                "期限",
            ],
        ),
        (
            "ev:registration",
            &[
                "registration",
                "anmeldung",
                "registrierung",
                "inscription",
                "inscripción",
                "iscrizione",
                "inscrição",
                "inschrijving",
                "受付",
                "登録",
            ],
        ),
        (
            "ev:workshop",
            &[
                "workshop",
                "atelier",
                "taller",
                "laboratorio",
                "ワークショップ",
            ],
        ),
        (
            "ev:checkin",
            &[
                "checkin",
                "check-in",
                "einchecken",
                "enregistrement",
                "facturación",
                "inchecken",
                "チェックイン",
            ],
        ),
        (
            "ev:checkout",
            &[
                "checkout",
                "check-out",
                "auschecken",
                "uitchecken",
                "チェックアウト",
            ],
        ),
    ];

    let mut found = Vec::new();
    if lang == "ja" {
        for &(key, aliases) in TABLE {
            if aliases.iter().any(|a| clause.contains(a)) {
                found.push(key.to_string());
            }
        }
        return Some(found);
    }

    let lower = clause.to_lowercase();
    let words: Vec<&str> = lower.unicode_words().collect();
    for &(key, aliases) in TABLE {
        if aliases.iter().any(|alias| {
            if alias.contains('-') {
                lower.contains(alias)
            } else {
                words.contains(alias)
            }
        }) {
            found.push(key.to_string());
        }
    }
    Some(found)
}

fn check_schedule_pair_bindings(
    src_plain: &str,
    tgt_plain: &str,
    src_locale: &str,
    tgt_locale: &str,
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        extract_schedule_event_keys,
        extract_clock_keys,
    ) {
        return Some(
            "Check schedule bindings: scheduled event clock times swapped between source and translation."
                .into(),
        );
    }
    if check_clause_pair_bindings(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        |c, _| {
            Some(
                extract_weekday_tokens(c)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
        extract_clock_keys,
    ) {
        return Some(
            "Check schedule bindings: clock times swapped across weekdays between source and translation."
                .into(),
        );
    }
    if check_clause_pair_bindings(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        |c, _| Some(extract_month_tokens(c).into_iter().map(|t| t.key).collect()),
        extract_clock_keys,
    ) {
        return Some(
            "Check schedule bindings: clock times swapped across months between source and translation."
                .into(),
        );
    }
    let weekday_amt_swap = {
        let s = collect_clause_pairs(
            src_plain,
            src_lang,
            |c, _| {
                Some(
                    extract_weekday_tokens(c)
                        .into_iter()
                        .map(|t| t.key)
                        .collect(),
                )
            },
            |c, _| extract_non_clock_amount_keys(c, src_locale),
        );
        let t = collect_clause_pairs(
            tgt_plain,
            tgt_lang,
            |c, _| {
                Some(
                    extract_weekday_tokens(c)
                        .into_iter()
                        .map(|t| t.key)
                        .collect(),
                )
            },
            |c, _| extract_non_clock_amount_keys(c, tgt_locale),
        );
        match (s, t) {
            (Some(sp), Some(tp)) if sp.len() == tp.len() && sp != tp => {
                let sa: BTreeSet<&str> = sp.iter().map(|p| p.0.as_str()).collect();
                let ta: BTreeSet<&str> = tp.iter().map(|p| p.0.as_str()).collect();
                let sv: BTreeSet<&str> = sp.iter().map(|p| p.1.as_str()).collect();
                let tv: BTreeSet<&str> = tp.iter().map(|p| p.1.as_str()).collect();
                sa == ta && sv == tv
            }
            _ => false,
        }
    };
    if weekday_amt_swap {
        return Some("Check numeric bindings across weekdays: values swapped between days.".into());
    }
    None
}

fn check_clause_entity_polarity(
    src_plain: &str,
    tgt_plain: &str,
    entities: &[String],
    src_locale: &str,
    tgt_locale: &str,
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    let collect_side = |text: &str, locale: &str, lang: &str| {
        collect_clause_pairs(
            text,
            lang,
            |c, l| extract_entity_keys_in_clause(c, entities, l),
            |c, _| {
                Some(vec![if crate::qa::clause_has_negation(c, locale) {
                    "neg".into()
                } else {
                    "pos".into()
                }])
            },
        )
    };
    let sp = collect_side(src_plain, src_locale, src_lang)?;
    let tp = collect_side(tgt_plain, tgt_locale, tgt_lang)?;
    let sa: BTreeSet<&str> = sp.iter().map(|p| p.0.as_str()).collect();
    let ta: BTreeSet<&str> = tp.iter().map(|p| p.0.as_str()).collect();
    let sv: BTreeSet<&str> = sp.iter().map(|p| p.1.as_str()).collect();
    let tv: BTreeSet<&str> = tp.iter().map(|p| p.1.as_str()).collect();
    if sp.len() == 2 && sa == ta && sv == tv && sp != tp {
        return Some(
            "Check contrastive negation: the negated entity switched between source and translation."
                .into(),
        );
    }
    None
}

fn find_replaced_entity(text: &str, spans: &[EntitySpan], lang: &str) -> Option<usize> {
    if lang == "ja" {
        let mut found = None;
        for span in spans {
            let tail = &text[span.end..];
            let trimmed = tail
                .strip_prefix("さん")
                .or_else(|| tail.strip_prefix("様"))
                .or_else(|| tail.strip_prefix("氏"))
                .unwrap_or(tail);
            if trimmed.starts_with("の代わりに") || trimmed.starts_with("ではなく") {
                match found {
                    None => found = Some(span.entity_idx),
                    Some(prev) if prev != span.entity_idx => return None,
                    _ => {}
                }
            }
        }
        return found;
    }
    let markers: &[&str] = match lang {
        "en" => &["instead of", "rather than"],
        "de" => &["statt", "anstatt"],
        "fr" => &[
            "au lieu de",
            "au lieu du",
            "au lieu des",
            "au lieu d'",
            "au lieu d’",
        ],
        "es" => &["en lugar de", "en lugar del", "en vez de", "en vez del"],
        "it" => &[
            "invece di",
            "invece del",
            "invece della",
            "invece delle",
            "invece dei",
            "anziché",
        ],
        "pt" => &[
            "em vez de",
            "em vez do",
            "em vez da",
            "em vez dos",
            "em vez das",
            "no lugar de",
            "no lugar do",
            "no lugar da",
            "ao invés de",
            "ao invés do",
            "ao invés da",
        ],
        "nl" => &["in plaats van"],
        _ => return None,
    };
    let lower = text.to_lowercase();
    let mut found = None;
    for span in spans {
        let prefix = lower[..span.start].trim_end();
        let matched = markers.iter().any(|m| {
            let rest = prefix.strip_suffix(m);
            if let Some(before) = rest {
                return before.is_empty() || before.ends_with(|c: char| !c.is_alphanumeric());
            }
            // Allow one short preposition/article between marker and entity ("instead of in Bonn")
            let without_prep = prefix
                .rsplit_once(char::is_whitespace)
                .filter(|(_, p)| {
                    matches!(
                        *p,
                        "in" | "at"
                            | "on"
                            | "to"
                            | "à"
                            | "a"
                            | "en"
                            | "em"
                            | "nach"
                            | "naar"
                            | "op"
                            | "um"
                            | "om"
                            | "alle"
                            | "às"
                            | "las"
                            | "los"
                            | "el"
                            | "la"
                            | "o"
                    )
                })
                .map(|(head, _)| head.trim_end());
            without_prep.is_some_and(|h| {
                h.strip_suffix(m)
                    .is_some_and(|b| b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
            })
        });
        if matched {
            match found {
                None => found = Some(span.entity_idx),
                Some(prev) if prev != span.entity_idx => return None,
                _ => {}
            }
        }
    }
    found
}

fn check_replacement_contrast_scope(
    src_plain: &str,
    tgt_plain: &str,
    src_spans: &[EntitySpan],
    tgt_spans: &[EntitySpan],
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    let s = find_replaced_entity(src_plain, src_spans, src_lang)?;
    let t = find_replaced_entity(tgt_plain, tgt_spans, tgt_lang)?;
    (s != t).then(|| {
        "Check contrastive choice: the replaced or excluded name or place switched between source and translation."
            .into()
    })
}

fn has_symmetric_between(text: &str, lang: &str) -> bool {
    if lang == "ja" {
        return text.contains("の間");
    }
    let sym = match lang {
        "en" => "between",
        "de" => "zwischen",
        "fr" | "es" | "it" | "pt" => "entre",
        "nl" => "tussen",
        _ => return false,
    };
    text.unicode_words().any(|w| w.eq_ignore_ascii_case(sym))
}

fn check_directional_place_bindings(
    src_plain: &str,
    tgt_plain: &str,
    src_spans: &[EntitySpan],
    tgt_spans: &[EntitySpan],
    src_lang: &str,
    tgt_lang: &str,
) -> Option<String> {
    if is_passive_voice(src_plain, src_lang)
        || is_passive_voice(tgt_plain, tgt_lang)
        || has_symmetric_between(src_plain, src_lang)
        || has_symmetric_between(tgt_plain, tgt_lang)
    {
        return None;
    }

    let resolve_endpoints =
        |text: &str, spans: &[EntitySpan], lang: &str| -> Option<(usize, usize)> {
            if lang == "ja" {
                let mut origin = None;
                let mut dest = None;
                for span in spans {
                    let tail = &text[span.end..];
                    if tail.starts_with("から") {
                        if origin.replace(span.entity_idx).is_some() {
                            return None;
                        }
                    } else if tail.starts_with("へ")
                        || tail.starts_with("まで")
                        || tail.starts_with("に")
                    {
                        if dest.replace(span.entity_idx).is_some() {
                            return None;
                        }
                    }
                }
                return match (origin, dest) {
                    (Some(o), Some(d)) if o != d => Some((o, d)),
                    _ => None,
                };
            }

            let origin_preps: &[&str] = match lang {
                "en" => &["from"],
                "de" => &["von", "vom", "aus"],
                "fr" => &["de", "du", "des", "depuis", "dès"],
                "es" => &["de", "desde", "del"],
                "it" => &["da", "dal", "dalla", "dallo", "dai", "dagli", "dalle"],
                "pt" => &["de", "do", "da", "dos", "das", "desde"],
                "nl" => &["van", "uit", "vanaf", "vanuit"],
                _ => return None,
            };
            let dest_preps: &[&str] = match lang {
                "en" => &["to", "into", "toward", "towards"],
                "de" => &["nach", "zu", "zum", "zur", "bis"],
                "fr" => &["à", "au", "aux", "vers"],
                "es" => &["a", "al", "hacia", "hasta"],
                "it" => &[
                    "a", "al", "allo", "alla", "ai", "agli", "alle", "verso", "fino",
                ],
                "pt" => &["a", "ao", "à", "para", "até", "rumo"],
                "nl" => &["naar", "tot"],
                _ => return None,
            };
            let weak_dest: &[&str] = match lang {
                "de" | "it" => &["in"],
                "fr" | "es" => &["en"],
                "pt" => &["em"],
                _ => &[],
            };

            let mut origin: Option<usize> = None;
            let mut dest: Option<usize> = None;
            let mut weak_candidate: Option<usize> = None;
            for span in spans {
                let prefix_raw = &text[..span.start];
                let elided_origin = matches!(lang, "fr" | "it")
                    && (prefix_raw.ends_with("d'")
                        || prefix_raw.ends_with("d’")
                        || prefix_raw.ends_with("D'")
                        || prefix_raw.ends_with("D’")
                        || prefix_raw.to_lowercase().ends_with("dall'")
                        || prefix_raw.to_lowercase().ends_with("dall’"));
                let prev = preceding_word_skippable(text, span.start);
                if elided_origin || prev.as_deref().is_some_and(|w| origin_preps.contains(&w)) {
                    if origin.replace(span.entity_idx).is_some() {
                        return None;
                    }
                } else if prev.as_deref().is_some_and(|w| dest_preps.contains(&w)) {
                    if dest.replace(span.entity_idx).is_some() {
                        return None;
                    }
                } else if prev.as_deref().is_some_and(|w| weak_dest.contains(&w)) {
                    if weak_candidate.replace(span.entity_idx).is_some() {
                        return None;
                    }
                }
            }
            let final_dest = dest.or_else(|| {
                if origin.is_some() {
                    weak_candidate
                } else {
                    None
                }
            });
            match (origin, final_dest) {
                (Some(o), Some(d)) if o != d => Some((o, d)),
                _ => None,
            }
        };

    let (so, sd) = resolve_endpoints(src_plain, src_spans, src_lang)?;
    let (to, td) = resolve_endpoints(tgt_plain, tgt_spans, tgt_lang)?;
    if so == td && sd == to {
        return Some(
            "Check direction or route bounds: origin and destination swapped between source and translation."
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
        "pour", "de", "du", "del", "da", "do", "das", "dos", "em", "no", "na", "nas", "nos",
        "para", "por", "às", "ao", "nach", "zu", "zum", "zur", "bei", "aus", "für", "um", "am",
        "van", "naar", "bij", "aan", "op", "om", "voor", "alle", "per", "las", "los", "el", "la",
        "o",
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
        "england"
        | "britain"
        | "grossbritannien"
        | "royaume-uni"
        | "reino unido"
        | "verenigde koninkrijk"
        | "イギリス" => Some("country:uk"),
        "switzerland" | "schweiz" | "suisse" | "suiza" | "svizzera" | "suica" | "zwitserland"
        | "スイス" => Some("country:ch"),
        "austria" | "osterreich" | "autriche" | "oostenrijk" | "オーストリア" => {
            Some("country:at")
        }
        "netherlands" | "niederlande" | "pays-bas" | "paises baixos" | "paises bajos"
        | "paesi bassi" | "holland" | "nederland" | "オランダ" => Some("country:nl"),
        "portugal" | "ポルトガル" => Some("country:pt"),
        "belgium" | "belgien" | "belgique" | "belgica" | "belgio" | "belgie" | "ベルギー" => {
            Some("country:be")
        }
        "ireland" | "irland" | "irlande" | "irlanda" | "ierland" | "アイルランド" => {
            Some("country:ie")
        }
        "poland" | "polen" | "pologne" | "polonia" | "ポーランド" => Some("country:pl"),
        "hungary" | "ungarn" | "hongrie" | "hungria" | "ungheria" | "hongarije" | "ハンガリー" => {
            Some("country:hu")
        }
        "greece" | "griechenland" | "grece" | "grecia" | "griekenland" | "ギリシャ" => {
            Some("country:gr")
        }
        "sweden" | "schweden" | "suede" | "suecia" | "svezia" | "zweden" | "スウェーデン" => {
            Some("country:se")
        }
        "norway" | "norwegen" | "norvege" | "noruega" | "norvegia" | "noorwegen" | "ノルウェー" => {
            Some("country:no")
        }
        "denmark" | "danemark" | "dinamarca" | "danimarca" | "denemarken" | "デンマーク" => {
            Some("country:dk")
        }
        "finland" | "finnland" | "finlande" | "finlandia" | "フィンランド" => {
            Some("country:fi")
        }
        "russia" | "russland" | "russie" | "rusia" | "ロシア" => Some("country:ru"),
        "brazil" | "brasilien" | "bresil" | "brasil" | "ブラジル" => Some("country:br"),
        "canada" | "kanada" | "カナダ" => Some("country:ca"),
        "china" | "chine" | "cina" | "中国" => Some("country:cn"),
        "india" | "indien" | "inde" | "インド" => Some("country:in"),
        "egypt" | "agypten" | "egypte" | "egipto" | "egitto" | "egito" | "エジプト" => {
            Some("country:eg")
        }
        "turkey" | "turkei" | "turquie" | "turquia" | "turchia" | "turkije" | "トルコ" => {
            Some("country:tr")
        }
        "berlin" | "berlim" | "berlino" | "ベルリン" => Some("city:berlin"),
        "paris" | "parigi" | "parijs" | "パリ" => Some("city:paris"),
        "madrid" | "madri" | "マドリード" | "マドリッド" => Some("city:madrid"),
        "london" | "londres" | "londra" | "londen" | "ロンドン" => Some("city:london"),
        "munich" | "munchen" | "monaco" | "munique" | "ミュンヘン" => Some("city:munich"),
        "vienna" | "wien" | "vienne" | "viena" | "wenen" | "ウィーン" => Some("city:vienna"),
        "rome" | "rom" | "roma" | "ローマ" => Some("city:rome"),
        "milan" | "mailand" | "milano" | "milao" | "milaan" | "ミラノ" => Some("city:milan"),
        "venice" | "venedig" | "venise" | "venecia" | "venezia" | "veneza" | "venetie"
        | "ベネチア" | "ヴェネツィア" => Some("city:venice"),
        "cologne" | "koln" | "colonia" | "keulen" | "ケルン" => Some("city:cologne"),
        "nuremberg" | "nurnberg" | "norimberga" | "nuremberga" | "ニュルンベルク" => {
            Some("city:nuremberg")
        }
        "geneva" | "genf" | "geneve" | "ginebra" | "ginevra" | "genebra" | "ジュネーブ"
        | "ジュネーヴ" => Some("city:geneva"),
        "zurich" | "zurigo" | "zurique" | "チューリッヒ" => Some("city:zurich"),
        "brussels" | "brussel" | "bruxelles" | "bruselas" | "bruxelas" | "ブリュッセル" => {
            Some("city:brussels")
        }
        "lisbon" | "lissabon" | "lisbonne" | "lisboa" | "リスボン" => Some("city:lisbon"),
        "athens" | "athen" | "athenes" | "atenas" | "atene" | "アテネ" => Some("city:athens"),
        "cairo" | "kairo" | "le caire" | "el cairo" | "カイロ" => Some("city:cairo"),
        "moscow" | "moskau" | "moscou" | "moscu" | "mosca" | "moskou" | "モスクワ" => {
            Some("city:moscow")
        }
        "beijing" | "peking" | "pekin" | "pequim" | "北京" | "ペキン" => Some("city:beijing"),
        "tokyo" | "tokio" | "toquio" | "東京" | "トウキョウ" => Some("city:tokyo"),
        "osaka" | "大阪" | "オオサカ" => Some("city:osaka"),
        "kyoto" | "quioto" | "京都" | "キョウト" => Some("city:kyoto"),
        "warsaw" | "warschau" | "varsovie" | "varsovia" | "varsavia" | "ワルシャワ" => {
            Some("city:warsaw")
        }
        "prague" | "prag" | "praga" | "praag" | "プラハ" => Some("city:prague"),
        "frankfurt" | "francfort" | "francoforte" | "フランクフルト" => {
            Some("city:frankfurt")
        }
        "hamburg" | "hambourg" | "amburgo" | "hamburgo" | "ハンブルク" => Some("city:hamburg"),
        "florence" | "florenz" | "firenze" | "florencia" | "florenca" | "フィレンツェ" => {
            Some("city:florence")
        }
        "naples" | "neapel" | "napoli" | "napoles" | "ナポリ" => Some("city:naples"),
        "seville" | "sevilla" | "siviglia" | "sevilha" | "セビリア" => Some("city:seville"),
        "copenhagen"
        | "kopenhagen"
        | "copenhague"
        | "copenaghen"
        | "copenhaga"
        | "kobenhavn"
        | "コペンハーゲン" => Some("city:copenhagen"),
        "strasbourg" | "strassburg" | "estrasburgo" | "ストラスブール" => {
            Some("city:strasbourg")
        }
        "antwerp" | "antwerpen" | "anvers" | "amberes" | "antuerpia" | "アントワープ" => {
            Some("city:antwerp")
        }
        "basel" | "bale" | "basilea" | "basileia" | "バーゼル" => Some("city:basel"),
        "bern" | "berne" | "berna" | "ベルン" => Some("city:bern"),
        "stockholm" | "estocolmo" | "stoccolma" | "ストックホルム" => Some("city:stockholm"),
        "dublin" | "dublim" | "dublino" | "ダブリン" => Some("city:dublin"),
        "amsterdam" | "amsterda" | "amesterdao" | "アムステルダム" => Some("city:amsterdam"),
        "rotterdam" | "roterda" | "ロッテルダム" => Some("city:rotterdam"),
        "hague" | "haag" | "haya" | "haia" | "ハーグ" => Some("city:hague"),
        "budapest" | "budapeste" | "ブダペスト" => Some("city:budapest"),
        "bucharest" | "bukarest" | "bucarest" | "bucareste" | "bucaresti" | "ブカレスト" => {
            Some("city:bucharest")
        }
        "edinburgh" | "edimbourg" | "edimburgo" | "エディンバラ" => Some("city:edinburgh"),
        "helsinki" | "helsinquia" | "ヘルシンキ" => Some("city:helsinki"),
        "stuttgart" | "estugarda" | "シュトゥットガルト" => Some("city:stuttgart"),
        "dresden" | "dresda" | "ドレスデン" => Some("city:dresden"),
        "bologna" | "bolonha" | "ボローニャ" => Some("city:bologna"),
        "genoa" | "genua" | "genova" | "genes" | "ジェノバ" => Some("city:genoa"),
        "turin" | "turim" | "torino" | "トリノ" => Some("city:turin"),
        "marseille" | "marselha" | "marsiglia" | "マルセイユ" => Some("city:marseille"),
        "bordeaux" | "bordeus" | "burdeos" | "ボルドー" => Some("city:bordeaux"),
        "toulouse" | "tolosa" | "トゥールーズ" => Some("city:toulouse"),
        "ghent" | "gent" | "gand" | "gante" | "ヘント" => Some("city:ghent"),
        "salzburg" | "salzburgo" | "ザルツブルク" => Some("city:salzburg"),
        "freiburg" | "friburgo" | "フライブルク" => Some("city:freiburg"),
        "shanghai" | "xangai" | "上海" | "シャンハイ" => Some("city:shanghai"),
        "singapore" | "singapur" | "singapura" | "singapour" | "シンガポール" => {
            Some("city:singapore")
        }
        "seoul" | "seul" | "ソウル" => Some("city:seoul"),
        "istanbul" | "istambul" | "イスタンブール" => Some("city:istanbul"),
        "riyadh" | "riad" | "riade" | "リヤド" => Some("city:riyadh"),
        "lyon" | "lione" | "リヨン" => Some("city:lyon"),
        "danube" | "donau" | "danubio" | "danubiu" | "ドナウ" => Some("geo:danube"),
        "rhine" | "rhein" | "rhin" | "reno" | "rijn" | "ライン" => Some("geo:rhine"),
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

fn is_title_case_sentence(text: &str, offset: usize) -> bool {
    let start = text[..offset]
        .rfind(['.', '!', '?', '\n'])
        .map_or(0, |p| p + 1);
    let end = text[offset..]
        .find(['.', '!', '?', '\n'])
        .map_or(text.len(), |p| offset + p);
    let words: Vec<&str> = text[start..end]
        .unicode_words()
        .filter(|w| w.chars().any(char::is_alphabetic))
        .collect();
    if words.len() < 2 || words.len() > 12 {
        return false;
    }
    let long_words: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| w.chars().count() >= 4)
        .collect();
    !long_words.is_empty()
        && long_words
            .iter()
            .all(|w| w.chars().next().is_some_and(char::is_uppercase))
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
        if (sent_start && ENGLISH_SENTENCE_INITIAL_STOPWORDS.contains(&lower.as_str()))
            || is_title_case_sentence(src_plain, offset)
        {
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

fn split_temporal_clauses(text: &str, lang: &str) -> Vec<String> {
    let base = split_clauses(text, lang);
    let splits: &[&str] = match lang {
        "en" => &[" before ", " after ", " followed by ", " prior to "],
        "de" => &[
            " bevor ",
            " vor ",
            " nachdem ",
            " danach ",
            " anschließend ",
        ],
        "fr" => &[" avant de ", " avant ", " après ", " ensuite "],
        "es" => &[" antes de ", " antes ", " después de ", " después "],
        "it" => &[" prima di ", " prima ", " dopo ", " in seguito "],
        "pt" => &[
            " antes de ",
            " antes ",
            " depois de ",
            " depois ",
            " em seguida ",
        ],
        "nl" => &[" voordat ", " voor ", " nadat ", " daarna ", " vervolgens "],
        _ => &[],
    };
    let mut out = Vec::new();
    for clause in base {
        let clocks = extract_clock_tokens(&clause);
        if clocks.len() == 2 {
            let mut split_done = false;
            if lang == "ja" {
                for marker in ["して", "出し", "まり", "開き", "着し", "閉館し", "終了し"]
                {
                    if let Some(pos) = clause.find(marker) {
                        let cut = pos + marker.len();
                        let left = clause[..cut].trim();
                        let right = clause[cut..].trim();
                        if !left.is_empty() && !right.is_empty() {
                            out.push(left.to_string());
                            out.push(right.to_string());
                            split_done = true;
                            break;
                        }
                    }
                }
            } else {
                let lower = clause.to_lowercase();
                for sep in splits {
                    if let Some(pos) = lower.find(sep) {
                        let left = clause[..pos].trim();
                        let right = clause[pos + 1..].trim();
                        if extract_clock_tokens(left).len() == 1
                            && extract_clock_tokens(right).len() == 1
                        {
                            out.push(left.to_string());
                            out.push(right.to_string());
                            split_done = true;
                            break;
                        }
                    }
                }
            }
            if split_done {
                continue;
            }
        }
        out.push(clause);
    }
    out
}

fn find_replaced_range_token(text: &str, tokens: &[RangeToken], lang: &str) -> Option<String> {
    if lang == "ja" {
        let mut found: Option<String> = None;
        for t in tokens {
            let tail = text[t.end..].trim_start();
            let is_rep = tail.starts_with("の代わりに")
                || tail.starts_with("ではなく")
                || tail.starts_with("じゃなく");
            if is_rep {
                match &found {
                    None => found = Some(t.key.clone()),
                    Some(prev) if prev != &t.key => return None,
                    _ => {}
                }
            }
        }
        return found;
    }
    let markers: &[&str] = match lang {
        "en" => &["instead of", "rather than"],
        "de" => &["statt", "anstatt"],
        "fr" => &["au lieu de", "au lieu du", "au lieu des"],
        "es" => &["en lugar de", "en lugar del", "en vez de", "en vez del"],
        "it" => &[
            "invece di",
            "invece del",
            "invece della",
            "invece delle",
            "anziché",
        ],
        "pt" => &[
            "em vez de",
            "em vez do",
            "em vez da",
            "em vez das",
            "em vez dos",
            "no lugar de",
            "no lugar do",
            "no lugar da",
            "ao invés de",
            "ao invés das",
        ],
        "nl" => &["in plaats van"],
        _ => return None,
    };
    let lower = text.to_lowercase();
    let mut found: Option<String> = None;
    for t in tokens {
        let mut prefix = lower[..t.start].trim_end();
        for _ in 0..2 {
            if let Some(m) = markers.iter().find(|m| {
                prefix
                    .strip_suffix(*m)
                    .is_some_and(|b| b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
            }) {
                let _ = m;
                match &found {
                    None => found = Some(t.key.clone()),
                    Some(prev) if prev != &t.key => return None,
                    _ => {}
                }
                break;
            }
            let Some((head, tail_word)) = prefix.rsplit_once(char::is_whitespace) else {
                break;
            };
            if matches!(
                tail_word,
                "at" | "on"
                    | "in"
                    | "by"
                    | "from"
                    | "to"
                    | "um"
                    | "am"
                    | "à"
                    | "a"
                    | "au"
                    | "aux"
                    | "en"
                    | "alle"
                    | "all'"
                    | "alla"
                    | "às"
                    | "as"
                    | "ao"
                    | "las"
                    | "los"
                    | "el"
                    | "la"
                    | "om"
                    | "op"
            ) {
                prefix = head.trim_end();
                continue;
            }
            break;
        }
    }
    found
}

fn find_negated_range_token(text: &str, tokens: &[RangeToken], lang: &str) -> Option<String> {
    if lang == "ja" {
        let mut found: Option<String> = None;
        for t in tokens {
            let tail = text[t.end..].trim_start();
            let after_p = tail
                .strip_prefix('に')
                .or_else(|| tail.strip_prefix('で'))
                .unwrap_or(tail);
            if after_p.starts_with("ではなく")
                || after_p.starts_with("ではない")
                || after_p.starts_with("ではありません")
                || after_p.starts_with("じゃなくて")
                || after_p.starts_with("じゃない")
            {
                match &found {
                    None => found = Some(t.key.clone()),
                    Some(prev) if prev != &t.key => return None,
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
    let lower = text.to_lowercase();
    let mut found: Option<String> = None;
    for t in tokens {
        let mut prefix = lower[..t.start].trim_end();
        for _ in 0..3 {
            if let Some(neg) = neg_words.iter().find(|nw| {
                prefix
                    .strip_suffix(*nw)
                    .is_some_and(|b| b.is_empty() || b.ends_with(|c: char| !c.is_alphanumeric()))
            }) {
                let _ = neg;
                match &found {
                    None => found = Some(t.key.clone()),
                    Some(prev) if prev != &t.key => return None,
                    _ => {}
                }
                break;
            }
            let Some((head, tail_word)) = prefix.rsplit_once(char::is_whitespace) else {
                break;
            };
            if matches!(
                tail_word,
                "at" | "on"
                    | "in"
                    | "by"
                    | "from"
                    | "to"
                    | "um"
                    | "am"
                    | "à"
                    | "a"
                    | "au"
                    | "en"
                    | "alle"
                    | "allem"
                    | "às"
                    | "ao"
                    | "as"
                    | "os"
                    | "o"
                    | "las"
                    | "los"
                    | "el"
                    | "la"
                    | "om"
                    | "op"
                    | "em"
                    | "no"
                    | "na"
            ) {
                prefix = head.trim_end();
                continue;
            }
            break;
        }
    }
    found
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

    // Check replacement/negation contrast across clocks, weekdays, and month-day dates.
    let src_clocks = extract_clock_tokens(src_plain);
    let tgt_clocks = extract_clock_tokens(tgt_plain);
    if let (Some(sr), Some(tr)) = (
        find_replaced_range_token(src_plain, &src_clocks, src_lang),
        find_replaced_range_token(tgt_plain, &tgt_clocks, tgt_lang),
    ) && sr != tr
    {
        return Some(
            "Check time choice: the replaced or excluded clock time switched between source and translation."
                .into(),
        );
    }
    if let (Some(sn), Some(tn)) = (
        find_negated_range_token(src_plain, &src_clocks, src_lang),
        find_negated_range_token(tgt_plain, &tgt_clocks, tgt_lang),
    ) && sn != tn
    {
        return Some(
            "Check negated time: the excluded clock time switched between source and translation."
                .into(),
        );
    }

    let src_days = extract_weekday_tokens(src_plain);
    let tgt_days = extract_weekday_tokens(tgt_plain);
    if let (Some(sr), Some(tr)) = (
        find_replaced_range_token(src_plain, &src_days, src_lang),
        find_replaced_range_token(tgt_plain, &tgt_days, tgt_lang),
    ) && sr != tr
    {
        return Some(
            "Check schedule choice: the replaced or excluded weekday switched between source and translation."
                .into(),
        );
    }
    if let (Some(sn), Some(tn)) = (
        find_negated_range_token(src_plain, &src_days, src_lang),
        find_negated_range_token(tgt_plain, &tgt_days, tgt_lang),
    ) && sn != tn
    {
        return Some(
            "Check negated schedule: the excluded weekday switched between source and translation."
                .into(),
        );
    }

    let src_dates = extract_month_day_tokens(src_plain);
    let tgt_dates = extract_month_day_tokens(tgt_plain);
    if let (Some(sr), Some(tr)) = (
        find_replaced_range_token(src_plain, &src_dates, src_lang),
        find_replaced_range_token(tgt_plain, &tgt_dates, tgt_lang),
    ) && sr != tr
    {
        return Some(
            "Check date choice: the replaced or excluded calendar date switched between source and translation."
                .into(),
        );
    }

    let side_phases = |text: &str, lang: &str| -> Option<BTreeMap<String, TemporalPhase>> {
        let mut by_clock: BTreeMap<String, TemporalPhase> = BTreeMap::new();
        for clause in split_temporal_clauses(text, lang) {
            let clocks = extract_clock_tokens(&clause);
            if clocks.len() != 1 {
                if clocks.len() > 1 {
                    return None;
                }
                continue;
            }
            let phase = classify_temporal_phase(&clause, lang)?;
            by_clock.insert(clocks[0].key.clone(), phase);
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

fn parse_am_pm_suffix(after: &str) -> Option<(bool, usize)> {
    let ws = after.bytes().take_while(|&b| b == b' ').count();
    let rest = &after[ws..];
    for (pat, is_pm) in [("a.m.", false), ("p.m.", true), ("am", false), ("pm", true)] {
        if rest
            .get(..pat.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(pat))
            && !rest
                .as_bytes()
                .get(pat.len())
                .is_some_and(u8::is_ascii_alphanumeric)
        {
            return Some((is_pm, ws + pat.len()));
        }
    }
    None
}

fn adjust_12h(hh: u32, is_pm: bool) -> u32 {
    if is_pm {
        if hh < 12 { hh + 12 } else { hh }
    } else if hh == 12 {
        0
    } else {
        hh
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
        let num_len = i - start;
        let bound_left = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        if num_len <= 2 && bound_left && i < bytes.len() && bytes[i] == b':' {
            let min_start = i + 1;
            if min_start + 1 < bytes.len()
                && bytes[min_start].is_ascii_digit()
                && bytes[min_start + 1].is_ascii_digit()
                && !bytes.get(min_start + 2).is_some_and(u8::is_ascii_digit)
            {
                let mut hh: u32 = text[start..i].parse().unwrap_or(99);
                let mm: u32 = text[min_start..min_start + 2].parse().unwrap_or(99);
                if hh <= 24 && mm <= 59 {
                    let mut end = min_start + 2;
                    if let Some((is_pm, extra)) = parse_am_pm_suffix(&text[end..])
                        && hh <= 12
                    {
                        hh = adjust_12h(hh, is_pm);
                        end += extra;
                    }
                    out.push(RangeToken {
                        key: format!("{hh:02}:{mm:02}"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                }
            }
        }
        // German dot clock `08.30 Uhr` or `um 08.30`
        if num_len <= 2 && bound_left && i < bytes.len() && bytes[i] == b'.' {
            let min_start = i + 1;
            if min_start + 1 < bytes.len()
                && bytes[min_start].is_ascii_digit()
                && bytes[min_start + 1].is_ascii_digit()
                && !bytes.get(min_start + 2).is_some_and(u8::is_ascii_digit)
            {
                let hh: u32 = text[start..i].parse().unwrap_or(99);
                let mm: u32 = text[min_start..min_start + 2].parse().unwrap_or(99);
                let after = text[min_start + 2..].trim_start().to_lowercase();
                let before_word = preceding_word_lower(text, start).unwrap_or_default();
                let clock_cue = after.starts_with("uhr")
                    || after.starts_with("uur")
                    || matches!(before_word.as_str(), "um" | "om" | "kl" | "alle" | "às");
                if clock_cue && hh <= 24 && mm <= 59 {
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
        // French / Portuguese `08h30`, `8 h 30`, or whole hour `à 9h`
        if num_len <= 2 && bound_left {
            let mut h_pos = i;
            while h_pos < bytes.len() && bytes[h_pos] == b' ' {
                h_pos += 1;
            }
            if bytes.get(h_pos).copied() == Some(b'h') {
                let mut m_start = h_pos + 1;
                while m_start < bytes.len() && bytes[m_start] == b' ' {
                    m_start += 1;
                }
                if m_start + 1 < bytes.len()
                    && bytes[m_start].is_ascii_digit()
                    && bytes[m_start + 1].is_ascii_digit()
                    && !bytes
                        .get(m_start + 2)
                        .is_some_and(u8::is_ascii_alphanumeric)
                {
                    let hh: u32 = text[start..i].parse().unwrap_or(99);
                    let mm: u32 = text[m_start..m_start + 2].parse().unwrap_or(99);
                    if hh <= 24 && mm <= 59 {
                        out.push(RangeToken {
                            key: format!("{hh:02}:{mm:02}"),
                            start,
                            end: m_start + 2,
                        });
                        i = m_start + 2;
                        continue;
                    }
                } else if h_pos == i && !bytes.get(i + 1).is_some_and(u8::is_ascii_alphanumeric) {
                    let hh: u32 = text[start..i].parse().unwrap_or(99);
                    let prev_w = preceding_word_lower(text, start).unwrap_or_default();
                    let prev_dash = text[..start].trim_end().ends_with(['-', '–', '—']);
                    if hh <= 24
                        && (prev_dash
                            || matches!(
                                prev_w.as_str(),
                                "à" | "a"
                                    | "de"
                                    | "dès"
                                    | "vers"
                                    | "avant"
                                    | "après"
                                    | "jusqu"
                                    | "às"
                                    | "das"
                                    | "para"
                                    | "até"
                            ))
                    {
                        out.push(RangeToken {
                            key: format!("{hh:02}:00"),
                            start,
                            end: i + 1,
                        });
                        i += 1;
                        continue;
                    }
                }
            }
        }
        // Japanese `9時30分`, `9時半`, or `9時` (never match durations like `9時間` or invalid `9時70分`)
        if num_len <= 2 && bound_left && text[i..].starts_with('時') {
            let hh: u32 = text[start..i].parse().unwrap_or(99);
            let after_ji = &text[i + '時'.len_utf8()..];
            let m_bytes = after_ji.bytes().take_while(u8::is_ascii_digit).count();
            if after_ji.starts_with('間') {
                // Duration (`9時間`), not a clock time.
            } else if (1..=2).contains(&m_bytes) && after_ji[m_bytes..].starts_with('分') {
                let mm: u32 = after_ji[..m_bytes].parse().unwrap_or(99);
                if hh <= 24 && mm <= 59 {
                    let end = i + '時'.len_utf8() + m_bytes + '分'.len_utf8();
                    out.push(RangeToken {
                        key: format!("{hh:02}:{mm:02}"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                }
            } else if m_bytes == 0 && after_ji.starts_with('半') && hh <= 24 {
                let end = i + '時'.len_utf8() + '半'.len_utf8();
                out.push(RangeToken {
                    key: format!("{hh:02}:30"),
                    start,
                    end,
                });
                i = end;
                continue;
            } else if m_bytes == 0 && hh <= 24 {
                let end = i + '時'.len_utf8();
                out.push(RangeToken {
                    key: format!("{hh:02}:00"),
                    start,
                    end,
                });
                i = end;
                continue;
            }
        }
        // German `9 Uhr` / `9 Uhr 30`
        if num_len <= 2 && bound_left {
            let after = &text[i..];
            let ws = after.bytes().take_while(|&b| b == b' ').count();
            if ws >= 1 && after[ws..].starts_with("Uhr") {
                let hh: u32 = text[start..i].parse().unwrap_or(99);
                if hh <= 24 {
                    let mut end = i + ws + 3;
                    let mut mm = 0u32;
                    let after_uhr = &text[end..];
                    let ws2 = after_uhr.bytes().take_while(|&b| b == b' ').count();
                    let min_s = &after_uhr[ws2..];
                    let min_b = min_s.bytes().take_while(u8::is_ascii_digit).count();
                    if min_b == 2
                        && !min_s.as_bytes().get(2).is_some_and(u8::is_ascii_digit)
                        && let Ok(parsed_m) = min_s[..2].parse::<u32>()
                        && parsed_m <= 59
                    {
                        mm = parsed_m;
                        end += ws2 + 2;
                    }
                    out.push(RangeToken {
                        key: format!("{hh:02}:{mm:02}"),
                        start,
                        end,
                    });
                    i = end;
                    continue;
                }
            }
        }
        // English `9 AM` / `2 PM`
        if num_len <= 2
            && bound_left
            && let Some((is_pm, extra)) = parse_am_pm_suffix(&text[i..])
        {
            let hh: u32 = text[start..i].parse().unwrap_or(99);
            if (1..=12).contains(&hh) {
                let h24 = adjust_12h(hh, is_pm);
                let end = i + extra;
                out.push(RangeToken {
                    key: format!("{h24:02}:00"),
                    start,
                    end,
                });
                i = end;
                continue;
            }
        }
    }
    out
}

fn month_canonical(word: &str) -> Option<&'static str> {
    let f = fold_ascii_latin(word);
    match f.as_str() {
        "january" | "januar" | "janvier" | "enero" | "gennaio" | "janeiro" | "januari" | "1月" => {
            Some("mon:01")
        }
        "february" | "februar" | "fevrier" | "febrero" | "febbraio" | "fevereiro" | "februari"
        | "2月" => Some("mon:02"),
        "march" | "marz" | "mars" | "marzo" | "marco" | "maart" | "3月" => Some("mon:03"),
        "april" | "avril" | "abril" | "aprile" | "4月" => Some("mon:04"),
        "may" | "mai" | "mayo" | "maggio" | "maio" | "mei" | "5月" => Some("mon:05"),
        "june" | "juni" | "juin" | "junio" | "giugno" | "junho" | "6月" => Some("mon:06"),
        "july" | "juli" | "juillet" | "julio" | "luglio" | "julho" | "7月" => Some("mon:07"),
        "august" | "aout" | "agosto" | "augustus" | "8月" => Some("mon:08"),
        "september" | "septembre" | "septiembre" | "settembre" | "setembro" | "9月" => {
            Some("mon:09")
        }
        "october" | "oktober" | "octobre" | "octubre" | "ottobre" | "outubro" | "10月" => {
            Some("mon:10")
        }
        "november" | "novembre" | "noviembre" | "novembro" | "11月" => Some("mon:11"),
        "december" | "dezember" | "decembre" | "diciembre" | "dicembre" | "dezembro" | "12月" => {
            Some("mon:12")
        }
        _ => None,
    }
}

fn extract_month_tokens(text: &str) -> Vec<RangeToken> {
    let mut out = Vec::new();
    for (offset, word) in text.unicode_word_indices() {
        // Avoid English auxiliary verb "may" in modals like "may not"
        if word == "may" {
            continue;
        }
        if let Some(canon) = month_canonical(word) {
            out.push(RangeToken {
                key: canon.to_string(),
                start: offset,
                end: offset + word.len(),
            });
        }
    }
    if out.is_empty() {
        for m in (1u8..=12).rev() {
            let needle = format!("{m}月");
            if let Some(pos) = text.find(&needle)
                && !text[pos + needle.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c == '日')
            {
                out.push(RangeToken {
                    key: format!("mon:{m:02}"),
                    start: pos,
                    end: pos + needle.len(),
                });
            }
        }
        out.sort_by_key(|t| t.start);
    }
    out
}

fn extract_month_day_tokens(text: &str) -> Vec<RangeToken> {
    let mut out = Vec::new();
    let words: Vec<(usize, &str)> = text.unicode_word_indices().collect();
    for i in 0..words.len() {
        let (off, w) = words[i];
        if w == "may" {
            continue;
        }
        let Some(mon) = month_canonical(w) else {
            continue;
        };
        let mon_num = &mon[4..];
        // "June 4"
        if let Some(&(next_off, nw)) = words.get(i + 1)
            && !text[off + w.len()..next_off].contains([',', '.', ';', ':', '\n'])
            && let Ok(day) = nw.parse::<u32>()
            && (1..=31).contains(&day)
        {
            out.push(RangeToken {
                key: format!("date:{mon_num}-{day:02}"),
                start: off,
                end: next_off + nw.len(),
            });
            continue;
        }
        // "4 June" / "4. Juni" / "4 de junio"
        let prev_idx = i.checked_sub(1).and_then(|p| {
            if matches!(words[p].1.to_lowercase().as_str(), "de" | "of") {
                p.checked_sub(1)
            } else {
                Some(p)
            }
        });
        if let Some(pi) = prev_idx {
            let (poff, pw) = words[pi];
            if !text[poff + pw.len()..off].contains([',', ';', ':', '\n'])
                && let Ok(day) = pw.parse::<u32>()
                && (1..=31).contains(&day)
            {
                out.push(RangeToken {
                    key: format!("date:{mon_num}-{day:02}"),
                    start: poff,
                    end: off + w.len(),
                });
            }
        }
    }
    // Japanese "6月4日"
    for (pos, _) in text.match_indices('月') {
        let before = &text[..pos];
        let m_start = before.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let after = &text[pos + '月'.len_utf8()..];
        let d_len = after.bytes().take_while(u8::is_ascii_digit).count();
        if let (Ok(m), Ok(d)) = (
            before[m_start..].parse::<u32>(),
            after[..d_len].parse::<u32>(),
        ) && (1..=12).contains(&m)
            && (1..=31).contains(&d)
            && after[d_len..].starts_with('日')
        {
            out.push(RangeToken {
                key: format!("date:{m:02}-{d:02}"),
                start: m_start,
                end: pos + '月'.len_utf8() + d_len + '日'.len_utf8(),
            });
        }
    }
    out.sort_by_key(|t| t.start);
    out.dedup_by(|a, b| a.start == b.start);
    out
}

fn preceding_word_skippable(text: &str, byte_offset: usize) -> Option<String> {
    let unconditional = [
        "the", "las", "los", "le", "les", "el", "as", "os", "o", "il", "lo", "het", "ore", "uur",
        "kl",
    ];
    let after_prep = ["a", "la", "der", "die", "das", "dem", "den", "des"];
    let mut cur = text[..byte_offset].trim_end();
    for _ in 0..2 {
        let word = cur
            .unicode_words()
            .next_back()
            .filter(|w| cur.ends_with(w) || cur.trim_end_matches('.').ends_with(w))?;
        let lower = word.to_lowercase();
        let cut = cur.rfind(word)?;
        let before = cur[..cut].trim_end();
        if unconditional.contains(&lower.as_str()) {
            cur = before;
            continue;
        }
        if after_prep.contains(&lower.as_str()) && !before.is_empty() {
            let prev_ok = before.unicode_words().next_back().is_some_and(|pw| {
                matches!(
                    pw.to_lowercase().as_str(),
                    "from"
                        | "to"
                        | "until"
                        | "till"
                        | "at"
                        | "by"
                        | "before"
                        | "after"
                        | "in"
                        | "on"
                        | "von"
                        | "vom"
                        | "ab"
                        | "nach"
                        | "zu"
                        | "bis"
                        | "de"
                        | "du"
                        | "des"
                        | "depuis"
                        | "dès"
                        | "para"
                        | "até"
                        | "desde"
                        | "hasta"
                        | "da"
                        | "fino"
                        | "van"
                        | "vanaf"
                        | "tot"
                        | "naar"
                )
            });
            if prev_ok {
                cur = before;
                continue;
            }
        }
        return Some(lower);
    }
    None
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
    let prefix_last = preceding_word_skippable(text, a.start).unwrap_or_default();

    let is_bare_dash = matches!(
        between.as_str(),
        "-" | "–" | "—" | "->" | "〜" | "～" | "to" | "bis" | "until" | "till"
    );
    let directed = if is_bare_dash {
        true
    } else if lang == "ja" {
        let after_trim = after_b.trim_start_matches('頃').trim_start_matches('に');
        between_raw.contains("から")
            && (after_trim.starts_with("まで")
                || after_b.starts_with("へ")
                || after_b.starts_with("に")
                || between_raw.contains("〜"))
    } else {
        let valid_start = match lang {
            "en" => matches!(prefix_last.as_str(), "from" | "since"),
            "de" => matches!(prefix_last.as_str(), "von" | "vom" | "ab"),
            "fr" => matches!(prefix_last.as_str(), "de" | "du" | "dès" | "depuis"),
            "es" => matches!(prefix_last.as_str(), "de" | "desde" | "del"),
            "it" => matches!(prefix_last.as_str(), "da" | "dal" | "dalle" | "dall"),
            "pt" => matches!(prefix_last.as_str(), "de" | "das" | "do" | "da" | "desde"),
            "nl" => matches!(prefix_last.as_str(), "van" | "vanaf"),
            _ => false,
        };
        let end_markers: &[&str] = match lang {
            "en" => &["to", "until", "till", "through"],
            "de" => &["bis", "auf", "zu", "zum", "zur"],
            "fr" => &["à", "a", "au", "aux", "jusqu'à", "jusqu'au"],
            "es" => &["a", "al", "hasta"],
            "it" => &["a", "al", "alle", "all", "fino"],
            "pt" => &["a", "ao", "à", "aos", "às", "as", "até", "para"],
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

    let src_dates = extract_month_day_tokens(src_plain);
    let tgt_dates = extract_month_day_tokens(tgt_plain);
    if let (Some((sa, sb)), Some((ta, tb))) = (
        match_directional_range_pair(src_plain, src_lang, &src_dates),
        match_directional_range_pair(tgt_plain, tgt_lang, &tgt_dates),
    ) && sa == tb
        && sb == ta
    {
        return Some(
            "Check schedule bounds: original and target calendar dates swapped between source and translation."
                .into(),
        );
    }
    None
}

fn classify_temporal_phase(clause: &str, lang: &str) -> Option<TemporalPhase> {
    if lang == "ja" {
        let origin = [
            "出発",
            "発車",
            "開館",
            "開店",
            "開演",
            "開始",
            "始発",
            "最初",
            "当初",
            "以前",
            "往路",
            "搭乗",
            "乗車",
            "チェックイン",
            "朝",
            "午前",
            "朝食",
        ]
        .iter()
        .any(|p| clause.contains(p));
        let dest = [
            "到着",
            "終着",
            "閉館",
            "閉店",
            "閉演",
            "終了",
            "終電",
            "最後",
            "最終",
            "復路",
            "帰着",
            "着陸",
            "降車",
            "チェックアウト",
            "夕方",
            "午後",
            "夕食",
            "深夜",
        ]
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
        "takeoff",
        "pickup",
        "checkin",
        "outbound",
        "earliest",
        "initial",
        "initially",
        "original",
        "originally",
        "previously",
        "formerly",
        "first",
        "earlier",
        "dawn",
        "sunrise",
        "breakfast",
        "abfährt",
        "abfahrt",
        "abfahren",
        "abflug",
        "frühstück",
        "erste",
        "ersten",
        "zunächst",
        "ursprünglich",
        "zuvor",
        "früher",
        "hinfahrt",
        "hinflug",
        "einstieg",
        "frühestens",
        "start",
        "starts",
        "started",
        "startet",
        "begin",
        "begins",
        "began",
        "beginnt",
        "beginn",
        "part",
        "partir",
        "départ",
        "décollage",
        "ouverture",
        "premier",
        "première",
        "initialement",
        "auparavant",
        "aller",
        "sale",
        "salida",
        "apertura",
        "primero",
        "primera",
        "inicialmente",
        "originalmente",
        "anteriormente",
        "ida",
        "madrugada",
        "desayuno",
        "parte",
        "partenza",
        "primo",
        "prima",
        "inizialmente",
        "originariamente",
        "andata",
        "colazione",
        "partida",
        "saída",
        "abertura",
        "primeiro",
        "primeira",
        "início",
        "vertrekt",
        "vertrek",
        "vertrok",
        "eerste",
        "aanvankelijk",
        "oorspronkelijk",
        "voorheen",
        "opening",
        "instappen",
        "heenreis",
        "ontbijt",
        "commence",
        "empieza",
        "comienza",
        "inizia",
        "comincia",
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
        "board",
        "boarding",
        "embarque",
        "embarquement",
        "imbarco",
        "morning",
        "morgens",
        "vormittags",
        "matin",
        "matinée",
        "mattina",
        "mattino",
        "manhã",
        "ochtend",
        "ochtends",
        "voormiddag",
    ]) || (lang == "de" && has_any(&["fährt", "fuhr"]) && has_any(&["ab"]));

    let dest = has_any(&[
        "arrive",
        "arrives",
        "arrived",
        "arrival",
        "checkout",
        "dropoff",
        "touchdown",
        "inbound",
        "latest",
        "last",
        "second",
        "final",
        "finally",
        "afterward",
        "afterwards",
        "dusk",
        "sunset",
        "midnight",
        "dinner",
        "supper",
        "afternoon",
        "tonight",
        "night",
        "ankommt",
        "ankunft",
        "rückfahrt",
        "rückflug",
        "rückkehr",
        "ausstieg",
        "spätestens",
        "zweite",
        "zweiten",
        "letzte",
        "letzten",
        "schließlich",
        "mitternacht",
        "abendessen",
        "nacht",
        "reach",
        "reaches",
        "reached",
        "arriver",
        "arrivée",
        "fermeture",
        "clôture",
        "deuxième",
        "seconde",
        "enfin",
        "dernier",
        "dernière",
        "retour",
        "dîner",
        "nuit",
        "minuit",
        "llega",
        "llegada",
        "cierre",
        "finaliza",
        "segundo",
        "segunda",
        "finalmente",
        "último",
        "última",
        "regreso",
        "vuelta",
        "cena",
        "tarde",
        "noche",
        "medianoche",
        "arriva",
        "arrivo",
        "chiusura",
        "infine",
        "ultimo",
        "ultima",
        "ritorno",
        "notte",
        "mezzanotte",
        "chega",
        "chegada",
        "fechamento",
        "encerramento",
        "retorno",
        "volta",
        "jantar",
        "noite",
        "desembarque",
        "aankomst",
        "sluiting",
        "tweede",
        "laatste",
        "terugkeer",
        "terugkomst",
        "middag",
        "namiddag",
        "diner",
        "middernacht",
        "end",
        "ends",
        "ended",
        "endet",
        "eindigt",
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
        "land",
        "landing",
        "landung",
        "atterrissage",
        "aterrizaje",
        "atterraggio",
        "aterrissagem",
        "evening",
        "abends",
        "abend",
        "nachmittags",
        "nachmittag",
        "soir",
        "soirée",
        "sera",
        "serata",
        "avond",
        "avonds",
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

fn is_passive_voice(text: &str, lang: &str) -> bool {
    if lang == "ja" {
        return text.contains("られ") || text.contains("され");
    }
    let lower_words: Vec<String> = text.unicode_words().map(|w| w.to_lowercase()).collect();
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
        "nl" => has_any(&["werd", "werden", "wordt", "worden", "is", "zijn"]) && has_any(&["door"]),
        _ => false,
    }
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
    } else if between_lower.unicode_words().next().is_some()
        && between_lower
            .unicode_words()
            .all(|w| compound_conj.contains(&w))
    {
        return true;
    }

    is_passive_voice(text, lang)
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
            "delivers",
            "delivered",
            "told",
            "tell",
            "tells",
            "pass",
            "passes",
            "passed",
            "transfer",
            "transfers",
            "transferred",
            "owe",
            "owes",
            "owed",
            "promise",
            "promises",
            "promised",
            "write",
            "writes",
            "wrote",
            "mail",
            "mails",
            "mailed",
            "email",
            "emails",
            "emailed",
            "offer",
            "offers",
            "offered",
            "grant",
            "grants",
            "granted",
            "refund",
            "refunds",
            "refunded",
            "reimburse",
            "reimburses",
            "reimbursed",
            "assign",
            "assigns",
            "assigned",
            "forward",
            "forwards",
            "forwarded",
            "show",
            "shows",
            "showed",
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
            "uitbetaald",
            "uitbetaalde",
            "terugbetaald",
            "terugbetaalde",
            "gegeven",
            "gaf",
            "geeft",
            "teruggegeven",
            "teruggaf",
            "doorgegeven",
            "doorgaf",
            "gestuurd",
            "stuurde",
            "stuurt",
            "sturen",
            "verstuurd",
            "verstuurde",
            "verstuurt",
            "toegestuurd",
            "doorgestuurd",
            "gezonden",
            "zond",
            "zendt",
            "verzonden",
            "verzond",
            "toegezonden",
            "toezond",
            "geleend",
            "leende",
            "leent",
            "uitgeleend",
            "verkocht",
            "verkoopt",
            "overhandigde",
            "overhandigt",
            "overhandigd",
            "overgemaakt",
            "overmaakte",
            "overmaakt",
            "maakte",
            "gestort",
            "stortte",
            "stort",
            "geschonken",
            "schonk",
            "schenkt",
            "beloofde",
            "belooft",
            "beloofd",
            "vertelde",
            "vertelt",
            "verteld",
            "zei",
            "gezegd",
            "zegt",
            "schreef",
            "schrijft",
            "geschreven",
            "gereikt",
            "reikte",
            "uitgereikt",
            "geleverd",
            "leverde",
            "levert",
            "bezorgde",
            "bezorgt",
            "bezorgd",
            "gemaild",
            "mailde",
            "mailt",
            "aangeboden",
            "bood",
            "biedt",
            "gegund",
            "gunde",
            "gunt",
            "vergoed",
            "vergoedde",
            "vergoedt",
            "toegekend",
            "kende",
            "overgedragen",
            "droeg",
            "getoond",
            "toonde",
            "toont",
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
        "nl" => &["aan", "voor", "naar", "tegen"],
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

        // 5. Directional route swaps (Latin + exonyms + Japanese) vs symmetric between abstention
        let route_ok = check_segment_qa(
            &SegmentIr::plain("The express bus goes from Munich to Zurich."),
            &SegmentIr::plain("Der Expressbus fährt nach Zürich von München aus."),
            None,
            None,
            &cfg_de,
        );
        assert!(route_ok.warnings.is_empty(), "{:?}", route_ok.warnings);

        let route_swap = check_segment_qa(
            &SegmentIr::plain("The express bus goes from Munich to Zurich."),
            &SegmentIr::plain("Der Expressbus fährt von Zürich nach München."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            route_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let route_ja_swap = check_segment_qa(
            &SegmentIr::plain("Flight runs from Tokyo to Osaka."),
            &SegmentIr::plain("大阪から東京への便です。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            route_ja_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let between_ok = check_segment_qa(
            &SegmentIr::plain("Trains run between Bern and Lyon."),
            &SegmentIr::plain("Züge verkehren zwischen Lyon und Bern."),
            None,
            None,
            &cfg_de,
        );
        assert!(between_ok.warnings.is_empty(), "{:?}", between_ok.warnings);

        // 6. Clause-local schedule & clock pairings + post-entity contrastive negation + replacement
        let sched_swap = check_segment_qa(
            &SegmentIr::plain(
                "On Monday the office opens at 09:30 and on Friday it opens at 14:00.",
            ),
            &SegmentIr::plain(
                "Am Freitag öffnet das Büro um 09:30 Uhr und am Montag öffnet es um 14:00 Uhr.",
            ),
            None,
            None,
            &cfg_de,
        );
        assert!(
            sched_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let sched_ok = check_segment_qa(
            &SegmentIr::plain(
                "On Monday the office opens at 09:30 and on Friday it opens at 14:00.",
            ),
            &SegmentIr::plain(
                "Am Freitag öffnet das Büro um 14:00 Uhr und am Montag öffnet es um 09:30 Uhr.",
            ),
            None,
            None,
            &cfg_de,
        );
        assert!(sched_ok.warnings.is_empty(), "{:?}", sched_ok.warnings);

        let date_range_swap = check_segment_qa(
            &SegmentIr::plain("The deadline moved from June 4 to June 12."),
            &SegmentIr::plain("Die Frist wurde vom 12. Juni auf den 4. Juni verschoben."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            date_range_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let post_neg_swap = check_segment_qa(
            &SegmentIr::plain("The branch in Bern is open, while the branch in Lyon is not."),
            &SegmentIr::plain(
                "La succursale de Lyon est ouverte, tandis que celle de Bern ne l'est pas.",
            ),
            None,
            None,
            &cfg_fr,
        );
        assert!(
            post_neg_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let replace_swap = check_segment_qa(
            &SegmentIr::plain("Mara met Nora in Lyon instead of Bern."),
            &SegmentIr::plain("Mara traf Nora in Bern statt in Lyon."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            replace_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let nl_perfect_swap = check_segment_qa(
            &SegmentIr::plain("Mara sent Nora the invoice."),
            &SegmentIr::plain("Nora heeft Mara de factuur gestuurd."),
            None,
            None,
            &cfg_nl,
        );
        assert!(
            nl_perfect_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );
    }

    #[test]
    fn catches_localized_clocks_single_clause_phase_contrastive_times_and_ja_pt_entities() {
        let cfg_ja = QaConfig::new("en", "ja");
        let cfg_pt = QaConfig::new("en", "pt");
        let cfg_de = QaConfig::new("en", "de");

        // Direct clock extraction across AM/PM, German dot/Uhr, French/PT h, and Japanese 半/時 (skipping durations like 9時間)
        let parsed_clocks: Vec<String> =
            extract_clock_tokens("9:30 AM 2 PM 08.30 Uhr 9 Uhr 45 à 9h 9時半 14時 9時間")
                .into_iter()
                .map(|t| t.key)
                .collect();
        assert_eq!(
            parsed_clocks,
            vec![
                "09:30", "14:00", "08:30", "09:45", "09:00", "09:30", "14:00"
            ]
        );

        // Single-sentence temporal connector + localized Japanese clock tokens
        let jp_clock_swap = check_segment_qa(
            &SegmentIr::plain("The tour departs at 09:30 and arrives at 14:00."),
            &SegmentIr::plain("ツアーは14時00分に出発して9時30分に到着します。"),
            None,
            None,
            &cfg_ja,
        );
        assert!(
            jp_clock_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let jp_clock_ok = check_segment_qa(
            &SegmentIr::plain("The tour departs at 09:30 and arrives at 14:00."),
            &SegmentIr::plain("ツアーは9時30分に出発して14時00分に到着します。"),
            None,
            None,
            &cfg_ja,
        );
        assert!(
            jp_clock_ok.warnings.is_empty(),
            "{:?}",
            jp_clock_ok.warnings
        );

        // Contrastive clock time replacement and negation
        let replaced_clock_swap = check_segment_qa(
            &SegmentIr::plain("The bell rings at 10:00 instead of 09:00."),
            &SegmentIr::plain("Die Glocke läutet um 09:00 Uhr statt um 10:00 Uhr."),
            None,
            None,
            &cfg_de,
        );
        assert!(
            replaced_clock_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        // Portuguese article/contraction direction & Japanese exonym entity preservation
        let pt_dir_swap = check_segment_qa(
            &SegmentIr::plain("The train goes from Munich to Zurich."),
            &SegmentIr::plain("O trem vai de Zurique para o Munique."),
            None,
            None,
            &cfg_pt,
        );
        assert!(
            pt_dir_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch)
        );

        let ja_entity_swap = check_segment_qa(
            &SegmentIr::plain("The train goes from Geneva to Zurich."),
            &SegmentIr::plain("電車はチューリッヒからジュネーブへ行きます。"),
            None,
            None,
            &cfg_ja,
        );
        assert!(
            ja_entity_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ja_entity_swap.warnings
        );

        let ja_entity_ok = check_segment_qa(
            &SegmentIr::plain("The train goes from Geneva to Zurich."),
            &SegmentIr::plain("電車はジュネーブからチューリッヒへ行きます。"),
            None,
            None,
            &cfg_ja,
        );
        assert!(
            ja_entity_ok.warnings.is_empty(),
            "{:?}",
            ja_entity_ok.warnings
        );

        // Full multi-paragraph synthetic DocMT clean control: zero false alarms
        let doc_en = "Quarterly Operations Review.\n\n\
            The morning shuttle departs Geneva at 08:30 AM and arrives in Zurich at 11:15 AM.\n\n\
            On Monday Mara transferred 450 euros to Nora for equipment upgrades, while the Berlin team kept 320 euros in reserve.\n\n\
            Originally planned for June 4, the inspection moved from June 4 to June 12 instead of May 29.";
        let doc_pt = "Revisão Trimestral de Operações.\n\n\
            O transporte matinal parte de Genebra às 08:30 e chega em Zurique às 11:15.\n\n\
            Na segunda-feira, Mara transferiu 450 euros para Nora para melhorias de equipamentos, enquanto a equipe de Berlim manteve 320 euros em reserva.\n\n\
            Originalmente prevista para 4 de junho, a inspeção foi transferida de 4 de junho para 12 de junho em vez de 29 de maio.";
        let doc_res = check_segment_qa(
            &SegmentIr::plain(doc_en),
            &SegmentIr::plain(doc_pt),
            None,
            None,
            &cfg_pt,
        );
        assert!(doc_res.warnings.is_empty(), "{:?}", doc_res.warnings);

        // General multilingual schedule event-to-clock swaps across non-opposite events
        let ev_swap_de = check_segment_qa(
            &SegmentIr::plain("Breakfast is served at 07:30 and the tour starts at 10:00."),
            &SegmentIr::plain(
                "Das Frühstück wird um 10:00 Uhr serviert und die Führung beginnt um 07:30 Uhr.",
            ),
            None,
            None,
            &cfg_de,
        );
        assert!(
            ev_swap_de
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ev_swap_de.warnings
        );

        let ev_ok_es = check_segment_qa(
            &SegmentIr::plain("Breakfast is served at 07:30 and lunch starts at 12:30."),
            &SegmentIr::plain(
                "El almuerzo empieza a las 12:30 y el desayuno se sirve a las 07:30.",
            ),
            None,
            None,
            &QaConfig::new("en", "es"),
        );
        assert!(ev_ok_es.warnings.is_empty(), "{:?}", ev_ok_es.warnings);
    }
}
