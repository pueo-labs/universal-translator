use ut_core::glossary::primary_lang;

/// SRX-inspired locale-aware sentence segmenter.
/// Handles European abbreviations (`z. B.`, `Abs.`, `Nr.`, `Dr.`, `e.g.`, `v.`), decimals/URLs,
/// and CJK terminal punctuation (`。！？`) keeping closing brackets (`」』）】`) attached!
pub fn segment_sentences_srx(text: &str, locale: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let lang = primary_lang(locale).to_ascii_lowercase();
    let chars: Vec<char> = text.chars().collect();
    let mut sentences = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];

        // CJK sentence-ending punctuation (no whitespace required; attach trailing closing quotes)
        if matches!(ch, '。' | '！' | '？' | '．') {
            let mut end = i + 1;
            while end < chars.len() && matches!(chars[end], '」' | '』' | '）' | '】' | '"' | '\'') {
                end += 1;
            }
            let seg: String = chars[start..end].iter().collect();
            if !seg.trim().is_empty() {
                sentences.push(seg.trim().to_string());
            }
            start = end;
            i = end;
            continue;
        }

        // Latin/Cyrillic terminal punctuation followed by whitespace + sentence start
        if matches!(ch, '.' | '!' | '?') {
            let mut end = i + 1;
            while end < chars.len() && matches!(chars[end], '"' | '\'' | ')' | ']' | '»' | '”') {
                end += 1;
            }
            let followed_by_ws = end < chars.len() && chars[end].is_whitespace();
            let at_end = end == chars.len();

            if at_end || (followed_by_ws && !is_non_breaking_abbrev(&chars[start..=i], &lang)) {
                // Don't split decimals like 3.14 or URLs like example.com
                let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
                let next_digit = i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
                if ch == '.' && prev_digit && next_digit {
                    i += 1;
                    continue;
                }
                let seg: String = chars[start..end].iter().collect();
                if !seg.trim().is_empty() {
                    sentences.push(seg.trim().to_string());
                }
                while end < chars.len() && chars[end].is_whitespace() {
                    end += 1;
                }
                start = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }

    if start < chars.len() {
        let rem: String = chars[start..].iter().collect();
        if !rem.trim().is_empty() {
            sentences.push(rem.trim().to_string());
        }
    }
    sentences
}

fn is_non_breaking_abbrev(slice_up_to_dot: &[char], lang: &str) -> bool {
    let s: String = slice_up_to_dot.iter().collect();
    let last_token = s
        .split_whitespace()
        .last()
        .unwrap_or("")
        .trim_start_matches(['(', '[', '"', '\'']);
    let lower = last_token.to_lowercase();

    // German / common European abbreviations & ordinal dates ("1. Januar")
    if lang == "de" {
        let de_abbrevs = [
            "z.", "b.", "bzw.", "abs.", "nr.", "dr.", "prof.", "art.", "ca.", "usw.", "inkl.",
            "zzgl.", "gem.", "lit.", "vgl.",
        ];
        if de_abbrevs.contains(&lower.as_str()) {
            return true;
        }
        // German ordinal number like "1." or "15."
        if let Some(num) = lower.strip_suffix('.') {
            if !num.is_empty() && num.len() <= 2 && num.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }

    let common = ["dr.", "mr.", "mrs.", "ms.", "prof.", "e.g.", "i.e.", "vs.", "v.", "no.", "fig.", "st."];
    common.contains(&lower.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srx_handles_german_abbreviations_and_japanese_quotes() {
        let de = "Gem. Art. 5 Abs. 1 gilt z. B. am 1. Januar eine Frist. Danach endet sie.";
        let segs = segment_sentences_srx(de, "de");
        assert_eq!(segs.len(), 2, "got: {segs:?}");

        let ja = "「これは最初の文です。」次の文が続きます。";
        let j_segs = segment_sentences_srx(ja, "ja");
        assert_eq!(j_segs, vec!["「これは最初の文です。」", "次の文が続きます。"]);
    }
}
