//! Cross-lingual propositional argument, quantity, contrastive-scope, and
//! temporal-phase binding checks without external models or dictionaries.
//! Designed to abstain cleanly under syntactic ambiguity, passive voice,
//! symmetric predicates, or tied transliteration candidates.

use std::collections::BTreeSet;

use unicode_segmentation::UnicodeSegmentation;

use crate::glossary::primary_lang;
use crate::ir::Locator;
use crate::qa::numbers_in_prose;
use crate::receipt::{Severity, Warning, WarningCode};
use crate::semantic_frame::{
    compare_entity_temporal_order, compare_temporal_frames, extract_clock_tokens_in_lang,
    extract_month_day_tokens, extract_month_tokens, extract_schedule_event_tokens,
    extract_weekday_tokens, fold_ascii_latin, preceding_word_lower, preceding_word_skippable,
    split_clauses_with_coordinators, split_temporal_clauses,
};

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
    let src_triples: Vec<(usize, usize, usize)> = shared_src_spans
        .iter()
        .map(|s| (s.entity_idx, s.start, s.end))
        .collect();
    let tgt_triples: Vec<(usize, usize, usize)> = shared_tgt_spans
        .iter()
        .map(|s| (s.entity_idx, s.start, s.end))
        .collect();
    if let Some(msg) = compare_entity_temporal_order(
        (src_plain, src_lang, &src_triples),
        (tgt_plain, tgt_lang, &tgt_triples),
    ) {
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
        "dall'",
        "dall\u{2019}",
        "dell'",
        "dell\u{2019}",
        "nell'",
        "nell\u{2019}",
        "sull'",
        "sull\u{2019}",
        "coll'",
        "coll\u{2019}",
        "Dall'",
        "Dall\u{2019}",
        "Dell'",
        "Dell\u{2019}",
        "Nell'",
        "Nell\u{2019}",
        "Sull'",
        "Sull\u{2019}",
        "all'",
        "all\u{2019}",
        "All'",
        "All\u{2019}",
        "qu'",
        "qu\u{2019}",
        "Qu'",
        "Qu\u{2019}",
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

fn fold_umlaut_digraph_latin(raw: &str) -> String {
    let mut expanded = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            'ä' | 'Ä' => expanded.push_str("ae"),
            'ö' | 'Ö' => expanded.push_str("oe"),
            'ü' | 'Ü' => expanded.push_str("ue"),
            _ => expanded.push(ch),
        }
    }
    fold_ascii_latin(&expanded)
}

fn latin_entity_words_match(candidate: &str, entity: &str) -> bool {
    let fa = fold_ascii_latin(candidate);
    let fb = fold_ascii_latin(entity);
    if fa == fb {
        return true;
    }
    let ua = fold_umlaut_digraph_latin(candidate);
    let ub = fold_umlaut_digraph_latin(entity);
    if ua == ub {
        return true;
    }
    fb.len() >= 4
        && ((fa.len() >= fb.len() && fa.starts_with(&fb))
            || (ua.len() >= ub.len() && ua.starts_with(&ub)))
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
    let latin_matched: BTreeSet<usize> = spans.iter().map(|s| s.entity_idx).collect();
    let mut matched_count = latin_matched.clone();

    if latin_matched.len() < entities.len() {
        let entity_clusters: Vec<Option<&'static str>> =
            entities.iter().map(|e| exonym_cluster(e)).collect();
        for (offset, raw_word) in text.unicode_word_indices() {
            let stripped = strip_elision_prefix(raw_word)
                .trim_end_matches("'s")
                .trim_end_matches("’s");
            let delta = raw_word.len().saturating_sub(stripped.len());
            let folded = fold_ascii_latin(stripped);
            let umlaut_folded = fold_umlaut_digraph_latin(stripped);
            let cluster = exonym_cluster(stripped);
            for idx in 0..entities.len() {
                if latin_matched.contains(&idx) {
                    continue;
                }
                let exact_folded = folded == fold_ascii_latin(&entities[idx])
                    || umlaut_folded == fold_umlaut_digraph_latin(&entities[idx]);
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
        for kanji_form in [
            "日本",
            "東京",
            "大阪",
            "京都",
            "横浜",
            "名古屋",
            "神戸",
            "福岡",
            "札幌",
            "仙台",
            "広島",
            "奈良",
            "沖縄",
            "北京",
            "上海",
            "香港",
            "中国",
            "韓国",
            "台湾",
            "台北",
            "米国",
            "英国",
            "欧州",
            "アジア",
        ] {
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
    let src_keys: Vec<(usize, String, String)> = entities
        .iter()
        .enumerate()
        .filter(|(i, _)| !already_matched.contains(i))
        .map(|(i, name)| {
            (
                i,
                latin_phonetic_skeleton(name),
                latin_consonant_skeleton(name),
            )
        })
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
    let mut matched_kat = BTreeSet::new();

    let mut out = Vec::new();
    let mut kat_decoded: Vec<(usize, usize, usize, String, String)> = Vec::new();
    for (ki, &(start, end)) in kat_spans.iter().enumerate() {
        let raw_kat = &text[start..end];
        if raw_kat.chars().count() < 2 {
            continue;
        }
        if let Some(kc) = exonym_cluster(raw_kat)
            && let Some(idx) = (0..entities.len())
                .find(|&i| !matched_entities.contains(&i) && entity_clusters[i] == Some(kc))
        {
            matched_entities.insert(idx);
            matched_kat.insert(ki);
            out.push(EntitySpan {
                entity_idx: idx,
                start,
                end,
            });
            continue;
        }
        let kat_rom = katakana_to_phonetic(raw_kat);
        let kat_key = latin_phonetic_skeleton(&kat_rom);
        let kat_cons = latin_consonant_skeleton(&kat_rom);
        if kat_key.is_empty() {
            continue;
        }
        let mut best: Option<(usize, usize)> = None;
        let mut second_dist = usize::MAX;
        for (entity_idx, src_key, _) in &src_keys {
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
            matched_kat.insert(ki);
            out.push(EntitySpan {
                entity_idx,
                start,
                end,
            });
        } else {
            kat_decoded.push((ki, start, end, kat_key, kat_cons));
        }
    }

    // Pass 2: consonant-skeleton fallback for common English/German names and cities whose vowels shift
    // under katakana transliteration (`Peter`/`ピーター`, `Paul`/`ポール`, `Claire`/`クレア`, `Graz`/`グラーツ`).
    for (ki, start, end, _, kat_cons) in kat_decoded {
        if matched_kat.contains(&ki) || kat_cons.chars().count() < 2 {
            continue;
        }
        let mut best: Option<(usize, usize)> = None;
        let mut second_dist = usize::MAX;
        for (entity_idx, _, src_cons) in &src_keys {
            if matched_entities.contains(entity_idx) || src_cons.chars().count() < 2 {
                continue;
            }
            let d = levenshtein(&kat_cons, src_cons);
            let min_len = kat_cons.chars().count().min(src_cons.chars().count());
            let limit = if min_len >= 3 { 1 } else { 0 };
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
            matched_kat.insert(ki);
            out.push(EntitySpan {
                entity_idx,
                start,
                end,
            });
        }
    }
    out
}

fn latin_consonant_skeleton(raw: &str) -> String {
    let lower = raw
        .to_lowercase()
        .replace("ph", "f")
        .replace("qu", "k")
        .replace("th", "t")
        .replace("ck", "k")
        .replace("ts", "z")
        .replace("tz", "z")
        .replace('x', "ks");
    let trimmed = if lower.len() >= 4 && lower.ends_with('e') && !lower.ends_with("ee") {
        &lower[..lower.len() - 1]
    } else {
        &lower
    };
    let mut out = String::with_capacity(trimmed.len());
    let chars: Vec<char> = trimmed.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphabetic() {
            continue;
        }
        if matches!(ch, 'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'h' | 'w') {
            if i == 0 && ch == 'y' {
                out.push('y');
            }
            continue;
        }
        let mapped = match ch {
            'l' => 'r',
            'v' => 'b',
            'j' => 'y',
            'g' => {
                if chars.get(i + 1).is_some_and(|n| matches!(n, 'e' | 'i')) {
                    'y'
                } else {
                    'g'
                }
            }
            'c' => {
                if chars.get(i + 1).is_some_and(|n| matches!(n, 'e' | 'i')) {
                    's'
                } else {
                    'k'
                }
            }
            other => other,
        };
        if !out.ends_with(mapped) {
            out.push(mapped);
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
    let lower = raw
        .to_lowercase()
        .replace("ph", "f")
        .replace("qu", "k")
        .replace("th", "t")
        .replace("ck", "k")
        .replace("ts", "z")
        .replace("tz", "z")
        .replace('x', "ks");
    let lower = if lower.len() >= 4 && lower.ends_with('e') && !lower.ends_with("ee") {
        &lower[..lower.len() - 1]
    } else {
        &lower
    };
    let mut out = String::with_capacity(lower.len());
    let chars: Vec<char> = lower.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphabetic() {
            continue;
        }
        if ch == 'h' && i > 0 && (i + 1 == chars.len() || !chars[i + 1].is_ascii_alphabetic()) {
            continue;
        }
        let mapped = match ch {
            'l' => 'r',
            'v' => 'b',
            'j' => 'y',
            'g' => {
                if chars.get(i + 1).is_some_and(|n| matches!(n, 'e' | 'i')) {
                    'y'
                } else {
                    'g'
                }
            }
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
    // Trim Japanese epenthetic trailing '-u' after a consonant (e.g. トマス -> tomasu -> tomas)
    // and fold English/German trailing `-er/-or/-ar` to `-a` (`Peter` -> `peta` <-> `ピーター` `pita`).
    if out.ends_with('u')
        && out.len() >= 4
        && out
            .as_bytes()
            .get(out.len() - 2)
            .is_some_and(|b| !matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'))
    {
        out.pop();
    }
    if out.len() >= 4
        && (out.ends_with("er") || out.ends_with("or") || out.ends_with("ar"))
        && out
            .as_bytes()
            .get(out.len() - 3)
            .is_some_and(|b| !matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'))
    {
        out.truncate(out.len() - 2);
        out.push('a');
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
        ('ス', 'ィ') => "si",
        ('ズ', 'ィ') => "zi",
        ('ツ', 'ァ') => "tsa",
        ('ツ', 'ィ') => "tsi",
        ('ツ', 'ェ') => "tse",
        ('ツ', 'ォ') => "tso",
        ('テ', 'ェ') => "te",
        ('デ', 'ェ') => "de",
        ('フ', 'ュ') => "fyu",
        ('ヴ', 'ュ') => "byu",
        ('ク', 'ァ') => "kwa",
        ('ク', 'ィ') => "kwi",
        ('ク', 'ェ') => "kwe",
        ('ク', 'ォ') => "kwo",
        ('グ', 'ァ') => "gwa",
        ('イ', 'ェ') => "ye",
        ('ウ', 'ァ') => "wa",
        ('キ', 'ェ') => "kye",
        ('ニ', 'ェ') => "nye",
        ('ヒ', 'ェ') => "hye",
        ('ビ', 'ェ') => "bye",
        ('ピ', 'ェ') => "pye",
        ('リ', 'ェ') => "rye",
        ('テ', 'ャ') => "tya",
        ('テ', 'ョ') => "tyo",
        ('デ', 'ャ') => "dya",
        ('デ', 'ョ') => "dyo",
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
    split_clauses_with_coordinators(text, lang)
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
    let toks = extract_clock_tokens_in_lang(clause, Some(lang));
    if toks.len() == 2
        && toks[0].key != toks[1].key
        && clause.is_char_boundary(toks[0].end)
        && clause.is_char_boundary(toks[1].start)
        && has_range_connector(&clause[toks[0].end..toks[1].start], lang)
    {
        return Some(vec![format!("{}..{}", toks[0].key, toks[1].key)]);
    }
    let mut keys: Vec<String> = toks.into_iter().map(|t| t.key).collect();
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

fn has_range_connector(between: &str, lang: &str) -> bool {
    let b = between.trim().to_lowercase();
    if matches!(b.as_str(), "-" | "–" | "—" | "->" | "〜" | "～") {
        return true;
    }
    if lang == "ja" {
        return b.contains("から") || b.contains('〜') || b.contains('～');
    }
    if between.contains([',', ';']) {
        return false;
    }
    b.unicode_words().any(|w| {
        matches!(
            w,
            "to" | "bis"
                | "until"
                | "till"
                | "through"
                | "thru"
                | "à"
                | "au"
                | "a"
                | "al"
                | "ao"
                | "até"
                | "hasta"
                | "tot"
                | "and"
                | "und"
                | "et"
                | "y"
                | "e"
                | "en"
        )
    })
}

fn collapse_two_token_range(
    clause: &str,
    lang: &str,
    keys: Vec<(String, usize, usize)>,
) -> Vec<String> {
    if keys.len() == 2
        && keys[0].0 != keys[1].0
        && clause.is_char_boundary(keys[0].2)
        && clause.is_char_boundary(keys[1].1)
        && has_range_connector(&clause[keys[0].2..keys[1].1], lang)
    {
        return vec![format!("{}..{}", keys[0].0, keys[1].0)];
    }
    keys.into_iter().map(|(k, _, _)| k).collect()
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
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        extract_clock_keys,
    ) {
        return Some(
            "Check time bindings across clauses: a clock time appears attached to a different person, event, or place."
                .into(),
        );
    }
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, l| {
            let pairs = extract_weekday_tokens(c)
                .into_iter()
                .map(|t| (t.key, t.start, t.end))
                .collect();
            Some(collapse_two_token_range(c, l, pairs))
        },
    ) {
        return Some(
            "Check schedule bindings across clauses: a weekday appears attached to a different entity or place."
                .into(),
        );
    }
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, l| {
            let pairs = extract_month_tokens(c)
                .into_iter()
                .map(|t| (t.key, t.start, t.end))
                .collect();
            Some(collapse_two_token_range(c, l, pairs))
        },
    ) {
        return Some(
            "Check schedule bindings across clauses: a month appears attached to a different entity or place."
                .into(),
        );
    }
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, l| {
            let pairs = extract_month_day_tokens(c, l)
                .into_iter()
                .map(|t| (t.key, t.start, t.end))
                .collect();
            Some(collapse_two_token_range(c, l, pairs))
        },
    ) {
        return Some(
            "Check schedule bindings across clauses: a date appears attached to a different entity or place."
                .into(),
        );
    }
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, l| {
            Some(
                crate::semantic_frame::extract_time_of_day_tokens(c, l)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    ) {
        return Some(
            "Check schedule bindings across clauses: a time of day appears attached to a different entity or place."
                .into(),
        );
    }
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, l| {
            Some(
                crate::semantic_frame::extract_relative_day_tokens(c, l)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    ) {
        return Some(
            "Check schedule bindings across clauses: a relative day appears attached to a different entity or place."
                .into(),
        );
    }
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, l| extract_entity_keys_in_clause(c, entities, l),
        |c, l| {
            Some(
                crate::semantic_frame::extract_duration_tokens(c, l)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    ) {
        return Some(
            "Check schedule bindings across clauses: a duration appears attached to a different entity or place."
                .into(),
        );
    }
    None
}

fn extract_schedule_event_keys(clause: &str, lang: &str) -> Option<Vec<String>> {
    Some(
        extract_schedule_event_tokens(clause, lang)
            .into_iter()
            .map(|t| t.key)
            .collect(),
    )
}

fn check_clause_pair_bindings_with_locales<FA, FV>(
    src: (&str, &str, &str),
    tgt: (&str, &str, &str),
    extract_anchor: FA,
    extract_value: FV,
) -> bool
where
    FA: Fn(&str, &str, &str) -> Option<Vec<String>>,
    FV: Fn(&str, &str, &str) -> Option<Vec<String>>,
{
    let (src_plain, src_lang, src_locale) = src;
    let (tgt_plain, tgt_lang, tgt_locale) = tgt;
    let Some(sp) = collect_clause_pairs_with_splitter(
        src_plain,
        src_lang,
        true,
        |c, l| extract_anchor(c, l, src_locale),
        |c, l| extract_value(c, l, src_locale),
    ) else {
        return false;
    };
    let Some(tp) = collect_clause_pairs_with_splitter(
        tgt_plain,
        tgt_lang,
        true,
        |c, l| extract_anchor(c, l, tgt_locale),
        |c, l| extract_value(c, l, tgt_locale),
    ) else {
        return false;
    };
    let sa: BTreeSet<&str> = sp.iter().map(|p| p.0.as_str()).collect();
    let ta: BTreeSet<&str> = tp.iter().map(|p| p.0.as_str()).collect();
    let sv: BTreeSet<&str> = sp.iter().map(|p| p.1.as_str()).collect();
    let tv: BTreeSet<&str> = tp.iter().map(|p| p.1.as_str()).collect();
    sp.len() == tp.len() && sa == ta && sv == tv && sp != tp
}

fn extract_non_clock_amount_keys_without_dates(
    clause: &str,
    lang: &str,
    locale: &str,
) -> Option<Vec<String>> {
    let date_toks = extract_month_day_tokens(clause, lang);
    if date_toks.is_empty() {
        return extract_non_clock_amount_keys(clause, locale);
    }
    let mut masked = clause.to_string();
    for t in date_toks.iter().rev() {
        if masked.is_char_boundary(t.start) && masked.is_char_boundary(t.end) {
            let replacement = " ".repeat(t.end - t.start);
            masked.replace_range(t.start..t.end, &replacement);
        }
    }
    extract_non_clock_amount_keys(&masked, locale)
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
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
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
    if check_clause_pair_bindings_with_splitter(
        src_plain,
        tgt_plain,
        src_lang,
        tgt_lang,
        true,
        |c, _| Some(extract_month_tokens(c).into_iter().map(|t| t.key).collect()),
        extract_clock_keys,
    ) {
        return Some(
            "Check schedule bindings: clock times swapped across months between source and translation."
                .into(),
        );
    }
    let weekday_amt_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, _| {
            Some(
                extract_weekday_tokens(c)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
        |c, _, loc| extract_non_clock_amount_keys(c, loc),
    );
    if weekday_amt_swap {
        return Some("Check numeric bindings across weekdays: values swapped between days.".into());
    }
    let month_amt_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, _| Some(extract_month_tokens(c).into_iter().map(|t| t.key).collect()),
        |c, _, loc| extract_non_clock_amount_keys(c, loc),
    );
    if month_amt_swap {
        return Some("Check numeric bindings across months: values swapped between months.".into());
    }
    let date_amt_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, l, _| {
            Some(
                extract_month_day_tokens(c, l)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
        extract_non_clock_amount_keys_without_dates,
    );
    if date_amt_swap {
        return Some("Check numeric bindings across dates: values swapped between dates.".into());
    }
    let num_clock_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, loc| extract_non_clock_amount_keys(c, loc),
        |c, lang, _| extract_clock_keys(c, lang),
    );
    if num_clock_swap {
        return Some(
            "Check schedule bindings: clock times swapped across numbered items between source and translation."
                .into(),
        );
    }
    let code_clock_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, _| Some(extract_label_code_keys(c)),
        |c, lang, _| extract_clock_keys(c, lang),
    );
    if code_clock_swap {
        return Some(
            "Check schedule bindings: clock times swapped across labeled gates/zones between source and translation."
                .into(),
        );
    }
    let code_weekday_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, _| Some(extract_label_code_keys(c)),
        |c, _, _| {
            Some(
                extract_weekday_tokens(c)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    );
    if code_weekday_swap {
        return Some(
            "Check schedule bindings: weekdays swapped across labeled gates/zones between source and translation."
                .into(),
        );
    }
    let code_date_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, _| Some(extract_label_code_keys(c)),
        |c, l, _| {
            Some(
                extract_month_day_tokens(c, l)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    );
    if code_date_swap {
        return Some(
            "Check schedule bindings: dates swapped across labeled gates/zones between source and translation."
                .into(),
        );
    }
    let code_month_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, _| Some(extract_label_code_keys(c)),
        |c, _, _| Some(extract_month_tokens(c).into_iter().map(|t| t.key).collect()),
    );
    if code_month_swap {
        return Some(
            "Check schedule bindings: months swapped across labeled gates/zones between source and translation."
                .into(),
        );
    }
    let code_dur_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, _| Some(extract_label_code_keys(c)),
        |c, l, _| {
            Some(
                crate::semantic_frame::extract_duration_tokens(c, l)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    );
    if code_dur_swap {
        return Some(
            "Check schedule bindings: durations swapped across labeled gates/zones between source and translation."
                .into(),
        );
    }
    let num_dur_swap = check_clause_pair_bindings_with_locales(
        (src_plain, src_lang, src_locale),
        (tgt_plain, tgt_lang, tgt_locale),
        |c, _, loc| extract_non_clock_amount_keys(c, loc),
        |c, l, _| {
            Some(
                crate::semantic_frame::extract_duration_tokens(c, l)
                    .into_iter()
                    .map(|t| t.key)
                    .collect(),
            )
        },
    );
    if num_dur_swap {
        return Some(
            "Check schedule bindings: durations swapped across numbered items between source and translation."
                .into(),
        );
    }
    None
}

fn extract_label_code_keys(clause: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let words: Vec<(usize, &str)> = clause.unicode_word_indices().collect();
    for (idx, &(off, w)) in words.iter().enumerate() {
        let b = w.as_bytes();
        // Match alphanumeric codes like `A1`, `B2`, `T1`, `C12` or single uppercase code letters (`Gate A`, `Terminal B`).
        let is_alnum_code = (2..=4).contains(&b.len())
            && b[0].is_ascii_uppercase()
            && b[1..].iter().all(u8::is_ascii_digit);
        let is_single_code = b.len() == 1
            && b[0].is_ascii_uppercase()
            && !matches!(b[0], b'I' | b'O')
            && (b[0] != b'A'
                || (idx > 0
                    && clause[..off]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c == ' ' || !c.is_ascii())));
        if is_alnum_code || is_single_code {
            keys.push(format!("code:{w}"));
        } else if !w.is_ascii()
            && let Some(last_ch) = w.chars().next_back()
            && last_ch.is_ascii_uppercase()
            && !matches!(last_ch, 'I' | 'O')
        {
            keys.push(format!("code:{last_ch}"));
        }
    }
    keys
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

fn strip_ja_entity_suffix(tail: &str) -> &str {
    tail.strip_prefix("さん")
        .or_else(|| tail.strip_prefix("様"))
        .or_else(|| tail.strip_prefix("氏"))
        .unwrap_or(tail)
}

fn strip_ja_entity_particle(tail: &str) -> &str {
    for p in [
        "から", "まで", "より", "で", "に", "へ", "と", "を", "が", "は", "も",
    ] {
        if let Some(rest) = tail.strip_prefix(p) {
            return rest;
        }
    }
    tail
}

fn find_replaced_entity(text: &str, spans: &[EntitySpan], lang: &str) -> Option<usize> {
    if lang == "ja" {
        let mut found = None;
        for span in spans {
            let trimmed = strip_ja_entity_suffix(&text[span.end..]);
            let after_p = strip_ja_entity_particle(trimmed);
            if trimmed.starts_with("の代わりに")
                || after_p.starts_with("ではなく")
                || after_p.starts_with("じゃなく")
            {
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
                    let trimmed = strip_ja_entity_suffix(tail);
                    if trimmed.starts_with("から") || trimmed.starts_with("より") {
                        if origin.replace(span.entity_idx).is_some() {
                            return None;
                        }
                    } else if trimmed.starts_with("へ")
                        || trimmed.starts_with("まで")
                        || trimmed.starts_with("に")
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
            let trimmed_tail = strip_ja_entity_suffix(&text[span.end..]);
            let after_particle = strip_ja_entity_particle(trimmed_tail);
            let is_neg = trimmed_tail.starts_with("ではなく")
                || trimmed_tail.starts_with("ではない")
                || trimmed_tail.starts_with("ではありません")
                || trimmed_tail.starts_with("じゃなくて")
                || trimmed_tail.starts_with("じゃなく")
                || trimmed_tail.starts_with("じゃない")
                || trimmed_tail.starts_with("でなく")
                || after_particle.starts_with("ではなく")
                || after_particle.starts_with("ではない")
                || after_particle.starts_with("ではありません")
                || after_particle.starts_with("じゃなくて")
                || after_particle.starts_with("じゃなく")
                || after_particle.starts_with("じゃない")
                || after_particle.starts_with("でなく");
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
        | "イギリス"
        | "英国" => Some("country:uk"),
        "usa" | "america" | "amerika" | "米国" | "アメリカ" => Some("country:us"),
        "korea" | "sudkorea" | "coree" | "corea" | "coreia" | "zuid-korea" | "韓国" => {
            Some("country:kr")
        }
        "taiwan" | "台湾" => Some("region:tw"),
        "hong kong" | "hongkong" | "香港" => Some("city:hk"),
        "china" | "chine" | "cina" | "中国" => Some("country:cn"),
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
        "denmark" | "danemark" | "dinamarca" | "danimarca" | "denemarken" | "daenemark"
        | "デンマーク" => Some("country:dk"),
        "finland" | "finnland" | "finlande" | "finlandia" | "フィンランド" => {
            Some("country:fi")
        }
        "russia" | "russland" | "russie" | "rusia" | "ロシア" => Some("country:ru"),
        "romania" | "rumanien" | "roumanie" | "rumania" | "romenia" | "roemenie" | "ルーマニア" => {
            Some("country:ro")
        }
        "brazil" | "brasilien" | "bresil" | "brasil" | "ブラジル" => Some("country:br"),
        "scotland"
        | "schottland"
        | "ecosse"
        | "escocia"
        | "scozia"
        | "schotland"
        | "スコットランド" => Some("region:scotland"),
        "europe" | "europa" | "ヨーロッパ" | "欧州" => Some("region:europe"),
        "asia" | "asien" | "asie" | "アジア" => Some("region:asia"),
        "africa" | "afrika" | "afrique" | "アフリカ" => Some("region:africa"),
        "canada" | "kanada" | "カナダ" => Some("country:ca"),
        "india" | "indien" | "inde" | "インド" => Some("country:in"),
        "egypt" | "agypten" | "aegypten" | "egypte" | "egipto" | "egitto" | "egito"
        | "エジプト" => Some("country:eg"),
        "turkey" | "turkei" | "tuerkei" | "turquie" | "turquia" | "turchia" | "turkije"
        | "トルコ" => Some("country:tr"),
        "berlin" | "berlim" | "berlino" | "ベルリン" => Some("city:berlin"),
        "paris" | "parigi" | "parijs" | "パリ" => Some("city:paris"),
        "madrid" | "madri" | "マドリード" | "マドリッド" => Some("city:madrid"),
        "london" | "londres" | "londra" | "londen" | "ロンドン" => Some("city:london"),
        "munich" | "munchen" | "muenchen" | "monaco" | "munique" | "ミュンヘン" => {
            Some("city:munich")
        }
        "vienna" | "wien" | "vienne" | "viena" | "wenen" | "ウィーン" => Some("city:vienna"),
        "rome" | "rom" | "roma" | "ローマ" => Some("city:rome"),
        "milan" | "mailand" | "milano" | "milao" | "milaan" | "ミラノ" => Some("city:milan"),
        "venice" | "venedig" | "venise" | "venecia" | "venezia" | "veneza" | "venetie"
        | "ベネチア" | "ヴェネツィア" => Some("city:venice"),
        "cologne" | "koln" | "koeln" | "colonia" | "keulen" | "ケルン" => Some("city:cologne"),
        "nuremberg" | "nurnberg" | "nuernberg" | "norimberga" | "nuremberga" | "ニュルンベルク" => {
            Some("city:nuremberg")
        }
        "geneva" | "genf" | "geneve" | "ginebra" | "ginevra" | "genebra" | "ジュネーブ"
        | "ジュネーヴ" => Some("city:geneva"),
        "zurich" | "zuerich" | "zurigo" | "zurique" | "チューリッヒ" => Some("city:zurich"),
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
        "nice" | "nizza" | "niza" | "ニース" => Some("city:nice"),
        "bonn" | "ボン" => Some("city:bonn"),
        "oslo" | "オスロ" => Some("city:oslo"),
        "porto" | "oporto" | "ポルト" => Some("city:porto"),
        "graz" | "グラーツ" => Some("city:graz"),
        "linz" | "リンツ" => Some("city:linz"),
        "mainz" | "maguncia" | "magonza" | "mayence" | "マインツ" => Some("city:mainz"),
        "utrecht" | "ユトレヒト" => Some("city:utrecht"),
        "leipzig" | "lipsia" | "ライプツィヒ" => Some("city:leipzig"),
        "bruges" | "brugge" | "bruegge" | "brujas" | "bruggia" | "ブルージュ" => {
            Some("city:bruges")
        }
        "barcelona" | "barcelone" | "barcellona" | "バルセロナ" => Some("city:barcelona"),
        "valencia" | "valence" | "valenza" | "バレンシア" => Some("city:valencia"),
        "krakow" | "krakau" | "cracovia" | "cracovie" | "クラクフ" => Some("city:krakow"),
        "verona" | "verone" | "ベローナ" | "ヴェローナ" => Some("city:verona"),
        "palermo" | "palerme" | "パレルモ" => Some("city:palermo"),
        "new york" | "nueva york" | "nova york" | "nova iorque" | "ニューヨーク" => {
            Some("city:newyork")
        }
        "san francisco" | "サンフランシスコ" => Some("city:sanfrancisco"),
        "chicago" | "シカゴ" => Some("city:chicago"),
        "boston" | "ボストン" => Some("city:boston"),
        "seattle" | "シアトル" => Some("city:seattle"),
        "toronto" | "トロント" => Some("city:toronto"),
        "vancouver" | "バンクーバー" => Some("city:vancouver"),
        "sydney" | "シドニー" => Some("city:sydney"),
        "melbourne" | "メルボルン" => Some("city:melbourne"),
        "yokohama" | "横浜" | "ヨコハマ" => Some("city:yokohama"),
        "nagoya" | "名古屋" | "ナゴヤ" => Some("city:nagoya"),
        "kobe" | "神戸" | "コウベ" => Some("city:kobe"),
        "fukuoka" | "福岡" | "フクオカ" => Some("city:fukuoka"),
        "sapporo" | "札幌" | "サッポロ" => Some("city:sapporo"),
        "sendai" | "仙台" | "センダイ" => Some("city:sendai"),
        "hiroshima" | "広島" | "ヒロシマ" => Some("city:hiroshima"),
        "nara" | "奈良" | "ナラ" => Some("city:nara"),
        "okinawa" | "沖縄" | "オキナワ" => Some("region:okinawa"),
        "taipei" | "台北" | "タイペイ" => Some("city:taipei"),
        "danube" | "donau" | "danubio" | "danubiu" | "ドナウ" => Some("geo:danube"),
        "rhine" | "rhein" | "rhin" | "reno" | "rijn" | "ライン" => Some("geo:rhine"),
        "alps" | "alpen" | "alpes" | "alpi" | "アルプス" => Some("geo:alps"),
        _ => None,
    }
}

fn is_non_entity_hyphenated_compound(lower: &str) -> bool {
    matches!(
        lower,
        "check-in"
            | "check-out"
            | "pick-up"
            | "drop-off"
            | "follow-up"
            | "kick-off"
            | "sign-in"
            | "sign-up"
            | "sign-out"
            | "log-in"
            | "log-out"
            | "e-mail"
            | "wi-fi"
            | "t-shirt"
            | "x-ray"
            | "on-site"
            | "off-site"
            | "end-to-end"
    )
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
            | "gennaio"
            | "febbraio"
            | "aprile"
            | "maggio"
            | "giugno"
            | "luglio"
            | "settembre"
            | "ottobre"
            | "janeiro"
            | "fevereiro"
            | "marco"
            | "maio"
            | "junho"
            | "julho"
            | "outubro"
            | "dezembro"
            | "januari"
            | "februari"
            | "maart"
            | "augustus"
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
            | "segunda"
            | "terca"
            | "quarta"
            | "quinta"
            | "sexta"
            | "feira"
            | "mr"
            | "mrs"
            | "ms"
            | "dr"
            | "prof"
            | "st"
            | "saint"
            | "sainte"
            | "sankt"
            | "sint"
            | "sao"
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
            | "european"
            | "american"
            | "asian"
            | "african"
            | "australian"
            | "canadian"
            | "brazilian"
            | "mexican"
            | "swiss"
            | "austrian"
            | "belgian"
            | "british"
            | "scottish"
            | "irish"
            | "welsh"
            | "polish"
            | "russian"
            | "indian"
            | "greek"
            | "turkish"
            | "swedish"
            | "norwegian"
            | "danish"
            | "finnish"
            | "hungarian"
            | "czech"
            | "europeo"
            | "europea"
            | "europaisch"
            | "europeen"
            | "europeenne"
            | "europeu"
            | "europees"
            | "gate"
            | "terminal"
            | "platform"
            | "track"
            | "room"
            | "hall"
            | "desk"
            | "counter"
            | "zone"
            | "floor"
            | "airport"
            | "station"
            | "email"
            | "wifi"
            | "in"
            | "out"
            | "up"
            | "off"
            | "on"
            | "at"
            | "by"
            | "to"
            | "of"
            | "for"
            | "and"
            | "or"
            | "the"
            | "van"
            | "von"
            | "de"
            | "di"
            | "da"
            | "do"
            | "du"
            | "la"
            | "le"
            | "el"
            | "il"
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
    if !match_target_entities(tgt_plain, &[entity.to_string()], tgt_lang).is_empty() {
        return true;
    }
    let cluster = exonym_cluster(entity);
    for (_, raw_word) in tgt_plain.unicode_word_indices() {
        let cleaned = strip_elision_prefix(raw_word)
            .trim_end_matches("'s")
            .trim_end_matches("’s");
        if latin_entity_words_match(cleaned, entity) {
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
            "横浜",
            "名古屋",
            "神戸",
            "福岡",
            "札幌",
            "仙台",
            "広島",
            "奈良",
            "沖縄",
            "北京",
            "上海",
            "香港",
            "中国",
            "韓国",
            "台湾",
            "台北",
            "米国",
            "英国",
            "欧州",
            "アジア",
            "ドイツ",
            "フランス",
            "イギリス",
            "イタリア",
            "スペイン",
            "スイス",
        ] {
            if tgt_plain.contains(kanji_form) && exonym_cluster(kanji_form) == Some(c) {
                return true;
            }
        }
    }
    false
}

fn enclosing_hyphen_compound(text: &str, start: usize, end: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    let has_left = start > 0 && bytes.get(start - 1) == Some(&b'-');
    let has_right = bytes.get(end) == Some(&b'-');
    if !has_left && !has_right {
        return None;
    }
    let mut s = start;
    while s > 0 {
        let prev = text[..s].chars().next_back()?;
        if prev == '-' || prev.is_alphabetic() {
            s -= prev.len_utf8();
        } else {
            break;
        }
    }
    let mut e = end;
    while e < text.len() {
        let next = text[e..].chars().next()?;
        if next == '-' || next.is_alphabetic() {
            e += next.len_utf8();
        } else {
            break;
        }
    }
    Some(&text[s..e])
}

fn target_has_joined_compound(tgt_plain: &str, compound: &str) -> bool {
    let joined_ascii = fold_ascii_latin(compound).replace('-', "");
    let joined_umlaut = fold_umlaut_digraph_latin(compound).replace('-', "");
    if joined_ascii.len() < 4 {
        return false;
    }
    tgt_plain.unicode_word_indices().any(|(_, raw)| {
        let cleaned = strip_elision_prefix(raw)
            .trim_end_matches("'s")
            .trim_end_matches("’s");
        let fa = fold_ascii_latin(cleaned);
        let ua = fold_umlaut_digraph_latin(cleaned);
        fa == joined_ascii || ua == joined_umlaut
    })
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
    if src_lang == "de"
        || !LATIN_LANGS.contains(&src_lang)
        || (!LATIN_LANGS.contains(&tgt_lang) && tgt_lang != "ja")
    {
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
        if let Some(compound) = enclosing_hyphen_compound(src_plain, offset, offset + word.len())
            && (is_non_entity_hyphenated_compound(&compound.to_lowercase())
                || target_has_joined_compound(tgt_plain, compound))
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
    let all_names: Vec<String> = all_entities.iter().map(|(e, _)| e.clone()).collect();
    let joint_matched: BTreeSet<usize> = match_target_entities(tgt_plain, &all_names, tgt_lang)
        .into_iter()
        .map(|s| s.entity_idx)
        .collect();
    let mut missing = Vec::new();
    for (idx, (entity, sent_start)) in all_entities.iter().enumerate() {
        // Sentence-initial words in non-German sources can be ordinary nouns, imperatives, or
        // adverbs, so only enforce mid-sentence proper-entity preservation here.
        if *sent_start
            || joint_matched.contains(&idx)
            || (tgt_lang != "ja" && target_has_entity_or_exonym(tgt_plain, tgt_lang, entity))
        {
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
    compare_temporal_frames(src_plain, tgt_plain, src_lang, tgt_lang)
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
        let parsed_clocks: Vec<String> = crate::semantic_frame::extract_clock_tokens(
            "9:30 AM 2 PM 08.30 Uhr 9 Uhr 45 à 9h 9時半 14時 9時間",
        )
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

        let num_clock_swap = check_segment_qa(
            &SegmentIr::plain("Gate 2 boards at 09:30 and Gate 5 boards at 14:00."),
            &SegmentIr::plain("Porte 2 embarque à 14:00 et Porte 5 embarque à 09:30."),
            None,
            None,
            &QaConfig::new("en", "fr"),
        );
        assert!(
            num_clock_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            num_clock_swap.warnings
        );

        let code_clock_swap = check_segment_qa(
            &SegmentIr::plain("Terminal A opens at 09:30 and Terminal B opens at 14:00."),
            &SegmentIr::plain("ターミナルAは14:00に開き、ターミナルBは09:30に開きます。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            code_clock_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            code_clock_swap.warnings
        );

        let ent_order_swap = check_segment_qa(
            &SegmentIr::plain("Mara arrived before Nora."),
            &SegmentIr::plain("Nora kam vor Mara an."),
            None,
            None,
            &QaConfig::new("en", "de"),
        );
        assert!(
            ent_order_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ent_order_swap.warnings
        );
        let ent_order_ok = check_segment_qa(
            &SegmentIr::plain("Mara arrived before Nora."),
            &SegmentIr::plain("Nora kam nach Mara an."),
            None,
            None,
            &QaConfig::new("en", "de"),
        );
        assert!(
            ent_order_ok.warnings.is_empty(),
            "{:?}",
            ent_order_ok.warnings
        );

        let ja_ent_fronted_ok = check_segment_qa(
            &SegmentIr::plain("Alpha arrives before Beta."),
            &SegmentIr::plain("Betaの前にAlphaが到着します。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_ent_fronted_ok.warnings.is_empty(),
            "{:?}",
            ja_ent_fronted_ok.warnings
        );
        let ja_ent_fronted_bad = check_segment_qa(
            &SegmentIr::plain("Alpha arrives before Beta."),
            &SegmentIr::plain("Alphaの前にBetaが到着します。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_ent_fronted_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ja_ent_fronted_bad.warnings
        );
        let ja_ent_topic_ok = check_segment_qa(
            &SegmentIr::plain("Alpha arrives before Beta."),
            &SegmentIr::plain("AlphaはBetaの前に到着します。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_ent_topic_ok.warnings.is_empty(),
            "{:?}",
            ja_ent_topic_ok.warnings
        );
        let ja_ent_topic_bad = check_segment_qa(
            &SegmentIr::plain("Alpha arrives before Beta."),
            &SegmentIr::plain("AlphaはBetaの後に到着します。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_ent_topic_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ja_ent_topic_bad.warnings
        );
    }

    #[test]
    fn multilingual_dates_labeled_slots_and_refined_entities_behave_cleanly() {
        let code_date_swap = check_segment_qa(
            &SegmentIr::plain("Gate A opens on May 4 and Gate B opens on May 9."),
            &SegmentIr::plain("Steig A öffnet am 9. Mai und Steig B öffnet am 4. Mai."),
            None,
            None,
            &QaConfig::new("en", "de"),
        );
        assert!(
            code_date_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            code_date_swap.warnings
        );

        let date_amt_swap = check_segment_qa(
            &SegmentIr::plain("Reserve 5 seats on May 4 and 12 seats on May 9."),
            &SegmentIr::plain("Réservez 12 places le 4 mai et 5 places le 9 mai."),
            None,
            None,
            &QaConfig::new("en", "fr"),
        );
        assert!(
            date_amt_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            date_amt_swap.warnings
        );

        let german_umlaut_ok = check_segment_qa(
            &SegmentIr::plain("Please contact Müller in Zürich about Check-In at Gate A."),
            &SegmentIr::plain(
                "Veuillez contacter Mueller à Zuerich pour l'enregistrement à la porte A.",
            ),
            None,
            None,
            &QaConfig::new("en", "fr"),
        );
        assert!(
            german_umlaut_ok.warnings.is_empty(),
            "{:?}",
            german_umlaut_ok.warnings
        );

        let joined_hyphen_ok = check_segment_qa(
            &SegmentIr::plain("Send the note to Jean-Luc before noon."),
            &SegmentIr::plain("Envie a nota para Jeanluc antes do meio-dia."),
            None,
            None,
            &QaConfig::new("en", "pt"),
        );
        assert!(
            joined_hyphen_ok.warnings.is_empty(),
            "{:?}",
            joined_hyphen_ok.warnings
        );

        let hyphen_sub_bad = check_segment_qa(
            &SegmentIr::plain("Send the note to Jean-Luc before noon."),
            &SegmentIr::plain("Envie a nota para Jean-Pierre antes do meio-dia."),
            None,
            None,
            &QaConfig::new("en", "pt"),
        );
        assert!(
            hyphen_sub_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            hyphen_sub_bad.warnings
        );

        let ja_entity_sub = check_segment_qa(
            &SegmentIr::plain("Mara will meet Nora in Lyon."),
            &SegmentIr::plain("マラさんはボンでノラさんに会います。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_entity_sub
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ja_entity_sub.warnings
        );

        let ja_entity_drop = check_segment_qa(
            &SegmentIr::plain("Mara will meet Nora in Lyon."),
            &SegmentIr::plain("マラさんはリヨンに行きます。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_entity_drop
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ja_entity_drop.warnings
        );

        let ja_entity_ok = check_segment_qa(
            &SegmentIr::plain("Mara will meet Nora in Lyon."),
            &SegmentIr::plain("マラさんはリヨンでノラさんに会います。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_entity_ok.warnings.is_empty(),
            "{:?}",
            ja_entity_ok.warnings
        );

        let ja_katakana_city_neg_swap = check_segment_qa(
            &SegmentIr::plain("Peter will meet Claire in Graz, not in Linz."),
            &SegmentIr::plain("ピーターさんはリンツではなくグラーツでクレアさんに会います。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_katakana_city_neg_swap.warnings.is_empty(),
            "{:?}",
            ja_katakana_city_neg_swap.warnings
        );
        let ja_katakana_city_neg_bad = check_segment_qa(
            &SegmentIr::plain("Peter will meet Claire in Graz, not in Linz."),
            &SegmentIr::plain("ピーターさんはグラーツではなくリンツでクレアさんに会います。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_katakana_city_neg_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ja_katakana_city_neg_bad.warnings
        );

        let ja_kanji_city_dir_bad = check_segment_qa(
            &SegmentIr::plain("The shipment travels from Osaka to Yokohama."),
            &SegmentIr::plain("荷物は横浜から大阪へ移動します。"),
            None,
            None,
            &QaConfig::new("en", "ja"),
        );
        assert!(
            ja_kanji_city_dir_bad
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            ja_kanji_city_dir_bad.warnings
        );

        let entity_range_swap = check_segment_qa(
            &SegmentIr::plain("Alice works from 09:00 to 12:00 and Bob works from 13:00 to 17:00."),
            &SegmentIr::plain(
                "Alice arbeitet von 13:00 bis 17:00 Uhr und Bob arbeitet von 09:00 bis 12:00 Uhr.",
            ),
            None,
            None,
            &QaConfig::new("en", "de"),
        );
        assert!(
            entity_range_swap
                .warnings
                .iter()
                .any(|w| w.code == WarningCode::BindingMismatch),
            "{:?}",
            entity_range_swap.warnings
        );
    }
}
