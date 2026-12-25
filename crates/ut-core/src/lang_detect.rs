use serde::{Deserialize, Serialize};

#[path = "conformal_id.rs"]
pub mod conformal_id;

pub use conformal_id::{
    CodeSwitchSpan, ConformalPrediction, conformal_predict, conformal_predict_alpha,
    detect_romanization, segment_code_switches,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectedLanguage {
    pub lang: String,
    pub script: String,
    pub confidence: f64,
    pub low_confidence: bool,
}

/// Zero-dependency deterministic language detector combining exact Unicode script classification
/// (Japanese, Korean, Chinese, Arabic, Hebrew, Cyrillic ru/uk, Greek, Devanagari, Thai)
/// and Latin profiles based on common words, spelling and affixes. The confidence
/// score describes separation among available profiles, not a calibrated probability.
/// Use `identify_text` for routing, including mixed and unsupported inputs.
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

    // 2. Latin-script romanization check and conformal 2-4-gram + function-word scorer
    if conformal_id::detect_romanization(text).is_some() {
        return DetectedLanguage {
            lang: "und".into(),
            script: "Latin".into(),
            confidence: 0.12,
            low_confidence: true,
        };
    }

    let conformal = conformal_id::conformal_predict(text);
    let scores = latin_scores(text);
    let (best_lang, best_score) = scores[0];
    let second_score = scores.get(1).map(|x| x.1).unwrap_or(0.0);

    if best_score <= 0.1 || conformal.is_ood {
        return DetectedLanguage {
            lang: "en".into(),
            script: "Latin".into(),
            confidence: 0.25,
            low_confidence: true,
        };
    }

    let margin = (best_score - second_score) / (best_score + 1.0);
    let conf = (0.55 + 0.44 * margin.max(conformal.nonconformity_gap)).clamp(0.35, 0.99);
    // One common word, OOD energy, or non-singleton conformal set cannot authorize automatic translation.
    let low_confidence = latin < 12
        || conformal.prediction_set.len() != 1
        || (margin < 0.16 && conformal.nonconformity_gap < 0.20)
        || best_score < 2.2;

    DetectedLanguage {
        lang: best_lang.into(),
        script: "Latin".into(),
        confidence: conf,
        low_confidence,
    }
}

pub(crate) fn latin_scores(text: &str) -> Vec<(&'static str, f64)> {
    conformal_id::latin_log_scores(text)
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

    #[test]
    fn distinguishes_spanish_nordic_neighbors_and_withholds_short_inputs() {
        let es = detect_language(
            "El gobierno anunció hoy que el proyecto sobre vivienda tendrá más recursos después de la votación.",
        );
        assert_eq!(es.lang, "es");
        assert!(!es.low_confidence);

        let ca = detect_language(
            "El govern va explicar que aquest projecte també millorarà els serveis públics després de l'estiu.",
        );
        assert_eq!(ca.lang, "ca");
        assert!(!ca.low_confidence);

        let pt = detect_language(
            "O governo afirmou também que não haverá alteração nas metas económicas até ao final deste ano.",
        );
        assert_eq!(pt.lang, "pt");
        assert!(!pt.low_confidence);

        let da = detect_language(
            "Det danske samfund har meget arbejde tilbage efter at regeringen og Folketinget blev enige om forslaget.",
        );
        assert_eq!(da.lang, "da");
        assert!(!da.low_confidence);

        let no = detect_language(
            "Det norske samfunn har mye arbeid tilbake etter at regjeringen ble enig med flere partier i Oslo.",
        );
        assert_eq!(no.lang, "no");
        assert!(!no.low_confidence);

        let sv = detect_language(
            "Regeringen föreslog också att alla skolor får bättre resurser före sommaren för sina elever.",
        );
        assert_eq!(sv.lang, "sv");
        assert!(!sv.low_confidence);

        assert!(detect_language("NYE").low_confidence);
        assert!(detect_language("mar7aba ya 7abibi").low_confidence);
        assert!(detect_language("nǐ hǎo, zhōngguó").low_confidence);
        assert!(detect_language("Watashi wa nihongo wo benkyou shite imasu.").low_confidence);
    }
}
