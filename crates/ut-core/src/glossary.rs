use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

use crate::ids::{ContentHash, sha256_str};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermStatus {
    Preferred,
    Admitted,
    Forbidden,
    DoNotTranslate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermMatchMode {
    Exact,
    CaseInsensitive,
    /// Supports memoQ-style `|` stem pipe (e.g., `Kont|o` matches `Konto`, `Konten`, `Kontos`).
    StemPipe,
    /// 4-layer pure-Rust morphological matcher (stem pipe -> Arabic/Unicode norm -> suffix/compound -> prefix+3-gram).
    Morphological,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermVariant {
    pub locale: String,
    pub text: String,
    pub status: TermStatus,
    pub match_mode: TermMatchMode,
    #[serde(default)]
    pub allow_suffix_inflection: bool,
    #[serde(default)]
    pub surface_aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryConcept {
    pub concept_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition: Option<String>,
    pub variants: Vec<TermVariant>,
}

impl GlossaryConcept {
    pub fn revision_hash(&self) -> ContentHash {
        let json = serde_json::to_string(self).unwrap_or_default();
        sha256_str(&json)
    }

    pub fn variants_for_locale<'a>(&'a self, locale: &str) -> Vec<&'a TermVariant> {
        let lang_prefix = primary_lang(locale);
        let has_exact_locale = self.variants.iter().any(|v| {
            v.status != TermStatus::DoNotTranslate && v.locale.eq_ignore_ascii_case(locale)
        });
        self.variants
            .iter()
            .filter(|v| {
                if v.status == TermStatus::DoNotTranslate {
                    return true;
                }
                if has_exact_locale {
                    v.locale.eq_ignore_ascii_case(locale)
                } else {
                    v.locale.eq_ignore_ascii_case(locale)
                        || primary_lang(&v.locale).eq_ignore_ascii_case(lang_prefix)
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Glossary {
    pub name: String,
    pub concepts: Vec<GlossaryConcept>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermMatchOutcome {
    ExactMatch(String),
    InflectedMatch(String),
    PossibleMissingTerm,
    ForbiddenTermHit(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchedConcept {
    pub concept_id: String,
    pub source_term: String,
    pub preferred_targets: Vec<String>,
    pub admitted_targets: Vec<String>,
    pub forbidden_targets: Vec<String>,
    pub is_dnt: bool,
}

impl Glossary {
    /// Rebind any CSV glossary variants loaded with `--from auto` to the resolved detected source locale.
    pub fn bind_auto_source_locale(&mut self, detected_src: &str) {
        for concept in &mut self.concepts {
            for v in &mut concept.variants {
                if v.locale.eq_ignore_ascii_case("auto") {
                    v.locale = detected_src.to_string();
                }
            }
        }
    }

    pub fn digest(&self) -> ContentHash {
        let json = serde_json::to_string(self).unwrap_or_default();
        sha256_str(&json)
    }

    /// Match only concepts actually present in `source_text` (per WMT25 Terminology: never bloat prompts with unmatched terms).
    pub fn match_source(
        &self,
        source_text: &str,
        src_locale: &str,
        tgt_locale: &str,
    ) -> Vec<MatchedConcept> {
        let mut matched = Vec::new();
        for concept in &self.concepts {
            let src_variants = concept.variants_for_locale(src_locale);
            let mut hit_source: Option<String> = None;
            let mut is_dnt = false;

            for sv in &src_variants {
                if sv.status == TermStatus::Forbidden {
                    continue;
                }
                if let Some(surface) = match_term_in_text(sv, source_text, src_locale) {
                    hit_source = Some(surface);
                    if sv.status == TermStatus::DoNotTranslate {
                        is_dnt = true;
                    }
                    break;
                }
            }

            if let Some(source_term) = hit_source {
                let tgt_variants = concept.variants_for_locale(tgt_locale);
                let mut preferred = Vec::new();
                let mut admitted = Vec::new();
                let mut forbidden = Vec::new();

                for tv in tgt_variants {
                    let clean = tv.text.replace('|', "");
                    match tv.status {
                        TermStatus::Preferred => preferred.push(clean),
                        TermStatus::Admitted => admitted.push(clean),
                        TermStatus::Forbidden => forbidden.push(clean),
                        TermStatus::DoNotTranslate => {
                            is_dnt = true;
                            preferred.push(clean);
                        }
                    }
                }
                if is_dnt && preferred.is_empty() {
                    preferred.push(source_term.clone());
                }

                matched.push(MatchedConcept {
                    concept_id: concept.concept_id.clone(),
                    source_term,
                    preferred_targets: preferred,
                    admitted_targets: admitted,
                    forbidden_targets: forbidden,
                    is_dnt,
                });
            }
        }
        matched
    }

    /// Verify target segment compliance for a matched concept using the 4-layer pure-Rust matcher.
    pub fn verify_target_concept(
        &self,
        concept_id: &str,
        target_text: &str,
        tgt_locale: &str,
    ) -> TermMatchOutcome {
        let Some(concept) = self.concepts.iter().find(|c| c.concept_id == concept_id) else {
            return TermMatchOutcome::PossibleMissingTerm;
        };
        let variants = concept.variants_for_locale(tgt_locale);

        // Forbidden terms take highest priority
        for v in variants
            .iter()
            .filter(|v| v.status == TermStatus::Forbidden)
        {
            if let Some(hit) = match_term_in_text(v, target_text, tgt_locale) {
                return TermMatchOutcome::ForbiddenTermHit(hit);
            }
        }

        // Exact preferred/DNT/admitted match first (word-boundary & Exact case-sensitivity aware!)
        for v in variants.iter().filter(|v| {
            matches!(
                v.status,
                TermStatus::Preferred | TermStatus::DoNotTranslate | TermStatus::Admitted
            )
        }) {
            let plain = v.text.replace('|', "");
            if plain.trim().is_empty() {
                continue;
            }
            let case_sensitive =
                v.match_mode == TermMatchMode::Exact || v.status == TermStatus::DoNotTranslate;
            if contains_word_or_cjk(target_text, &plain, case_sensitive) {
                return TermMatchOutcome::ExactMatch(plain);
            }
        }

        // Morphological / stem-pipe / alias match
        for v in variants.iter().filter(|v| {
            matches!(
                v.status,
                TermStatus::Preferred | TermStatus::DoNotTranslate | TermStatus::Admitted
            )
        }) {
            if let Some(hit) = match_term_in_text(v, target_text, tgt_locale) {
                return TermMatchOutcome::InflectedMatch(hit);
            }
        }

        TermMatchOutcome::PossibleMissingTerm
    }

    /// Parse simple CSV/TSV glossary (`source,target[,forbidden][,dnt][,domain]`).
    pub fn from_delimited(
        name: impl Into<String>,
        content: &str,
        src_locale: &str,
        tgt_locale: &str,
    ) -> Self {
        let content = content.strip_prefix('\u{FEFF}').unwrap_or(content);
        let first_data_line = content
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("");
        let delimiter = if first_data_line.contains('\t') {
            '\t'
        } else {
            ','
        };
        let mut concepts = Vec::new();
        let mut seen_first_row = false;
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols = parse_csv_line(line, delimiter);
            if !seen_first_row {
                seen_first_row = true;
                if cols
                    .first()
                    .map(|s| {
                        s.trim_start_matches('\u{FEFF}')
                            .eq_ignore_ascii_case("source")
                    })
                    .unwrap_or(false)
                {
                    continue;
                }
            }
            if cols.len() < 2 {
                continue;
            }
            let src = cols[0].trim();
            let tgt = cols[1].trim();
            if src.is_empty() {
                continue;
            }
            let forbidden = cols.get(2).map(|s| s.trim()).unwrap_or("");
            let is_dnt = cols
                .get(3)
                .map(|s| {
                    matches!(
                        s.trim().to_ascii_lowercase().as_str(),
                        "1" | "true" | "yes" | "dnt"
                    )
                })
                .unwrap_or(false);
            let domain = cols
                .get(4)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            let mut variants = Vec::new();
            if is_dnt {
                variants.push(TermVariant {
                    locale: src_locale.to_string(),
                    text: src.to_string(),
                    status: TermStatus::DoNotTranslate,
                    match_mode: TermMatchMode::Exact,
                    allow_suffix_inflection: false,
                    surface_aliases: Vec::new(),
                });
            } else {
                let src_mode = if src.contains('|') {
                    TermMatchMode::StemPipe
                } else {
                    TermMatchMode::Morphological
                };
                variants.push(TermVariant {
                    locale: src_locale.to_string(),
                    text: src.to_string(),
                    status: TermStatus::Preferred,
                    match_mode: src_mode,
                    allow_suffix_inflection: true,
                    surface_aliases: Vec::new(),
                });
                if !tgt.is_empty() {
                    let tgt_mode = if tgt.contains('|') {
                        TermMatchMode::StemPipe
                    } else {
                        TermMatchMode::Morphological
                    };
                    variants.push(TermVariant {
                        locale: tgt_locale.to_string(),
                        text: tgt.to_string(),
                        status: TermStatus::Preferred,
                        match_mode: tgt_mode,
                        allow_suffix_inflection: true,
                        surface_aliases: Vec::new(),
                    });
                }
                for f in forbidden
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    variants.push(TermVariant {
                        locale: tgt_locale.to_string(),
                        text: f.to_string(),
                        status: TermStatus::Forbidden,
                        match_mode: TermMatchMode::Morphological,
                        allow_suffix_inflection: true,
                        surface_aliases: Vec::new(),
                    });
                }
            }

            // Stable hash-based concept_id so inserting a CSV row never shifts downstream concept IDs!
            let stable_hash = sha256_str(&format!(
                "{}|{}",
                src.to_lowercase(),
                domain.as_deref().unwrap_or("")
            ));
            concepts.push(GlossaryConcept {
                concept_id: format!("c-{}", stable_hash.short()),
                domain,
                pos: None,
                definition: None,
                variants,
            });
        }

        Self {
            name: name.into(),
            concepts,
        }
    }

    /// Export concept-oriented glossary as TBX-Basic v3 (ISO 30042 DCA XML).
    pub fn to_tbx_basic(&self, default_lang: &str) -> String {
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str(&format!(
            "<tbx type=\"TBX-Basic\" style=\"dca\" xml:lang=\"{}\" xmlns=\"urn:iso:std:iso:30042:ed-2\">\n",
            xml_escape_attr(default_lang)
        ));
        out.push_str("  <tbxHeader><fileDesc><titleStmt><title>");
        out.push_str(&xml_escape_text(&self.name));
        out.push_str("</title></titleStmt></fileDesc></tbxHeader>\n  <text><body>\n");

        for concept in &self.concepts {
            out.push_str(&format!(
                "    <conceptEntry id=\"{}\">\n",
                xml_escape_attr(&concept.concept_id)
            ));
            if let Some(domain) = &concept.domain {
                out.push_str(&format!(
                    "      <descrip type=\"subjectField\">{}</descrip>\n",
                    xml_escape_text(domain)
                ));
            }
            // Group variants by locale
            let mut locales: BTreeSet<&str> = BTreeSet::new();
            for v in &concept.variants {
                locales.insert(v.locale.as_str());
            }
            for loc in locales {
                out.push_str(&format!(
                    "      <langSec xml:lang=\"{}\">\n",
                    xml_escape_attr(loc)
                ));
                for v in concept.variants.iter().filter(|v| v.locale == loc) {
                    let admin_status = match v.status {
                        TermStatus::Preferred => "preferredTerm-admn-sts",
                        TermStatus::Admitted => "admittedTerm-admn-sts",
                        TermStatus::Forbidden => "deprecatedTerm-admn-sts",
                        TermStatus::DoNotTranslate => "doNotTranslate-admn-sts",
                    };
                    out.push_str("        <termSec>\n");
                    out.push_str(&format!(
                        "          <term>{}</term>\n",
                        xml_escape_text(&v.text)
                    ));
                    out.push_str(&format!(
                        "          <termNote type=\"administrativeStatus\">{admin_status}</termNote>\n"
                    ));
                    out.push_str("        </termSec>\n");
                }
                out.push_str("      </langSec>\n");
            }
            out.push_str("    </conceptEntry>\n");
        }
        out.push_str("  </body></text>\n</tbx>\n");
        out
    }

    /// Parse TBX-Basic v3 (DCA `<conceptEntry>/<langSec>/<termSec>`) or TBX v2 (`<termEntry>/<langSet>/<tig>`).
    pub fn from_tbx(name: impl Into<String>, xml: &str) -> Self {
        let mut concepts = Vec::new();
        let entry_tags = [
            ("conceptEntry", "</conceptEntry>"),
            ("termEntry", "</termEntry>"),
        ];
        for (open_tag, close_tag) in entry_tags {
            let mut cursor = 0usize;
            while let Some(rel) = xml[cursor..].find(&format!("<{open_tag}")) {
                let start = cursor + rel;
                let Some(end_rel) = xml[start..].find(close_tag) else {
                    break;
                };
                let block = &xml[start..start + end_rel + close_tag.len()];
                cursor = start + end_rel + close_tag.len();

                let concept_id = extract_xml_attr(block, "id")
                    .unwrap_or_else(|| format!("c-{:04}", concepts.len() + 1));
                let domain = extract_tag_text(block, "descrip");

                let mut variants = Vec::new();
                for (lang_open, lang_close) in
                    [("langSec", "</langSec>"), ("langSet", "</langSet>")]
                {
                    let mut lcur = 0usize;
                    while let Some(lrel) = block[lcur..].find(&format!("<{lang_open}")) {
                        let ls = lcur + lrel;
                        let Some(le_rel) = block[ls..].find(lang_close) else {
                            break;
                        };
                        let lblock = &block[ls..ls + le_rel + lang_close.len()];
                        lcur = ls + le_rel + lang_close.len();
                        let locale = extract_xml_attr(lblock, "xml:lang")
                            .or_else(|| extract_xml_attr(lblock, "lang"))
                            .unwrap_or_else(|| "en".into());

                        for (term_open, term_close) in
                            [("termSec", "</termSec>"), ("tig", "</tig>")]
                        {
                            let mut tcur = 0usize;
                            while let Some(trel) = lblock[tcur..].find(&format!("<{term_open}")) {
                                let ts = tcur + trel;
                                let Some(te_rel) = lblock[ts..].find(term_close) else {
                                    break;
                                };
                                let tblock = &lblock[ts..ts + te_rel + term_close.len()];
                                tcur = ts + te_rel + term_close.len();
                                if let Some(raw_term) = extract_tag_text(tblock, "term") {
                                    let note = extract_admin_status_note(tblock)
                                        .or_else(|| extract_tag_text(tblock, "termNote"))
                                        .unwrap_or_default();
                                    let status = if note.contains("deprecated")
                                        || note.contains("forbidden")
                                    {
                                        TermStatus::Forbidden
                                    } else if note.contains("doNotTranslate") {
                                        TermStatus::DoNotTranslate
                                    } else if note.contains("admitted") {
                                        TermStatus::Admitted
                                    } else {
                                        TermStatus::Preferred
                                    };
                                    let match_mode = if status == TermStatus::DoNotTranslate {
                                        TermMatchMode::Exact
                                    } else if raw_term.contains('|') {
                                        TermMatchMode::StemPipe
                                    } else {
                                        TermMatchMode::Morphological
                                    };
                                    variants.push(TermVariant {
                                        locale: locale.clone(),
                                        text: raw_term,
                                        status,
                                        match_mode,
                                        allow_suffix_inflection: status
                                            != TermStatus::DoNotTranslate,
                                        surface_aliases: Vec::new(),
                                    });
                                }
                            }
                        }
                    }
                }
                if !variants.is_empty() {
                    concepts.push(GlossaryConcept {
                        concept_id,
                        domain,
                        pos: None,
                        definition: None,
                        variants,
                    });
                }
            }
        }
        Self {
            name: name.into(),
            concepts,
        }
    }

    /// Export glossary as OWASP-safe CSV (`source,target,forbidden,dnt,domain`).
    pub fn to_csv(&self, src_locale: &str, tgt_locale: &str) -> String {
        let mut out = String::from("source,target,forbidden,dnt,domain\n");
        for concept in &self.concepts {
            let src_vs = concept.variants_for_locale(src_locale);
            let tgt_vs = concept.variants_for_locale(tgt_locale);
            let is_dnt = src_vs
                .iter()
                .any(|v| v.status == TermStatus::DoNotTranslate);
            let src = src_vs
                .iter()
                .find(|v| matches!(v.status, TermStatus::Preferred | TermStatus::DoNotTranslate))
                .map(|v| v.text.as_str())
                .unwrap_or("");
            let tgt = tgt_vs
                .iter()
                .find(|v| v.status == TermStatus::Preferred)
                .map(|v| v.text.as_str())
                .unwrap_or(if is_dnt { src } else { "" });
            let forbidden: Vec<&str> = tgt_vs
                .iter()
                .filter(|v| v.status == TermStatus::Forbidden)
                .map(|v| v.text.as_str())
                .collect();
            let domain = concept.domain.as_deref().unwrap_or("");
            out.push_str(&format!(
                "{},{},{},{},{}\n",
                csv_escape_safe(src),
                csv_escape_safe(tgt),
                csv_escape_safe(&forbidden.join("; ")),
                if is_dnt { "true" } else { "false" },
                csv_escape_safe(domain),
            ));
        }
        out
    }
}

/// Pure-Rust 4-layer morphological term matcher.
pub fn match_term_in_text(variant: &TermVariant, text: &str, locale: &str) -> Option<String> {
    let lang = primary_lang(locale);
    let plain_term = variant.text.replace('|', "");

    // Layer 0: Explicit surface aliases
    for alias in &variant.surface_aliases {
        if contains_word_or_cjk(text, alias, variant.match_mode == TermMatchMode::Exact) {
            return Some(alias.clone());
        }
    }

    match variant.match_mode {
        TermMatchMode::Exact => {
            if contains_word_or_cjk(text, &plain_term, true) {
                return Some(plain_term);
            }
            if variant.allow_suffix_inflection {
                for word in text.unicode_words() {
                    if word.starts_with(&plain_term) {
                        return Some(word.to_string());
                    }
                }
            }
            None
        }
        TermMatchMode::CaseInsensitive => {
            if contains_word_or_cjk(text, &plain_term, false) {
                return Some(plain_term);
            }
            None
        }
        TermMatchMode::StemPipe => {
            let stem = variant
                .text
                .split('|')
                .next()
                .unwrap_or(&plain_term)
                .to_lowercase();
            if stem.is_empty() {
                return None;
            }
            for word in text.unicode_words() {
                let lw = word.to_lowercase();
                if lw.starts_with(&stem) {
                    return Some(word.to_string());
                }
            }
            None
        }
        TermMatchMode::Morphological => {
            // Layer 1: Exact / case-insensitive hit
            if contains_word_or_cjk(text, &plain_term, false) {
                return Some(plain_term);
            }

            // Multi-word phrase check
            let term_words: Vec<String> = plain_term
                .unicode_words()
                .map(|w| normalize_for_lang(w, lang))
                .collect();
            if term_words.is_empty() {
                return None;
            }
            let text_words: Vec<(&str, String)> = text
                .unicode_words()
                .map(|w| (w, normalize_for_lang(w, lang)))
                .collect();

            if term_words.len() > 1 {
                if text_words.len() < term_words.len() {
                    return None;
                }
                for win in text_words.windows(term_words.len()) {
                    if win
                        .iter()
                        .zip(term_words.iter())
                        .all(|((_, tw), kw)| morph_tokens_match(kw, tw, lang))
                    {
                        let matched = win
                            .iter()
                            .map(|(raw, _)| *raw)
                            .collect::<Vec<_>>()
                            .join(" ");
                        return Some(matched);
                    }
                }
                return None;
            }

            // Single-word morphological & compound check (Layers 2 & 3)
            let kw = &term_words[0];
            for (raw, tw) in &text_words {
                if morph_tokens_match(kw, tw, lang) {
                    return Some((*raw).to_string());
                }
                // German compound-tail match (e.g. "Kundenkonto" matches "Konto")
                if lang.eq_ignore_ascii_case("de") && kw.chars().count() >= 4 && tw.ends_with(kw) {
                    return Some((*raw).to_string());
                }
            }
            None
        }
    }
}

fn contains_word_or_cjk(text: &str, needle: &str, case_sensitive: bool) -> bool {
    if needle.is_empty() {
        return false;
    }
    let has_cjk = needle.chars().any(is_cjk_char);
    if has_cjk {
        return text.contains(needle);
    }
    let hay = if case_sensitive {
        text.to_string()
    } else {
        text.to_lowercase()
    };
    let ndl = if case_sensitive {
        needle.to_string()
    } else {
        needle.to_lowercase()
    };
    let mut start = 0;
    while let Some(pos) = hay[start..].find(&ndl) {
        let abs = start + pos;
        let before_ok = hay[..abs]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after_ok = hay[abs + ndl.len()..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before_ok && after_ok {
            return true;
        }
        start = abs + hay[abs..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn normalize_for_lang(token: &str, lang: &str) -> String {
    if lang.eq_ignore_ascii_case("ar") {
        let mut s: String = token
            .chars()
            .filter(|&c| !matches!(c as u32, 0x064B..=0x065F | 0x0640)) // strip tashkeel & tatweel
            .map(|c| match c {
                'أ' | 'إ' | 'آ' => 'ا',
                'ة' => 'ه',
                'ى' => 'ي',
                other => other,
            })
            .collect();
        for proclitic in [
            "وال", "فال", "بال", "كال", "لل", "ال", "و", "ف", "ب", "ك", "ل",
        ] {
            if let Some(stripped) = s.strip_prefix(proclitic) {
                if stripped.chars().count() >= 3 {
                    s = stripped.to_string();
                    break;
                }
            }
        }
        s
    } else {
        token.to_lowercase()
    }
}

fn morph_tokens_match(lemma: &str, surface: &str, lang: &str) -> bool {
    if lemma == surface {
        return true;
    }
    let l_stem = light_stem(lemma, lang);
    let s_stem = light_stem(surface, lang);
    if !l_stem.is_empty() && l_stem == s_stem {
        return true;
    }
    // Layer 3: Prefix + character 3-gram Dice fallback for Slavic/Baltic/Uralic inflections
    let l_chars: Vec<char> = lemma.chars().collect();
    let s_chars: Vec<char> = surface.chars().collect();
    if l_chars.len() >= 5 && s_chars.len() >= 4 {
        let lcp = l_chars
            .iter()
            .zip(s_chars.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let lcp_ratio = lcp as f64 / l_chars.len() as f64;
        if lcp_ratio >= 0.65 && char_trigram_dice(lemma, surface) >= 0.60 {
            return true;
        }
    }
    false
}

fn light_stem(word: &str, lang: &str) -> String {
    let suffixes: &[&str] = match lang {
        "de" => &["ungen", "ern", "en", "er", "es", "em", "n", "s", "e"],
        "en" => &["ies", "ing", "ed", "es", "s"],
        "fr" | "es" | "pt" | "it" => &["es", "s", "e", "a", "o", "i"],
        "fi" => &[
            "issa", "issä", "illa", "illä", "sta", "stä", "lla", "llä", "in", "en", "n",
        ],
        "pl" | "ru" | "cs" => &[
            "ami", "ach", "ów", "om", "ze", "ie", "ов", "ам", "ах", "а", "у", "е", "ы", "и", "a",
            "u", "y", "i",
        ],
        _ => &["es", "en", "s"],
    };
    let len = word.chars().count();
    for suf in suffixes {
        if let Some(stem) = word.strip_suffix(suf) {
            if stem.chars().count() >= 3 && stem.chars().count() < len {
                return stem.to_string();
            }
        }
    }
    word.to_string()
}

fn char_trigram_dice(a: &str, b: &str) -> f64 {
    let ga = trigrams(a);
    let gb = trigrams(b);
    if ga.is_empty() || gb.is_empty() {
        return 0.0;
    }
    let inter = ga.intersection(&gb).count();
    (2.0 * inter as f64) / ((ga.len() + gb.len()) as f64)
}

fn trigrams(s: &str) -> BTreeSet<String> {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < 3 {
        return BTreeSet::new();
    }
    chars
        .windows(3)
        .map(|w| w.iter().collect::<String>())
        .collect()
}

pub fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
    )
}

pub fn primary_lang(locale: &str) -> &str {
    locale.split(['-', '_']).next().unwrap_or(locale)
}

fn parse_csv_line(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delimiter && !in_quotes {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

pub fn csv_escape_safe(s: &str) -> String {
    let neutralized = if starts_with_formula_trigger(s) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if neutralized.contains(',')
        || neutralized.contains('"')
        || neutralized.contains('\n')
        || neutralized.contains('\r')
    {
        format!("\"{}\"", neutralized.replace('"', "\"\""))
    } else {
        neutralized
    }
}

pub fn starts_with_formula_trigger(s: &str) -> bool {
    // Check raw leading control triggers (\t, \r, \n) BEFORE stripping whitespace or BOM/zero-width chars!
    if matches!(s.chars().next(), Some('\t' | '\r' | '\n')) {
        return true;
    }
    let trimmed = s.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}')
    });
    matches!(
        trimmed.chars().next(),
        Some('=' | '+' | '-' | '@' | '＝' | '＋' | '－' | '＠')
    )
}

fn xml_escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_escape_attr(s: &str) -> String {
    xml_escape_text(s).replace('"', "&quot;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn extract_xml_attr(tag_slice: &str, attr: &str) -> Option<String> {
    let open_end = tag_slice.find('>')?;
    let open = &tag_slice[..open_end];
    let needle = format!("{attr}=\"");
    let start = open.find(&needle)? + needle.len();
    let end = open[start..].find('"')?;
    Some(xml_unescape(&open[start..start + end]))
}

fn extract_admin_status_note(tblock: &str) -> Option<String> {
    let mut cursor = 0usize;
    while let Some(rel) = tblock[cursor..].find("<termNote") {
        let start = cursor + rel;
        let open_end = tblock[start..].find('>')? + start;
        let open_tag = &tblock[start..=open_end];
        let close_rel = tblock[open_end + 1..].find("</termNote>")?;
        let text = xml_unescape(tblock[open_end + 1..open_end + 1 + close_rel].trim());
        if open_tag.contains("administrativeStatus") {
            return Some(text);
        }
        cursor = open_end + 1 + close_rel + "</termNote>".len();
    }
    None
}

fn extract_tag_text(xml: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{tag}");
    let mut cursor = 0usize;
    let start = loop {
        let rel = xml[cursor..].find(&open_prefix)?;
        let abs = cursor + rel;
        let next = xml.as_bytes().get(abs + open_prefix.len()).copied();
        if matches!(next, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r')) {
            break abs;
        }
        cursor = abs + open_prefix.len();
    };
    let open_end = xml[start..].find('>')? + start + 1;
    let close = format!("</{tag}>");
    let end = xml[open_end..].find(&close)? + open_end;
    Some(xml_unescape(xml[open_end..end].trim()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleProfile {
    pub name: String,
    pub target_locale: String,
    pub formality: String,     // "default" | "formal" | "informal" | "polite"
    pub unit_policy: String,   // "preserve" | "localize_spacing_only" | "convert"
    pub number_policy: String, // "localize_separators" | "preserve_source"
    pub instructions: String,
}

impl StyleProfile {
    pub fn default_for(target_locale: impl Into<String>) -> Self {
        Self {
            name: "default".into(),
            target_locale: target_locale.into(),
            formality: "default".into(),
            unit_policy: "preserve".into(),
            number_policy: "localize_separators".into(),
            instructions: String::new(),
        }
    }

    pub fn hash(&self) -> ContentHash {
        let json = serde_json::to_string(self).unwrap_or_default();
        sha256_str(&json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_german_compound_arabic_proclitic_and_slavic_inflection() {
        let g = Glossary::from_delimited(
            "test",
            "source,target,forbidden,dnt,domain\naccount,Kont|o,Account,false,finance\nserver,serwer,,false,it\n",
            "en",
            "de",
        );
        let hits = g.match_source("Check the account status.", "en", "de");
        assert_eq!(hits.len(), 1);
        assert!(matches!(
            g.verify_target_concept(&hits[0].concept_id, "Prüfen Sie alle Konten.", "de"),
            TermMatchOutcome::InflectedMatch(_)
        ));
        assert!(matches!(
            g.verify_target_concept(&hits[0].concept_id, "Prüfen Sie den Account.", "de"),
            TermMatchOutcome::ForbiddenTermHit(_)
        ));

        let pl = TermVariant {
            locale: "pl".into(),
            text: "serwer".into(),
            status: TermStatus::Preferred,
            match_mode: TermMatchMode::Morphological,
            allow_suffix_inflection: true,
            surface_aliases: vec![],
        };
        assert!(match_term_in_text(&pl, "Połączenie z serwerze zakończone.", "pl").is_some());

        let ar = TermVariant {
            locale: "ar".into(),
            text: "خادم".into(),
            status: TermStatus::Preferred,
            match_mode: TermMatchMode::Morphological,
            allow_suffix_inflection: true,
            surface_aliases: vec![],
        };
        assert!(match_term_in_text(&ar, "اتصل بالخادم المحلي", "ar").is_some());
    }

    #[test]
    fn exports_tbx_basic_and_neutralizes_csv_formulas() {
        let g = Glossary::from_delimited(
            "prod",
            "source,target,forbidden,dnt\n=SUM(A1),=SUM(A1),,true\nworkspace,Arbeitsbereich,Workspace,false\n",
            "en",
            "de",
        );
        let tbx = g.to_tbx_basic("en");
        assert!(tbx.contains("TBX-Basic"));
        assert!(tbx.contains("doNotTranslate-admn-sts"));
        let csv = g.to_csv("en", "de");
        assert!(csv.contains("'=SUM(A1)"));

        // Full TBX-Basic round-trip import
        let reimported = Glossary::from_tbx("reimported", &tbx);
        assert_eq!(reimported.concepts.len(), 2);
        let hits = reimported.match_source("Open your workspace now.", "en", "de");
        assert_eq!(hits.len(), 1);
        assert!(
            hits[0]
                .preferred_targets
                .contains(&"Arbeitsbereich".to_string())
        );
        assert!(hits[0].forbidden_targets.contains(&"Workspace".to_string()));
    }
}
