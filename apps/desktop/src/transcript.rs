use ut_audio::Transcript;
use ut_audio::asr::{TranscriptUnit, TranscriptUnitKind as Kind};

fn format_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    let rem = ms % 1000;
    format!("{mins:02}:{secs:02}.{rem:03}")
}

pub fn prefix(unit: &TranscriptUnit) -> String {
    format!(
        "[{} - {}] ",
        format_ms(unit.start_ms),
        format_ms(unit.end_ms)
    )
}

pub fn visible_text(unit: &TranscriptUnit) -> String {
    if unit.kind == Kind::Inaudible {
        return "[inaudible]".into();
    }
    unit.text.replace("\r\n", " ").replace(['\r', '\n'], " ")
}

#[cfg(test)]
pub fn format_transcript_text(tr: &Transcript) -> String {
    tr.units
        .iter()
        .filter(|u| u.kind != Kind::Silence)
        .map(|u| prefix(u) + &visible_text(u))
        .collect::<Vec<_>>()
        .join("\n")
}

// Validate the whole edit before touching any cue. Empty or missing rows must
// never shift a later correction to a different time or speaker.
pub fn apply_transcript_edits(tr: &mut Transcript, edited: &str) -> Result<(), String> {
    let mut rows = edited.lines().enumerate();
    let mut changes = Vec::new();
    for (index, unit) in tr
        .units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.kind != Kind::Silence)
    {
        let stamp = prefix(unit);
        let Some((n, row)) = rows.next() else {
            return Err(format!("Restore the missing line starting with {stamp}"));
        };
        let line = n + 1;
        let Some(text) = row.strip_prefix(&stamp) else {
            return Err(format!(
                "Line {line} must start with {stamp}Keep the original times and line order."
            ));
        };
        if text == visible_text(unit) {
            continue;
        }
        if unit.kind == Kind::Inaudible {
            return Err(format!("Restore [inaudible] on line {line}."));
        }
        if text.trim().is_empty() || text.contains('\r') {
            return Err(format!("Keep the spoken words on line {line}."));
        }
        changes.push((index, text));
    }
    if let Some((n, _)) = rows.next() {
        return Err(format!(
            "Remove the extra line at {}. Keep one line per timestamp.",
            n + 1
        ));
    }
    for (index, text) in changes {
        let unit = &mut tr.units[index];
        unit.text = text.into();
        // The recognizer's original word offsets no longer describe this line.
        unit.words.clear();
        unit.confidence = 0.0;
        tr.warnings.retain(|w| {
            w.code != ut_core::WarningCode::LowAsrConfidence
                || w.locator.as_ref().and_then(|l| l.timestamp_ms)
                    != Some((unit.start_ms, unit.end_ms))
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_audio::asr::AsrWord;

    fn sample() -> Transcript {
        let units = [Kind::Speech, Kind::Silence, Kind::Inaudible, Kind::Speech]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| {
                let start_ms = i as u64 * 1000;
                let end_ms = start_ms + 900;
                let text = ["Price [USD] 12", "", "", "Maria"][i].to_string();
                TranscriptUnit {
                    id: i.to_string(),
                    start_ms,
                    end_ms,
                    kind,
                    speaker: Some(i.to_string()),
                    has_overlap: false,
                    alternatives: Vec::new(),
                    confidence: 0.7,
                    words: if kind == Kind::Speech {
                        vec![AsrWord {
                            start_ms,
                            end_ms,
                            text: text.clone(),
                            confidence: 0.7,
                            speaker: None,
                        }]
                    } else {
                        Vec::new()
                    },
                    text,
                }
            })
            .collect();
        Transcript {
            recording_sha256: None,
            demo: false,
            source_lang: "en".into(),
            duration_ms: 4000,
            units,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn one_correction_survives_reopen_and_leaves_other_timestamps_intact() {
        let mut tr = sample();
        let original = tr.units.clone();
        let rows = format_transcript_text(&tr)
            .replace("Maria", "Mara")
            .replace('\n', "\r\n");
        apply_transcript_edits(&mut tr, &rows).unwrap();
        let reopened: Transcript =
            serde_json::from_slice(&serde_json::to_vec(&tr).unwrap()).unwrap();
        assert_eq!(reopened.units[..3], original[..3]);
        let last = &reopened.units[3];
        assert_eq!(
            (&*last.text, last.start_ms, last.speaker.as_deref()),
            ("Mara", 3000, Some("3"))
        );
        assert!(last.words.is_empty());
        assert_eq!(
            format_transcript_text(&reopened),
            rows.replace("\r\n", "\n")
        );
    }

    #[test]
    fn malformed_edits_never_reassign_a_caption_or_partially_apply() {
        let mut tr = sample();
        let original = tr.units.clone();
        let rows = format_transcript_text(&tr).replace("Price", "Cost");
        let lines: Vec<_> = rows.lines().collect();
        for bad in [
            lines[1..].join("\n"),
            lines[..2].join("\n"),
            lines.join("\n\n"),
            [lines[2], lines[1], lines[0]].join("\n"),
            rows.replace("Maria", " "),
            rows.replace("00:03.900", "00:03.800"),
            rows.replace("[inaudible]", "invented"),
            format!("{rows}\nextra"),
        ] {
            assert!(apply_transcript_edits(&mut tr, &bad).is_err());
            assert_eq!(tr.units, original);
        }
    }

    #[test]
    fn multiline_sources_round_trip_without_implicit_edits() {
        let mut tr = sample();
        tr.units[0].text = "First\r\nsecond\nthird".into();
        let before = tr.units.clone();
        let rows = format_transcript_text(&tr);
        assert_eq!(rows.lines().count(), 3);
        apply_transcript_edits(&mut tr, &rows).unwrap();
        assert_eq!(tr.units, before);
    }
}
