//! A bounded, non-executing preview. Byte ranges refer to the exact UTF-8 sample,
//! never to the bytes of a compressed archive. Script evidence is not a probability.
use crate::{DetectedLanguage, UtError, UtResult, detect_language, lang_detect::latin_scores};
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
    let mut detection = detect_language(text);
    let primary = counts
        .iter()
        .max_by_key(|(_, n)| **n)
        .map_or("unknown", |(s, _)| *s);
    let letters = counts.values().sum::<usize>();
    let mut mixed = counts
        .values()
        .filter(|n| **n >= 4 && **n * 10 >= letters)
        .count()
        > 1;
    let mut candidates = Vec::new();
    if primary == "Latin" {
        let scores = latin_scores(text);
        let peak = scores[0].1;
        candidates.extend(
            scores
                .iter()
                .filter(|(_, v)| *v >= 2.5 && *v >= 0.8 * peak)
                .map(|(lang, _)| lang.to_string()),
        );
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
    let mut local_labels = std::collections::BTreeSet::new();
    for span in &mut spans {
        if span.letters < 6 {
            continue;
        }
        let sample = &text[span.start..span.end];
        let local = detect_language(sample);
        if !local.low_confidence
            && local.script != "unknown"
            && !(local.lang == "en" && span.script != "Latin")
            && span.script != "Han"
        {
            // Distinct strong sentences can switch language without switching script.
            if span.script == "Latin" && span.letters >= 12 {
                let scores = latin_scores(sample);
                if scores[0].1 >= 6. && scores[0].1 - scores[1].1 >= 3. {
                    local_labels.insert(local.lang.clone());
                }
            }
            span.candidate = Some(local.lang);
        }
    }
    let switched = local_labels.len() > 1;
    mixed |= switched;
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
    if unsupported {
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
    let (status, evidence, action) = if letters < 4 {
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
        evidence: match outside_offer {
            Some(name) => {
                format!("The sample resembles {name}, which is outside the offered list.")
            }
            None => evidence.into(),
        },
        action: action.into(),
        target: None,
        pair_support: "unchecked",
        operation: "translate_text",
        container_evidence: Vec::new(),
    }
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
}
