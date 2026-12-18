// Keep human labels separate from the exact tags sent to backends and presets.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Detect language"),
    ("ar", "Arabic"),
    ("bn", "Bengali"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("zh", "Chinese"),
    ("zh-Hans", "Chinese (Simplified)"),
    ("zh-Hant", "Chinese (Traditional)"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("et", "Estonian"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("fr-CA", "French (Canada)"),
    ("de", "German"),
    ("el", "Greek"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("ms", "Malay"),
    ("no", "Norwegian"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("es", "Spanish"),
    ("sw", "Swahili"),
    ("sv", "Swedish"),
    ("ta", "Tamil"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("vi", "Vietnamese"),
];

/// Only a configured name may be inserted into the Hy prompt. An unknown
/// custom tag is safe to display but must not be interpolated as an instruction.
pub fn hy_target(tag: &str) -> crate::UtResult<&'static str> {
    LANGUAGES
        .iter()
        .copied()
        .find(|(code, _)| *code != "auto" && code.eq_ignore_ascii_case(tag))
        .map(|(_, name)| name)
        .ok_or_else(|| crate::UtError::Usage("Choose a configured Hy-MT3 target language.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn specialist_names_are_explicit() {
        for &(code, name) in LANGUAGES {
            if code != "auto" {
                assert_eq!(hy_target(&code.to_uppercase()).expect("configured"), name);
            }
        }
        for code in ["", "auto", "AUTO", "custom", "fr\nEN"] {
            assert!(hy_target(code).is_err());
        }
        assert_ne!(
            hy_target("fr").expect("French"),
            hy_target("fr-ca").expect("Canadian French")
        );
    }
}
