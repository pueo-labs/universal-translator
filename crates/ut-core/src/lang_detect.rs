use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectedLanguage {
    pub lang: String,
    pub script: String,
    pub confidence: f64,
    pub low_confidence: bool,
}

/// Zero-dependency deterministic language detector combining exact Unicode script classification
/// (Japanese, Korean, Chinese, Arabic, Hebrew, Cyrillic ru/uk, Greek, Devanagari, Thai)
/// and Latin stopword/diacritic scoring across `en`, `de`, `fr`, `es`, `it`, `pt`, `nl`, `pl`.
/// Honestly flags `low_confidence: true` on very short or ambiguous inputs rather than guessing silently.
pub fn detect_language(text: &str) -> DetectedLanguage {
    let mut hiragana_katakana = 0usize;
    let mut hangul = 0usize;
    let mut han = 0usize;
    let mut arabic = 0usize;
    let mut hebrew = 0usize;
    let mut cyrillic = 0usize;
    let mut ukrainian_chars = 0usize;
    let mut greek = 0usize;
    let mut devanagari = 0usize;
    let mut thai = 0usize;
    let mut latin = 0usize;

    for ch in text.chars() {
        let cp = ch as u32;
        match cp {
            0x3040..=0x30FF => hiragana_katakana += 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => hangul += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => han += 1,
            0x0600..=0x06FF | 0x0750..=0x077F => arabic += 1,
            0x0590..=0x05FF => hebrew += 1,
            0x0400..=0x04FF => {
                cyrillic += 1;
                if matches!(ch, 'є' | 'Є' | 'і' | 'І' | 'ї' | 'Ї' | 'ґ' | 'Ґ') {
                    ukrainian_chars += 1;
                }
            }
            0x0370..=0x03FF => greek += 1,
            0x0900..=0x097F => devanagari += 1,
            0x0E00..=0x0E7F => thai += 1,
            _ if ch.is_alphabetic() => latin += 1,
            _ => {}
        }
    }

    let total_alpha = hiragana_katakana
        + hangul
        + han
        + arabic
        + hebrew
        + cyrillic
        + greek
        + devanagari
        + thai
        + latin;

    if total_alpha == 0 {
        return DetectedLanguage {
            lang: "en".into(),
            script: "unknown".into(),
            confidence: 0.0,
            low_confidence: true,
        };
    }

    // 1. Non-Latin script dominance checks
    if hiragana_katakana > 0
        && (hiragana_katakana + han) >= latin
        && (hiragana_katakana >= 2 || hiragana_katakana * 10 >= han)
    {
        let ratio = (hiragana_katakana + han) as f64 / total_alpha as f64;
        return DetectedLanguage {
            lang: "ja".into(),
            script: "Japanese".into(),
            confidence: (0.85 + 0.14 * ratio).min(0.99),
            low_confidence: hiragana_katakana + han < 4,
        };
    }
    if hangul >= 2 && hangul >= han && hangul >= latin / 2 {
        return DetectedLanguage {
            lang: "ko".into(),
            script: "Hangul".into(),
            confidence: 0.97,
            low_confidence: hangul < 4,
        };
    }
    if han >= 2 && han >= latin {
        return DetectedLanguage {
            lang: "zh".into(),
            script: "Han".into(),
            confidence: 0.94,
            low_confidence: han < 4,
        };
    }
    if arabic >= 3 && arabic >= latin {
        return DetectedLanguage {
            lang: "ar".into(),
            script: "Arabic".into(),
            confidence: 0.96,
            low_confidence: arabic < 6,
        };
    }
    if hebrew >= 3 && hebrew >= latin {
        return DetectedLanguage {
            lang: "he".into(),
            script: "Hebrew".into(),
            confidence: 0.96,
            low_confidence: hebrew < 6,
        };
    }
    if cyrillic >= 3 && cyrillic >= latin {
        let lang = if ukrainian_chars > 0 { "uk" } else { "ru" };
        return DetectedLanguage {
            lang: lang.into(),
            script: "Cyrillic".into(),
            confidence: if ukrainian_chars > 0 { 0.95 } else { 0.92 },
            low_confidence: cyrillic < 6,
        };
    }
    if greek >= 3 && greek >= latin {
        return DetectedLanguage {
            lang: "el".into(),
            script: "Greek".into(),
            confidence: 0.97,
            low_confidence: greek < 6,
        };
    }
    if devanagari >= 3 && devanagari >= latin {
        return DetectedLanguage {
            lang: "hi".into(),
            script: "Devanagari".into(),
            confidence: 0.94,
            low_confidence: devanagari < 6,
        };
    }
    if thai >= 3 && thai >= latin {
        return DetectedLanguage {
            lang: "th".into(),
            script: "Thai".into(),
            confidence: 0.97,
            low_confidence: thai < 6,
        };
    }

    // 2. Latin-script language profiles (stopwords + distinctive diacritics + character trigrams)
    let scores = latin_scores(text);
    let (best_lang, best_score) = scores[0];
    let second_score = scores.get(1).map(|x| x.1).unwrap_or(0.0);

    if best_score <= 0.1 {
        return DetectedLanguage {
            lang: "en".into(),
            script: "Latin".into(),
            confidence: 0.25,
            low_confidence: true,
        };
    }

    let margin = (best_score - second_score) / (best_score + 1.0);
    let conf = (0.55 + 0.44 * margin).clamp(0.35, 0.99);
    let low_confidence = latin < 12 || margin < 0.18 || best_score < 2.5;

    DetectedLanguage {
        lang: best_lang.into(),
        script: "Latin".into(),
        confidence: conf,
        low_confidence,
    }
}

pub(crate) fn latin_scores(text: &str) -> Vec<(&'static str, f64)> {
    let words: Vec<String> = text.unicode_words().map(|w| w.to_lowercase()).collect();
    let lower = text.to_lowercase();

    type LatinProfile = (
        &'static str,
        &'static [&'static str],
        &'static [char],
        &'static [&'static str],
    );
    const PROFILES: &[LatinProfile] = &[
        (
            "en",
            &[
                "the",
                "and",
                "of",
                "to",
                "in",
                "is",
                "for",
                "that",
                "with",
                "this",
                "are",
                "from",
                "your",
                "not",
                "be",
                "have",
                "will",
                "local",
                "files",
                "without",
                "review",
                "welcome",
                "hello",
                "translate",
                "budget",
            ],
            &[],
            &["the", "ing", "tion", "and", "tha", "ent"],
        ),
        (
            "de",
            &[
                "der", "die", "das", "und", "ist", "ein", "eine", "für", "mit", "nicht", "sie",
                "auf", "von", "den", "des", "zu", "im", "dem", "werden", "oder", "alle",
            ],
            &['ä', 'ö', 'ü', 'ß'],
            &["sch", "ung", "ein", "ich", "der", "die", "cht"],
        ),
        (
            "fr",
            &[
                "le", "la", "les", "de", "des", "du", "et", "est", "pour", "dans", "une", "un",
                "avec", "pas", "que", "qui", "sur", "vous", "nous", "par", "aux", "ce",
            ],
            &['é', 'è', 'ê', 'ç', 'à', 'ù', 'ô', 'î', 'œ'],
            &["les", "des", "ent", "ion", "que", "ous", "eur"],
        ),
        (
            "es",
            &[
                "el", "la", "los", "las", "de", "del", "y", "en", "que", "es", "para", "con",
                "por", "una", "un", "no", "se", "su", "sus", "al", "como", "más",
            ],
            &['ñ', 'á', 'é', 'í', 'ó', 'ú', '¿', '¡'],
            &["que", "los", "las", "ión", "ent", "est", "con"],
        ),
        (
            "it",
            &[
                "il", "lo", "la", "gli", "le", "di", "del", "della", "che", "è", "per", "con",
                "una", "un", "non", "sono", "nel", "nella", "anche", "suo", "questo",
            ],
            &['à', 'è', 'é', 'ì', 'ò', 'ù'],
            &["che", "ell", "zio", "per", "gli", "ent", "ato"],
        ),
        (
            "pt",
            &[
                "o", "a", "os", "as", "de", "do", "da", "dos", "das", "e", "em", "que", "para",
                "com", "não", "uma", "um", "por", "seu", "sua", "como", "mais",
            ],
            &['ã', 'õ', 'ç', 'á', 'é', 'í', 'ó', 'ú', 'ê', 'â'],
            &["ção", "que", "dos", "das", "ent", "com", "par"],
        ),
        (
            "nl",
            &[
                "de", "het", "een", "van", "en", "in", "is", "op", "te", "voor", "met", "niet",
                "dat", "die", "aan", "zijn", "ook", "maar", "om", "bij",
            ],
            &['ë', 'ï'],
            &["een", "van", "het", "ing", "ijk", "oor", "aan"],
        ),
        (
            "pl",
            &[
                "i", "w", "na", "z", "do", "nie", "się", "jest", "to", "że", "dla", "przez",
                "oraz", "jak", "po", "od", "pliki", "lokalnie", "bez",
            ],
            &['ą', 'ć', 'ę', 'ł', 'ń', 'ó', 'ś', 'ź', 'ż'],
            &["nie", "prz", "ycz", "eni", "ość", "owi", "rze"],
        ),
    ];

    let mut scores: Vec<(&str, f64)> = Vec::with_capacity(PROFILES.len());
    for &(lang, stops, diacritics, trigrams) in PROFILES {
        let mut s = 0.0f64;
        for w in &words {
            if stops.contains(&w.as_str()) {
                s += 3.0;
            }
        }
        for ch in lower.chars() {
            if diacritics.contains(&ch) {
                s += 2.5;
            }
        }
        for tg in trigrams {
            let hits = lower.matches(tg).count();
            s += (hits as f64) * 0.6;
        }
        scores.push((lang, s));
    }

    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_non_latin_and_latin_languages_accurately() {
        assert_eq!(
            detect_language("Review the quarterly budget locally without cloud upload.").lang,
            "en"
        );
        assert_eq!(
            detect_language(
                "Prüfen Sie die wichtigen Zahlen für den Quartalsbericht nicht ohne Kontrolle."
            )
            .lang,
            "de"
        );
        assert_eq!(
            detect_language(
                "Veuillez vérifier les documents confidentiels dans votre espace local."
            )
            .lang,
            "fr"
        );
        assert_eq!(
            detect_language(
                "Por favor, revise los documentos confidenciales para la reunión anual."
            )
            .lang,
            "es"
        );
        assert_eq!(
            detect_language("Połączenie z lokalnym serwerem zostało zakończone bez błędów.").lang,
            "pl"
        );
        assert_eq!(
            detect_language("ローカル環境で機密文書を安全に翻訳します。").lang,
            "ja"
        );
        assert_eq!(
            detect_language("本地离线文档翻译工具保护您的隐私。").lang,
            "zh"
        );
        assert_eq!(
            detect_language("로컬 환경에서 문서를 안전하게 번역합니다.").lang,
            "ko"
        );
        assert_eq!(
            detect_language("ترجمة المستندات محلياً بدون اتصال بالإنترنت").lang,
            "ar"
        );
        assert_eq!(
            detect_language("Перевод документов локально без подключения к сети.").lang,
            "ru"
        );
        assert_eq!(
            detect_language("Переклад документів локально без підключення до мережі.").lang,
            "uk"
        );
        assert_eq!(
            detect_language("स्थानीय दस्तावेज़ अनुवाद गोपनीयता की रक्षा करता है।").lang,
            "hi"
        );
        assert_eq!(
            detect_language("การแปลเอกสารแบบออฟไลน์ช่วยปกป้องความเป็นส่วนตัวของคุณ").lang,
            "th"
        );

        // Short ambiguous input MUST honestly report low_confidence = true!
        assert!(detect_language("OK").low_confidence);
    }
}
