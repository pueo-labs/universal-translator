//! A bounded, non-executing preview. Byte ranges refer to the exact UTF-8 sample,
//! never to the bytes of a compressed archive. Script evidence is not a probability.
use crate::{
    DetectedLanguage, UtError, UtResult, detect_language,
    lang_detect::{conformal_predict, detect_romanization, segment_code_switches},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use unicode_script::{Script, UnicodeScript};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentificationStatus {
    Identified,
    Explicit,
    Insufficient,
    Ambiguous,
    Mixed,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScriptSpan {
    pub start: usize,
    pub end: usize,
    pub script: &'static str,
    pub letters: usize,
    pub candidate: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Identification {
    pub schema_version: u32,
    #[serde(flatten)]
    pub detection: DetectedLanguage,
    pub format: String,
    pub status: IdentificationStatus,
    pub candidates: Vec<String>,
    pub spans: Vec<ScriptSpan>,
    pub truncated: bool,
    pub evidence: String,
    pub action: String,
    pub target: Option<String>,
    pub pair_support: &'static str,
    pub operation: &'static str,
    pub container_evidence: Vec<&'static str>,
}

impl Identification {
    pub fn source(&self) -> UtResult<&str> {
        if matches!(
            self.status,
            IdentificationStatus::Identified | IdentificationStatus::Explicit
        ) {
            Ok(&self.detection.lang)
        } else {
            Err(UtError::UnsupportedInput {
                code: "SOURCE_UNCERTAIN".into(),
                message: format!("{} {} Set --from to override.", self.evidence, self.action),
            })
        }
    }

    pub fn with_source(mut self, source: &str) -> UtResult<Self> {
        crate::validate_lang_code(source, true)?;
        if !source.eq_ignore_ascii_case("auto") {
            self.status = IdentificationStatus::Explicit;
            self.detection.lang = source.into();
            self.action = format!("Use the selected source ({source}).");
        }
        Ok(self)
    }
}

struct SpanEvidence {
    lang: String,
    letters: usize,
    gap: f64,
    from_subspan: bool,
    scores: Vec<(&'static str, f64)>,
}

pub fn identify_text(input: &str) -> Identification {
    use IdentificationStatus::*;
    let end = input
        .char_indices()
        .nth(4096)
        .map_or(input.len(), |(i, _)| i);
    let text = &input[..end];
    let mut truncated = end < input.len();
    let mut spans = Vec::<ScriptSpan>::new();
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for (i, c) in text.char_indices() {
        let script = c.script();
        if !c.is_alphabetic()
            || matches!(script, Script::Common | Script::Inherited | Script::Unknown)
        {
            continue;
        }
        let name = script.full_name();
        let group = match script {
            Script::Han | Script::Hiragana | Script::Katakana | Script::Hangul => "East Asian",
            _ => name,
        };
        *counts.entry(group).or_default() += 1;
        if let Some(last) = spans.last_mut()
            && last.script == name
            && !(name == "Latin" && text[last.end..i].contains(['.', '!', '?', '\n', ';']))
        {
            last.end = i + c.len_utf8();
            last.letters += 1;
        } else if spans.len() < 128 {
            spans.push(ScriptSpan {
                start: i,
                end: i + c.len_utf8(),
                script: name,
                letters: 1,
                candidate: None,
            });
        } else {
            truncated = true;
            break;
        }
    }
    let primary = counts
        .iter()
        .max_by_key(|(_, n)| **n)
        .map_or("unknown", |(s, _)| *s);
    let letters = counts.values().sum::<usize>();
    let total_latin_letters = *counts.get("Latin").unwrap_or(&0);
    let bare_locator = crate::lang_detect::conformal_id::is_bare_url_uri_or_path(text);
    // Sub-sentence Viterbi code-switch expansion for Latin spans without hard sentence breaks.
    let mut expanded_spans = Vec::with_capacity(spans.len());
    let mut sub_switch_spans = Vec::new();
    for span in spans {
        if !bare_locator && span.script == "Latin" && span.letters >= 12 {
            let sample = &text[span.start..span.end];
            if detect_romanization(sample).is_none() {
                let cs = segment_code_switches(sample);
                if cs.len() > 1 && has_substantial_code_switch(&cs, sample, total_latin_letters) {
                    for sub in cs {
                        if expanded_spans.len() >= 128 {
                            truncated = true;
                            break;
                        }
                        let s_start = span.start + sub.start;
                        let s_end = span.start + sub.end;
                        let sub_slice = &text[s_start..s_end];
                        let sub_letters = sub_slice.chars().filter(|c| c.is_alphabetic()).count();
                        if sub_letters == 0 {
                            continue;
                        }
                        let cand = if sub_letters >= 4 && sub.confidence >= 0.65 {
                            Some(sub.lang)
                        } else {
                            None
                        };
                        sub_switch_spans.push(expanded_spans.len());
                        expanded_spans.push(ScriptSpan {
                            start: s_start,
                            end: s_end,
                            script: "Latin",
                            letters: sub_letters,
                            candidate: cand,
                        });
                    }
                    continue;
                }
            }
        }
        if expanded_spans.len() >= 128 {
            truncated = true;
            break;
        }
        expanded_spans.push(span);
    }
    spans = expanded_spans;

    let mut detection = detect_language(text);
    let mut mixed = counts
        .values()
        .filter(|n| **n >= 4 && **n * 10 >= letters)
        .count()
        > 1;
    let romanized = if primary == "Latin" {
        detect_romanization(text)
    } else {
        None
    };

    let mut candidates = Vec::new();
    let mut conformal_ood = false;
    if primary == "Latin" {
        if romanized.is_none() {
            let conformal = conformal_predict(text);
            if conformal.is_ood {
                conformal_ood = true;
            } else {
                candidates = conformal.prediction_set;
            }
        }
    } else if matches!(
        primary,
        "Arabic" | "Cyrillic" | "Hebrew" | "Greek" | "Thai" | "Devanagari" | "East Asian"
    ) {
        if detection.lang != "en" {
            candidates.push(detection.lang.clone());
        }
        if primary == "East Asian" && spans.iter().all(|s| s.script == "Han") {
            candidates = vec!["zh".into(), "ja".into()];
        }
    }

    let mut confident_spans: Vec<SpanEvidence> = Vec::new();
    for (idx, span) in spans.iter_mut().enumerate() {
        let is_subspan = sub_switch_spans.contains(&idx);
        if let Some(existing) = span.candidate.clone() {
            let sample = &text[span.start..span.end];
            let scores = crate::lang_detect::latin_scores(sample);
            confident_spans.push(SpanEvidence {
                lang: existing,
                letters: span.letters,
                gap: 0.5,
                from_subspan: is_subspan,
                scores,
            });
            continue;
        }
        if span.letters < 6 {
            continue;
        }
        let sample = &text[span.start..span.end];
        if span.script == "Latin" && detect_romanization(sample).is_some() {
            continue;
        }
        let local = detect_language(sample);
        if !local.low_confidence
            && local.script != "unknown"
            && !(local.lang == "en" && span.script != "Latin")
            && span.script != "Han"
        {
            // Distinct strong sentences can switch language without switching script.
            if span.script == "Latin" && span.letters >= 12 {
                let cp = conformal_predict(sample);
                if !cp.is_ood && cp.prediction_set.len() == 1 && cp.nonconformity_gap >= 0.30 {
                    let scores = crate::lang_detect::latin_scores(sample);
                    confident_spans.push(SpanEvidence {
                        lang: local.lang.clone(),
                        letters: span.letters,
                        gap: cp.nonconformity_gap,
                        from_subspan: false,
                        scores,
                    });
                }
            }
            span.candidate = Some(local.lang);
        }
    }

    let switched =
        !bare_locator && has_genuine_language_switch(&confident_spans, total_latin_letters);
    mixed = !bare_locator && (mixed || switched);
    if mixed {
        for label in spans.iter().filter_map(|span| span.candidate.as_ref()) {
            if !candidates.contains(label) {
                candidates.push(label.clone());
            }
        }
    }
    let unsupported = (primary == "Arabic" && text.contains(['پ', 'چ', 'ژ', 'گ', 'ک', 'ی']))
        || (primary == "Cyrillic"
            && text.contains([
                'ј', 'љ', 'њ', 'ђ', 'ћ', 'џ', 'ў', 'қ', 'ғ', 'ә', 'ң', 'ү', 'ө',
            ]));
    if bare_locator || unsupported || (!mixed && (conformal_ood || romanized.is_some())) {
        candidates.clear();
        for span in &mut spans {
            span.candidate = None;
        }
    }
    // A profile can exist only to stop a neighbour being mislabeled.
    let outside_offer = match candidates.as_slice() {
        [only] if !detection.low_confidence => not_offered_name(only),
        _ => None,
    };
    let (status, evidence, action) = if bare_locator {
        (
            Unknown,
            "The sample is a bare URL, URI, or file path rather than natural-language prose.",
            "Provide prose text or choose the source language explicitly.",
        )
    } else if letters < 4 {
        (
            Insufficient,
            "Too few letters to identify the language.",
            "Choose the source language or add a longer sample.",
        )
    } else if mixed {
        (
            Mixed,
            if switched {
                "Different passages suggest different languages."
            } else {
                "Multiple writing systems occur in the sample."
            },
            "Review the spans and choose a source for this job.",
        )
    } else if romanized.is_some() {
        (
            Unknown,
            "The sample uses non-Latin transliteration rather than a supported Latin-script language.",
            "Choose the source language or provide text in its native script.",
        )
    } else if candidates.is_empty() {
        (
            Unknown,
            "No supported language profile has enough evidence.",
            "Choose a source or keep the text for evidence review.",
        )
    } else if outside_offer.is_some() {
        (
            Unknown,
            "The sample resembles a language outside the offered list.",
            "Choose a source or keep the text for evidence review.",
        )
    } else if candidates.len() > 1 || detection.low_confidence {
        (
            Ambiguous,
            "The sample does not distinguish a single language.",
            "Which source language should be used?",
        )
    } else {
        (
            Identified,
            "The script and language profile suggest a candidate.",
            "Check the source or select a different language.",
        )
    };
    if status != Identified {
        detection.lang = "und".into();
        detection.low_confidence = true;
        detection.confidence = 0.0;
        detection.script = primary.into();
    }
    Identification {
        schema_version: crate::SCHEMA_VERSION,
        detection,
        format: "text".into(),
        status,
        candidates,
        spans,
        truncated,
        evidence: match (outside_offer, romanized) {
            (Some(name), _) => {
                format!("The sample resembles {name}, which is outside the offered list.")
            }
            (None, Some(rom)) if status == Unknown => {
                format!(
                    "The sample appears to use {rom} romanization rather than a supported Latin-script language."
                )
            }
            _ => evidence.into(),
        },
        action: action.into(),
        target: None,
        pair_support: "unchecked",
        operation: "translate_text",
        container_evidence: Vec::new(),
    }
}

fn has_genuine_language_switch(
    confident_spans: &[SpanEvidence],
    total_latin_letters: usize,
) -> bool {
    if total_latin_letters == 0 {
        return false;
    }
    let mut by_lang = std::collections::BTreeMap::<&str, (usize, bool)>::new();
    for ev in confident_spans {
        let entry = by_lang.entry(ev.lang.as_str()).or_insert((0, false));
        entry.0 += ev.letters;
        entry.1 |= ev.from_subspan;
    }
    if by_lang.len() < 2 {
        return false;
    }
    let (&dom_lang, &(dom_letters, _)) = match by_lang.iter().max_by_key(|(_, (l, _))| *l) {
        Some(pair) => pair,
        None => return false,
    };
    let score_for = |scores: &[(&'static str, f64)], lang: &str| -> f64 {
        scores
            .iter()
            .find(|(code, _)| *code == lang)
            .map_or(0.0, |(_, s)| *s)
    };

    for (&other_lang, &(other_letters, has_subspan)) in &by_lang {
        if other_lang == dom_lang {
            continue;
        }
        let sister = crate::lang_detect::conformal_id::are_close_sisters(dom_lang, other_lang);
        if sister {
            if other_letters < 25 || other_letters * 100 < total_latin_letters * 25 {
                continue;
            }
            let other_strong = confident_spans.iter().any(|ev| {
                ev.lang == other_lang
                    && ev.gap >= 0.45
                    && score_for(&ev.scores, other_lang) - score_for(&ev.scores, dom_lang) >= 2.0
            });
            let dom_strong = confident_spans.iter().any(|ev| {
                ev.lang == dom_lang
                    && ev.gap >= 0.45
                    && score_for(&ev.scores, dom_lang) - score_for(&ev.scores, other_lang) >= 1.8
            });
            if other_strong && dom_strong && dom_letters >= 25 {
                return true;
            }
        } else {
            let short_sub_ok = has_subspan
                && total_latin_letters <= 75
                && other_letters >= 6
                && other_letters * 100 >= total_latin_letters * 15;
            let std_ok = other_letters >= 12 && other_letters * 100 >= total_latin_letters * 15;
            if short_sub_ok || std_ok {
                return true;
            }
        }
    }
    false
}

fn has_substantial_code_switch(
    cs: &[crate::lang_detect::CodeSwitchSpan],
    sample: &str,
    total_latin_letters: usize,
) -> bool {
    let mut lang_evidence = std::collections::BTreeMap::<&str, (usize, usize, f64)>::new();
    for sub in cs {
        let sub_slice = &sample[sub.start..sub.end];
        let letters = sub_slice.chars().filter(|c| c.is_alphabetic()).count();
        let entry = lang_evidence
            .entry(sub.lang.as_str())
            .or_insert((0, 0, 0.0));
        entry.0 += letters;
        entry.1 += sub.token_count;
        entry.2 = entry.2.max(sub.confidence);
    }

    let (&dom_lang, _) = match lang_evidence.iter().max_by_key(|(_, (l, _, _))| *l) {
        Some(pair) => pair,
        None => return false,
    };

    // At least >= 2 distinct languages must exhibit real non-OOD / lexical support
    // and non-trivial share of the document (suppressing OOD hopping and tiny loan phrases
    // inside long passages).
    let mut supported_langs = std::collections::BTreeSet::new();
    for sub in cs {
        let sub_slice = &sample[sub.start..sub.end];
        let letters = sub_slice.chars().filter(|c| c.is_alphabetic()).count();
        if letters >= 4
            && sub.confidence >= 0.68
            && crate::lang_detect::conformal_id::span_has_lexical_support(sub_slice)
        {
            supported_langs.insert(sub.lang.as_str());
        }
    }
    if supported_langs.len() < 2 {
        return false;
    }

    let active = lang_evidence
        .iter()
        .filter(|&(&lang, &(letters, tokens, max_conf))| {
            let sister = lang != dom_lang
                && crate::lang_detect::conformal_id::are_close_sisters(dom_lang, lang);
            let share_pct = if sister { 25 } else { 15 };
            letters >= 6
                && max_conf >= 0.68
                && letters * 100 >= total_latin_letters.max(1) * share_pct
                && (letters >= 6 || tokens >= 1)
        })
        .count();
    active > 1
}

/// Names a profiled language that has no entry in the offered list.
fn not_offered_name(code: &str) -> Option<&'static str> {
    if crate::languages::LANGUAGES
        .iter()
        .any(|(tag, _)| *tag == code)
    {
        return None;
    }
    match code {
        "af" => Some("Afrikaans"),
        "gl" => Some("Galician"),
        "is" => Some("Icelandic"),
        _ => None,
    }
}

/// Only invoked on explicit request. No URL handling, recursive decoding or binary output.
pub fn preview_base64(input: &str) -> UtResult<String> {
    let invalid = || {
        UtError::Usage(
            "Expected at most 8192 bytes of canonical Base64 containing readable UTF-8.".into(),
        )
    };
    if input.is_empty() || input.len() > 8192 {
        return Err(invalid());
    }
    let data = STANDARD.decode(input).map_err(|_| invalid())?;
    let text = String::from_utf8(data).map_err(|_| invalid())?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Err(invalid());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_profiles_need_more_than_shared_letters() {
        for (sample, lang) in [
            (
                "Tämä on tärkeä kysymys. Tänään lähdemme yhdessä kävelylle.",
                "fi",
            ),
            ("Toto je první vlak, který jede do Prahy.", "cs"),
            ("Bu akşam eve geliyorum. Lütfen beni bekle.", "tr"),
            ("Det är en bok som jag läser och tycker om.", "sv"),
            ("Kami berangkat dari stasiun ini pada pukul enam.", "id"),
            ("Đây là một câu bằng tiếng Việt.", "vi"),
            ("Aceasta este o carte pe care am citit-o.", "ro"),
            ("Aquest és el llibre que la Maria va comprar.", "ca"),
            ("Jeg blev her efter at de andre havde været der.", "da"),
            ("Han ble igjen etter at de andre hadde reist.", "no"),
        ] {
            let report = identify_text(sample);
            assert_eq!(report.source().expect(sample), lang);
            assert_eq!(report.candidates, [lang]);
        }
        for text in ["Ääni ".repeat(50), "the ".repeat(60), "ŽŽŽ ".repeat(99)] {
            let r = identify_text(&text);
            assert!(r.source().is_err());
            assert_eq!(r.detection.lang, "und");
            assert!(r.spans.iter().all(|s| s.candidate.is_none()));
        }
    }

    #[test]
    fn close_relatives_and_languages_outside_the_list_are_not_mislabeled() {
        for (text, expected) in [
            (
                "Vláda dnes schválila návrh zákona, který má zlepšit přístup ke zdravotní péči ve všech krajích.",
                "cs",
            ),
            (
                "Vláda dnes schválila návrh zákona, ktorý má zlepšiť prístup k zdravotnej starostlivosti vo všetkých krajoch.",
                "sk",
            ),
            (
                "Vlada je danas usvojila prijedlog zakona koji će poboljšati pristup zdravstvenoj skrbi u svim županijama.",
                "hr",
            ),
            (
                "Vlada je danes sprejela predlog zakona, ki bo izboljšal dostop do zdravstvenega varstva v vseh regijah.",
                "sl",
            ),
            (
                "A kormány ma elfogadta a törvényjavaslatot, amely javítja az egészségügyi ellátáshoz való hozzáférést minden megyében.",
                "hu",
            ),
            (
                "Valitsus kiitis täna heaks seaduseelnõu, mis parandab juurdepääsu tervishoiule kõigis maakondades ja see on oluline.",
                "et",
            ),
            (
                "Valdība šodien apstiprināja likumprojektu, kas uzlabos piekļuvi veselības aprūpei visos novados, un tas ir svarīgi.",
                "lv",
            ),
            (
                "Vyriausybė šiandien patvirtino įstatymo projektą, kuris pagerins sveikatos priežiūros prieinamumą visose apskrityse ir tai yra svarbu.",
                "lt",
            ),
        ] {
            let report = identify_text(text);
            assert_eq!(report.status, IdentificationStatus::Identified, "{text}");
            assert_eq!(report.detection.lang, expected, "{text}");
        }
        for (text, name) in [
            (
                "Die regering het vandag die wetsontwerp goedgekeur en hulle sal nie die besluit verander nie, het hy vir die pers gesê.",
                "Afrikaans",
            ),
            (
                "Ríkisstjórnin samþykkti í dag frumvarpið sem á að bæta aðgengi að heilbrigðisþjónustu og það var ekki auðvelt fyrir þá.",
                "Icelandic",
            ),
        ] {
            let report = identify_text(text);
            assert_eq!(report.status, IdentificationStatus::Unknown, "{text}");
            assert_eq!(report.detection.lang, "und");
            assert!(report.evidence.contains(name), "{}", report.evidence);
            assert!(report.source().is_err());
        }
    }

    #[test]
    fn similar_and_mixed_sources_keep_the_original_ranges() {
        let report = identify_text("På en dag med en bok.");
        assert_eq!(report.status, IdentificationStatus::Ambiguous);
        assert!(report.source().is_err());
        assert!(report.candidates.iter().any(|s| s == "sv"));
        assert_eq!(
            report
                .with_source("sv")
                .expect("override")
                .source()
                .expect("explicit"),
            "sv"
        );
        let text = "This is the new text. Tämä on uusi teksti.";
        let mixed = identify_text(text);
        assert_eq!(mixed.status, IdentificationStatus::Mixed);
        assert!(mixed.source().is_err());
        assert_eq!(mixed.spans.len(), 2);
        let second = &mixed.spans[1];
        assert_eq!(second.candidate.as_deref(), Some("fi"));
        assert_eq!(&text[second.start..second.end], "Tämä on uusi teksti");
    }
    #[test]
    fn known_unknown_mixed_and_short_stay_distinct() {
        use IdentificationStatus::*;
        for (text, status) in [
            ("", Insufficient),
            ("OK", Insufficient),
            ("123.50", Insufficient),
            ("դասագիրք", Unknown),
            ("SGVsbG8=", Unknown),
            ("la de la de la de", Ambiguous),
            ("東京大学", Ambiguous),
            ("Read the file. اقرأ المستند", Mixed),
            ("日本語の文書です。", Identified),
            ("Review the budget locally.", Identified),
        ] {
            let r = identify_text(text);
            assert_eq!(r.status, status, "{r:?}");
            assert_eq!(r.source().is_ok(), status == Identified);
            for s in r.spans {
                assert!(text.is_char_boundary(s.start) && text.is_char_boundary(s.end));
            }
        }
        assert!(identify_text(&"aЖ".repeat(3000)).truncated);
        assert_eq!(
            identify_text("OK")
                .with_source("pt")
                .expect("manual")
                .source()
                .expect("language"),
            "pt"
        );
    }

    #[test]
    fn identifies_spanish_danish_norwegian_while_abstaining_on_galician_and_short_ties() {
        for (text, expected) in [
            (
                "El gobierno explicó hoy que el proyecto sobre vivienda tendrá más apoyo después de la reunión.",
                "es",
            ),
            (
                "Aquest projecte també ajudarà els veïns amb una inversió més gran durant els propers mesos.",
                "ca",
            ),
            (
                "Det danske samfund har meget arbejde tilbage efter at Folketinget blev enig om en ny plan.",
                "da",
            ),
            (
                "Det norske samfunn har mye arbeid tilbake etter at regjeringen ble enig med flere partier i Oslo.",
                "no",
            ),
            (
                "Vi ska diskutera förslaget också med alla kollegor när vi träffas i Stockholm nästa vecka.",
                "sv",
            ),
        ] {
            let report = identify_text(text);
            assert_eq!(
                report.status,
                IdentificationStatus::Identified,
                "{report:?}"
            );
            assert_eq!(report.detection.lang, expected, "{report:?}");
        }

        // Galician, Afrikaans, and Icelandic controls MUST withhold as Unknown (`und`).
        for (text, expected_name) in [
            (
                "A Xunta presentou hoxe un novo proxecto coa colaboración das entidades locais porque tamén mellora o servizo.",
                "Galician",
            ),
            (
                "Die regering het vandag die wetsontwerp goedgekeur en hulle sal nie die besluit verander nie.",
                "Afrikaans",
            ),
            (
                "Ríkisstjórnin samþykkti í dag frumvarpið sem á að bæta aðgengi að heilbrigðisþjónustu fyrir alla.",
                "Icelandic",
            ),
        ] {
            let report = identify_text(text);
            assert_eq!(report.status, IdentificationStatus::Unknown, "{report:?}");
            assert_eq!(report.detection.lang, "und", "{report:?}");
            assert!(
                report.evidence.contains(expected_name),
                "expected {expected_name} in {:?}",
                report.evidence
            );
        }

        let mixed = identify_text(
            "El gobierno anunció hoy que el nuevo plan tendrá más inversión. Det norske samfunn har mye arbeid tilbake i Oslo.",
        );
        assert_eq!(mixed.status, IdentificationStatus::Mixed, "{mixed:?}");
        assert_eq!(mixed.detection.lang, "und");
    }

    #[test]
    fn conformal_ood_codeswitch_and_romanization_integrate_end_to_end() {
        // 1. Sub-sentence intra-clause code-switching without `.!?` boundaries.
        for text in [
            "Vamos al meeting en München mañana",
            "Das Projekt ist ready for deployment",
            "C'est un bon projet but we need more time today",
        ] {
            let r = identify_text(text);
            assert_eq!(r.status, IdentificationStatus::Mixed, "{text}: {r:?}");
            assert_eq!(r.detection.lang, "und", "{text}");
            assert!(r.source().is_err(), "{text}");
            assert!(r.spans.len() >= 2, "{text}: {r:?}");
            let mut prev_end = 0usize;
            for sp in &r.spans {
                assert!(prev_end <= sp.start && sp.start < sp.end && sp.end <= text.len());
                assert!(text.is_char_boundary(sp.start) && text.is_char_boundary(sp.end));
                prev_end = sp.end;
            }
        }

        // 2. Romanized non-Latin text must be honestly withheld as Unknown, never labeled European.
        for (text, expected_system) in [
            ("mar7aba ya 7abibi keef 7alak", "Arabizi"),
            ("nǐ hǎo, zhōngguó běijīng", "Pinyin"),
            ("Watashi wa nihongo wo benkyou shite imasu.", "Romaji"),
            (
                "Aaj mausam bahut accha hai, chalo ghar chalte hain.",
                "Hinglish",
            ),
        ] {
            let r = identify_text(text);
            assert_eq!(r.status, IdentificationStatus::Unknown, "{text}: {r:?}");
            assert_eq!(r.detection.lang, "und", "{text}");
            assert!(r.candidates.is_empty(), "{text}: {:?}", r.candidates);
            assert!(
                r.evidence.contains(expected_system),
                "expected {expected_system} in {:?}",
                r.evidence
            );
            assert!(r.source().is_err());
        }

        // 3. Open-set OOD rejection (unseen languages & gibberish).
        for ood in [
            "xkqz wjtp mnbv rtyf ghjk pqzm",
            "Mae'r rhaglen hon yn helpu pobl i ddysgu Cymraeg bob dydd",
            "Kaixo mundua gaur egun oso polita da eta euskara ikasten ari gara",
            "Mi ŝatas lerni novajn lingvojn ĉar ĝi estas tre interesa",
        ] {
            let r = identify_text(ood);
            assert_eq!(r.status, IdentificationStatus::Unknown, "{ood}: {r:?}");
            assert_eq!(r.detection.lang, "und", "{ood}");
            assert!(r.candidates.is_empty(), "{ood}: {:?}", r.candidates);
        }

        // 4. Shared da/no clause outputs calibrated 2-element Ambiguous candidate set.
        let shared = identify_text("Det er ikke en god dag for os i dag.");
        assert_eq!(shared.status, IdentificationStatus::Ambiguous, "{shared:?}");
        assert_eq!(shared.detection.lang, "und");
        assert_eq!(shared.candidates.len(), 2, "{:?}", shared.candidates);
        assert!(shared.candidates.contains(&"da".to_string()));
        assert!(shared.candidates.contains(&"no".to_string()));
    }

    #[test]
    fn decoding_is_only_an_explicit_bounded_preview() {
        assert_eq!(preview_base64("SGVsbG8=").expect("text"), "Hello");
        for raw in [
            "",
            "AA==",
            "not base64",
            "/w==",
            "SGVsbG8",
            "a".repeat(8200).as_str(),
        ] {
            assert!(preview_base64(raw).is_err());
        }
    }

    #[test]
    fn homogeneous_passages_and_inflected_sentences_do_not_over_withhold_as_mixed_or_ood() {
        // Multi-sentence homogeneous passages containing proper nouns, abbreviations,
        // and short sister-neighbor-compatible clauses must stay Identified (not Mixed).
        for (passage, expected) in [
            (
                "O governo afirmou ontem que o novo plano económico apoiará empresas locais. \
                 Em conclusão, será de natureza privada a entidade responsável pela gestão. \
                 As equipas trabalham juntas no projeto para melhorar os serviços públicos em todo o país.",
                "pt",
            ),
            (
                "El gobierno explicó ayer el nuevo informe sobre vivienda y transporte público. \
                 El proyecto dirigido por científicos del Observatorio Astrofísico Smithsonian continúa. \
                 Los equipos esperan alcanzar un progreso significativo antes de la reunión anual.",
                "es",
            ),
            (
                "La diputada ha avançat que l'objectiu de les proposicions és forçar el govern. \
                 És al centre històric de la ciutat; a l'arqueologia real del barri antic. \
                 El projecte millorarà els serveis públics per a tots els veïns durant els propers mesos.",
                "ca",
            ),
            (
                "Det danske samfund har meget arbejde tilbage efter at Folketinget blev enig om en plan. \
                 Hvis regeringen har et nyt forslag til at løse storbyernes problemer, fremlægger den det i morgen. \
                 Vi skal kontrollere disse lokale dokumenter inden mødet i København.",
                "da",
            ),
            (
                "Det norske samfunn har mye arbeid tilbake etter at regjeringen ble enig i Oslo. \
                 Vi må kontrollere disse lokale dokumentene før møtet i morgen. \
                 Det nye forslaget forbedrer arbeidet og samarbeidet mellom alle partier.",
                "no",
            ),
            (
                "Vlada je danas usvojila prijedlog zakona koji će poboljšati pristup zdravstvenoj skrbi. \
                 Istraživanje je pokazalo da je sudionicima bilo draže koristiti lokalne alate. \
                 Možemo zajedno pregledati izvješće prije važnog sastanka u gradu.",
                "hr",
            ),
        ] {
            let report = identify_text(passage);
            assert_eq!(
                report.status,
                IdentificationStatus::Identified,
                "expected Identified for {expected}, got {report:?}"
            );
            assert_eq!(report.detection.lang, expected, "{report:?}");
        }

        // Inflected / agglutinative single sentences should not be falsely rejected as OOD.
        for (sentence, expected) in [
            (
                "Görüntümüz ve belgelerimiz arkadaşlarımızın hoşuna gitmedi.",
                "tr",
            ),
            (
                "Neskôr prepracovali všetky dôležité dokumenty pred začiatkom leta.",
                "sk",
            ),
            (
                "Turvallisuusratkaisumme suojaa paikalliset tiedostot tehokkaasti.",
                "fi",
            ),
        ] {
            let report = identify_text(sentence);
            assert_eq!(
                report.status,
                IdentificationStatus::Identified,
                "{sentence}: {report:?}"
            );
            assert_eq!(report.detection.lang, expected, "{sentence}: {report:?}");
        }

        // Multi-sentence out-of-offer passages (Galician, Afrikaans, Icelandic) must withhold
        // as Unknown with their explicit language name, never Mixed or mislabeled as neighbors.
        for (passage, expected_name) in [
            (
                "A Xunta presentou hoxe un novo proxecto coa colaboración das entidades locais. \
                 Temos que revisar estes documentos locais antes de mañá mesmo. \
                 O novo proxecto mellorará os servizos públicos coa axuda de todos os concellos.",
                "Galician",
            ),
            (
                "Die regering het vandag die wetsontwerp goedgekeur en hulle sal dit ondersteun. \
                 Ons moet hierdie plaaslike dokumente voor môre noukeurig nagaan. \
                 Hulle het vandag gesê dat die verslag vir die hele samelewing belangrik is.",
                "Afrikaans",
            ),
            (
                "Ríkisstjórnin samþykkti í dag frumvarpið sem á að bæta þjónustu við íbúa. \
                 Við þurfum að skoða þessi staðbundnu skjöl fyrir morgundaginn í bænum. \
                 Þeir sögðu í dag að þetta væri mjög mikilvægt mál fyrir allt landið.",
                "Icelandic",
            ),
        ] {
            let report = identify_text(passage);
            assert_eq!(
                report.status,
                IdentificationStatus::Unknown,
                "{expected_name}: {report:?}"
            );
            assert_eq!(report.detection.lang, "und", "{report:?}");
            assert!(
                report.evidence.contains(expected_name),
                "expected {expected_name} in {:?}",
                report.evidence
            );
        }

        // Genuine multi-sentence mixed passage across distinct languages remains Mixed.
        let genuine_mixed = identify_text(
            "Der neue Bericht erklärt alle wichtigen Zahlen für das nächste Quartal. \
             Please check the local document carefully before sharing it with the team.",
        );
        assert_eq!(
            genuine_mixed.status,
            IdentificationStatus::Mixed,
            "{genuine_mixed:?}"
        );
        assert_eq!(genuine_mixed.detection.lang, "und");
    }

    #[test]
    fn bare_urls_uris_and_paths_abstain_cleanly_while_prose_with_urls_passes() {
        for bare in [
            "http://intranet.corp.local/assets/2026/quarterly_report_v3.pdf",
            "https://portal.example.org/api/v2/status?token=abc123def456",
            "intranet.corp.local/assets/2026/quarterly_report_v3.pdf",
            "/usr/local/share/app/quarterly_report.pdf",
            "C:\\Users\\alice\\Documents\\quarterly_report.pdf",
            "crates/ut-core/src/identify.rs",
            "file:///var/log/system.log",
        ] {
            let report = identify_text(bare);
            assert_eq!(
                report.status,
                IdentificationStatus::Unknown,
                "{bare}: {report:?}"
            );
            assert_eq!(report.detection.lang, "und", "{bare}: {report:?}");
            assert!(report.candidates.is_empty(), "{bare}: {report:?}");
            assert!(report.spans.iter().all(|s| s.candidate.is_none()), "{bare}");
            assert!(report.source().is_err(), "{bare}");
        }

        for (prose, expected) in [
            (
                "Please send SKU-4920-XJ7 to Dr. Elena Rostova at https://portal.example.org/docs before Friday.",
                "en",
            ),
            (
                "Bitte prüfen Sie Auftrag PN-00419-REV3 unter https://intern.beispiel.de/bericht mit Stefan Weber.",
                "de",
            ),
        ] {
            let report = identify_text(prose);
            assert_eq!(
                report.status,
                IdentificationStatus::Identified,
                "{prose}: {report:?}"
            );
            assert_eq!(report.detection.lang, expected, "{prose}: {report:?}");
        }
    }
}
