//! A review is local to one recording. Only publish complete batches. Each entry
//! is bound to a timed source and the exact translation settings that produced it.
use super::*;
use ut_audio::{Transcript, asr::TranscriptUnitKind as Kind};
use ut_core::ContentHash;

const LIMIT: u64 = 16 * 1024 * 1024;

fn check_size(size: usize) -> UtResult<()> {
    if size as u64 > LIMIT {
        return Err(UtError::UnsupportedInput {
            code: "TRANSCRIPT_TOO_LARGE".into(),
            message: "Transcript exceeds 16 MiB.".into(),
        });
    }
    Ok(())
}

pub fn load(path: &Path) -> UtResult<(Transcript, ContentHash)> {
    let f = File::open(path)?;
    if !f.metadata()?.is_file() {
        return Err(UtError::Usage("Choose a transcript file.".into()));
    }
    let mut bytes = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut bytes)?;
    check_size(bytes.len())?;
    let tr: Transcript = serde_json::from_slice(&bytes)?;
    tr.validate()?;
    Ok((tr, sha256_bytes(&bytes)))
}

pub fn encode(tr: &Transcript) -> UtResult<Vec<u8>> {
    tr.validate()?;
    let bytes = serde_json::to_vec_pretty(tr)?;
    check_size(bytes.len())?;
    Ok(bytes)
}

/// Propose a sentence boundary, then a word or grapheme boundary. The time
/// is only an estimate. The caller must confirm it before changing the track.
pub fn suggest_split(unit: &ut_audio::TranscriptUnit) -> UtResult<(String, String, u64)> {
    use unicode_segmentation::UnicodeSegmentation;
    let text = unit.text.trim();
    let span = unit.end_ms.saturating_sub(unit.start_ms);
    let count = text.graphemes(true).count();
    if unit.kind != Kind::Speech || span < 2 || count < 2 {
        return Err(UtError::Usage("Choose a longer speech caption.".into()));
    }
    let mut previous = "";
    let (n, (at, _)) = text
        .grapheme_indices(true)
        .enumerate()
        .filter(|(_, (_, g))| !g.trim().is_empty())
        .map(|pair| {
            let last = previous;
            previous = pair.1.1;
            (pair, last)
        })
        .skip(1)
        .min_by_key(|((i, (at, _)), last)| {
            let space = text[..*at].ends_with(char::is_whitespace);
            let sentence = "。？！؟।".contains(*last) || (space && ".?!".contains(*last));
            (!sentence, !space, (i * 2).abs_diff(count))
        })
        .map(|(p, _)| p)
        .ok_or_else(|| UtError::Usage("Choose two spoken phrases.".into()))?;
    let left = text[..at].trim_end();
    let right = &text[at..];
    let estimate = unit.start_ms + (span * n as u64 / count as u64).clamp(1, span - 1);
    // Consume each character once, even if an import supplies many word offsets.
    let mut remaining = left.chars().filter(|c| !c.is_whitespace()).peekable();
    'alignment: for pair in unit.words.windows(2) {
        for c in pair[0].text.chars().filter(|c| !c.is_whitespace()) {
            if remaining.next() != Some(c) {
                break 'alignment;
            }
        }
        if remaining.peek().is_none() {
            let boundary = pair[0].end_ms.midpoint(pair[1].start_ms);
            if pair[0].end_ms <= pair[1].start_ms
                && boundary > unit.start_ms
                && boundary < unit.end_ms
            {
                return Ok((left.into(), right.into(), boundary));
            }
        }
    }
    Ok((left.into(), right.into(), estimate))
}

/// Return a new validated transcript, leaving the old one available for undo.
pub fn split(
    tr: &Transcript,
    index: usize,
    left: &str,
    right: &str,
    time: u64,
) -> UtResult<Transcript> {
    use unicode_segmentation::UnicodeSegmentation;
    tr.validate()?;
    let unit = tr
        .units
        .get(index)
        .filter(|u| u.kind == Kind::Speech)
        .ok_or_else(|| UtError::Usage("Select a speech caption.".into()))?;
    if !(unit.start_ms < time && time < unit.end_ms) {
        return Err(UtError::Usage(format!(
            "Enter a time between {} and {} ms.",
            unit.start_ms, unit.end_ms
        )));
    }
    let left = left.trim();
    let right = right.trim();
    let text = unit.text.trim();
    if left.is_empty()
        || right.is_empty()
        || !text
            .strip_prefix(left)
            .is_some_and(|s| s.trim_start() == right)
        || !text.grapheme_indices(true).any(|(i, _)| i == left.len())
    {
        return Err(UtError::Usage(
            "Keep both phrases in order. Make text corrections before splitting.".into(),
        ));
    }
    let mut first = unit.clone();
    first.words.clear();
    first.confidence = 0.0;
    let mut second = first.clone();
    first.end_ms = time;
    first.text = left.into();
    second.id = ut_core::JobId::new().to_string();
    second.start_ms = time;
    second.text = right.into();
    let mut next = tr.clone();
    next.units.splice(index..=index, [first, second]);
    next.warnings.retain(|w| {
        w.code != ut_core::WarningCode::LowAsrConfidence
            || w.locator.as_ref().and_then(|l| l.timestamp_ms) != Some((unit.start_ms, unit.end_ms))
    });
    next.validate()?;
    Ok(next)
}

pub(super) fn check_demo(tr: &Transcript, backend: &str) -> UtResult<()> {
    if tr.demo && backend != "fake" && !backend.starts_with("fake:") {
        return Err(UtError::Usage(
            "These are demo captions. Transcribe the recording with a speech model or choose Demo."
                .into(),
        ));
    }
    Ok(())
}

pub(super) fn render(
    tr: &Transcript,
    texts: &[String],
    src: &str,
    tgt: &str,
    bilingual: bool,
    mode: SubtitleMode,
    ext: &str,
) -> UtResult<(String, Vec<Warning>)> {
    let fmt = match ext {
        "vtt" => SubtitleFormat::WebVtt,
        "srt" => SubtitleFormat::Srt,
        _ => return Err(UtError::Usage("Choose .vtt or .srt for subtitles.".into())),
    };
    let (source, target, mut warnings) = caption_turns(&tr.units, texts, src, tgt, bilingual, mode);
    warnings.extend(tr.warnings.clone());
    let out = if bilingual {
        emit_bilingual_subtitles(&source, &target, fmt).0
    } else if ext == "srt" {
        emit_srt(&target, true)
    } else {
        emit_webvtt(&target, true)
    };
    Ok((out, warnings))
}

#[derive(Clone)]
pub struct Settings {
    pub project: String,
    pub source: String,
    pub target: String,
    pub backend: String,
    pub glossary: Option<Glossary>,
    pub style: StyleProfile,
}

impl Settings {
    fn resolve(&self, tr: &Transcript) -> UtResult<(String, ContentHash)> {
        check_demo(tr, &self.backend)?;
        ut_core::validate_lang_code(&self.target, false)?;
        ut_core::validate_lang_code(&self.source, true)?;
        let source = if self.source.eq_ignore_ascii_case("auto") {
            let speech = tr
                .units
                .iter()
                .filter(|u| u.kind == Kind::Speech)
                .map(|u| u.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            ut_core::identify_text(&speech).source()?.to_owned()
        } else {
            self.source.clone()
        };
        let key = sha256_bytes(&serde_json::to_vec(&(
            &tr.recording_sha256,
            tr.duration_ms,
            tr.demo,
            &self.project,
            &self.source,
            &source,
            &self.target,
            &self.backend,
            &self.glossary,
            &self.style,
        ))?);
        Ok((source, key))
    }
}

#[derive(Clone)]
pub struct Line {
    fingerprint: ContentHash,
    pub text: String,
    pub warnings: Vec<Warning>,
}

#[derive(Default, Clone)]
pub struct Review {
    scope: Option<ContentHash>,
    lines: Vec<Line>,
    pub updated: usize,
    pub reused: usize,
}

fn fingerprint(unit: &ut_audio::TranscriptUnit) -> UtResult<ContentHash> {
    Ok(sha256_bytes(&serde_json::to_vec(unit)?))
}

impl Review {
    pub fn line(&self, index: usize) -> Option<&Line> {
        self.lines.get(index)
    }

    pub fn translate(
        &self,
        tr: &Transcript,
        settings: &Settings,
        session: &mut QuickSession,
        cancel: &CancelToken,
    ) -> UtResult<Self> {
        let worker = TranslateJobOptions::default_worker_exe();
        let mut glossary = settings.glossary.clone();
        let mut bind = settings.source.eq_ignore_ascii_case("auto");
        self.update(tr, settings, cancel, |src, text| {
            if bind && let Some(g) = glossary.as_mut() {
                g.bind_auto_source_locale(src);
                bind = false;
            }
            let out = session.translate(
                &settings.project,
                text,
                src,
                &settings.target,
                &settings.backend,
                &worker,
                glossary.as_ref(),
                &settings.style,
                cancel,
            )?;
            Ok((out.translation, out.warnings))
        })
    }

    fn update(
        &self,
        tr: &Transcript,
        settings: &Settings,
        cancel: &CancelToken,
        mut translate: impl FnMut(&str, &str) -> UtResult<(String, Vec<Warning>)>,
    ) -> UtResult<Self> {
        tr.validate()?;
        let (source, scope) = settings.resolve(tr)?;
        let mut next = Self {
            scope: Some(scope),
            ..Default::default()
        };
        let mut total = 0;
        let cache: std::collections::HashMap<_, _> = self
            .lines
            .iter()
            .map(|line| (&line.fingerprint, line))
            .collect();
        for u in &tr.units {
            if cancel.is_cancelled() {
                return Err(UtError::Cancelled);
            }
            let fingerprint = fingerprint(u)?;
            let (text, warnings) = match u.kind {
                Kind::Silence => (String::new(), vec![]),
                Kind::Inaudible => ("[inaudible]".into(), vec![]),
                Kind::Speech => {
                    if self.scope == next.scope
                        && let Some(saved) = cache.get(&fingerprint)
                    {
                        next.reused += 1;
                        (saved.text.clone(), saved.warnings.clone())
                    } else {
                        next.updated += 1;
                        let result = translate(&source, &u.text)?;
                        if result.0.trim().is_empty() {
                            return Err(UtError::Worker(
                                "An empty translation was returned. Retry the caption.".into(),
                            ));
                        }
                        result
                    }
                }
            };
            total += text.len();
            check_size(total)?;
            next.lines.push(Line {
                fingerprint,
                text,
                warnings,
            });
        }
        if cancel.is_cancelled() {
            return Err(UtError::Cancelled);
        }
        Ok(next)
    }

    pub fn export(
        &self,
        tr: &Transcript,
        settings: &Settings,
        bilingual: bool,
        mode: SubtitleMode,
        ext: &str,
    ) -> UtResult<(String, Vec<Warning>)> {
        tr.validate()?;
        let (source, scope) = settings.resolve(tr)?;
        if self.scope.as_ref() != Some(&scope)
            || self.lines.len() != tr.units.len()
            || tr
                .units
                .iter()
                .zip(&self.lines)
                .any(|(u, line)| fingerprint(u).ok().as_ref() != Some(&line.fingerprint))
        {
            return Err(UtError::Usage(
                "The captions or settings changed. Translate again to review the updated lines."
                    .into(),
            ));
        }
        let texts = self
            .lines
            .iter()
            .map(|l| l.text.clone())
            .collect::<Vec<_>>();
        let (out, mut warnings) =
            render(tr, &texts, &source, &settings.target, bilingual, mode, ext)?;
        warnings.extend(self.lines.iter().flat_map(|l| l.warnings.iter().cloned()));
        Ok((out, warnings))
    }
}

pub fn original(
    tr: &Transcript,
    mode: SubtitleMode,
    ext: &str,
) -> UtResult<(String, Vec<Warning>)> {
    tr.validate()?;
    let texts = tr
        .units
        .iter()
        .map(|u| {
            if u.kind == Kind::Inaudible {
                "[inaudible]".into()
            } else {
                u.text.clone()
            }
        })
        .collect::<Vec<_>>();
    render(
        tr,
        &texts,
        &tr.source_lang,
        &tr.source_lang,
        false,
        mode,
        ext,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ut_audio::asr::{TimedSpeech, transcript_from_speech};

    fn sample() -> Transcript {
        let rows = [
            (0, 60, "Mary"),
            (60, 700, "Hello!"),
            (800, 1100, ""),
            (1500, 2500, "Thank you."),
        ];
        transcript_from_speech(
            rows.into_iter()
                .map(|(start_ms, end_ms, text)| TimedSpeech {
                    start_ms,
                    end_ms,
                    text: text.into(),
                })
                .collect(),
            "en",
            2500,
        )
        .expect("fixture")
    }
    fn options() -> Settings {
        Settings {
            source: "en".into(),
            target: "de".into(),
            project: "room".into(),
            backend: "fake".into(),
            glossary: None,
            style: StyleProfile::default_for("de"),
        }
    }
    fn run(review: &Review, tr: &Transcript, options: &Settings) -> Review {
        review
            .update(tr, options, &CancelToken::new(), |_, text| {
                Ok((format!("Translated {text}"), vec![]))
            })
            .expect("updated")
    }

    #[test]
    fn splitting_reuses_shifted_translations_without_reusing_the_old_timing() {
        let mut tr = sample();
        tr.units[1].text = "Hello! Come in.".into();
        tr.units[1].speaker = Some("Alex".into());
        let old = run(&Review::default(), &tr, &options());
        let (a, b, time) = suggest_split(&tr.units[1]).expect("valid split fixture");
        assert_eq!((&*a, &*b), ("Hello!", "Come in."));
        let next = split(&tr, 1, &a, &b, time).expect("valid split fixture");
        assert!(
            old.export(&next, &options(), true, SubtitleMode::PreserveCues, "srt")
                .is_err()
        );
        let new = run(&old, &next, &options());
        assert_eq!((new.updated, new.reused), (2, 2));
        assert_eq!(next.units[1].start_ms, 60);
        assert_eq!(next.units[2].end_ms, 700);
        assert_eq!(next.units[2].speaker, tr.units[1].speaker);
        assert_eq!(next.units[3..], tr.units[2..]);
        let (vtt, _) = new
            .export(&next, &options(), true, SubtitleMode::PreserveCues, "vtt")
            .expect("valid split fixture");
        let cues = parse_webvtt(&vtt);
        assert_eq!(cues[1].end_ms, time);
        assert_eq!(cues[2].start_ms, time);
        assert_eq!(cues[2].lines[0], b);
    }

    #[test]
    fn suggest_the_gap_only_when_the_sound_and_words_align() {
        let mut unit = sample().units[1].clone();
        unit.text = "Hello! Wait.".into();
        unit.words = [("Hello!", 60, 210), ("Wait.", 250, 700)]
            .into_iter()
            .map(|(text, start_ms, end_ms)| ut_audio::asr::AsrWord {
                text: text.into(),
                start_ms,
                end_ms,
                speaker: None,
                confidence: 1.0,
            })
            .collect();
        assert_eq!(suggest_split(&unit).expect("word gap").2, 230);
        unit.words[0].text = "Hi!".into();
        assert_ne!(suggest_split(&unit).expect("fallback").2, 230);
    }

    #[test]
    fn only_split_inside_speech_without_losing_or_breaking_characters() {
        let mut tr = sample();
        for (index, a, b, t) in [
            (0, "M", "ary", 0),
            (0, "M", "ary", 60),
            (0, "M", "ry", 20),
            (0, "", "Mary", 30),
            (2, "a", "b", 900),
            (999, "A", "B", 1),
        ] {
            assert!(split(&tr, index, a, b, t).is_err());
        }
        tr.units[0].text = "A\u{301}字。明天".into();
        assert!(split(&tr, 0, "A", "\u{301}字。明天", 30).is_err());
        let (a, b, t) = suggest_split(&tr.units[0]).expect("valid split fixture");
        assert_eq!(&b, "明天");
        assert!(split(&tr, 0, &a, &b, t).is_ok());
        tr.units[0].text = "أهلا بك".into();
        assert_eq!(
            suggest_split(&tr.units[0]).expect("valid split fixture").1,
            "بك"
        );
        tr.units[0].end_ms = 1;
        assert!(suggest_split(&tr.units[0]).is_err());
    }

    #[test]
    fn one_change_reuses_only_unchanged_lines_and_scopes_to_effective_settings() {
        let mut tr = sample();
        let mut opts = options();
        let first = run(&Review::default(), &tr, &opts);
        assert_eq!((first.updated, first.reused), (3, 0));
        tr.units[0].text = "Mara".into();
        let once = first
            .update(&tr, &opts, &CancelToken::new(), |_, s| {
                assert_eq!(s, "Mara");
                Ok(("Mara corrected".into(), vec![]))
            })
            .expect("correction");
        assert_eq!((once.updated, once.reused), (1, 2));
        assert!(
            first
                .export(&tr, &opts, true, SubtitleMode::PreserveCues, "vtt")
                .is_err()
        );
        let (vtt, _) = once
            .export(&tr, &opts, true, SubtitleMode::ResegmentTurns, "vtt")
            .expect("review");
        let cues = parse_webvtt(&vtt);
        assert_eq!(cues.len(), 4);
        assert_eq!(cues[0].lines, ["Mara", "Mara corrected"]);
        assert_eq!(cues[2].lines, ["[inaudible]", "[inaudible]"]);
        assert_eq!(cues[3].start_ms, 1500);
        assert!(!vtt.contains("Mary"));
        assert_eq!(run(&once, &tr, &opts).updated, 0);
        for i in 0..6 {
            let mut other = opts.clone();
            match i {
                0 => other.target = "fr".into(),
                1 => other.project.push('2'),
                2 => other.backend = "fake:expand".into(),
                3 => other.source = "fr".into(),
                4 => other.glossary = Some(Glossary::default()),
                _ => other.style = StyleProfile::default_for("fr"),
            }
            assert_eq!(run(&once, &tr, &other).updated, 3);
            assert!(
                once.export(&tr, &other, false, SubtitleMode::PreserveCues, "srt")
                    .is_err()
            );
        }
        tr.recording_sha256 = Some(sha256_bytes(b"new recording"));
        assert_eq!(run(&once, &tr, &opts).updated, 3);
        tr.demo = true;
        opts.backend = "real".into();
        assert!(opts.resolve(&tr).is_err());
    }

    #[test]
    fn cancellation_and_failure_leave_last_complete_review_recoverable() {
        let tr = sample();
        let opts = options();
        let original = run(&Review::default(), &tr, &opts);
        let mut edited = tr.clone();
        edited.units[0].text = "Mara".into();
        edited.units[1].text = "Later".into();
        let token = CancelToken::new();
        assert!(
            original
                .update(&edited, &opts, &token, |_, s| if s == "Later" {
                    Err(UtError::Worker("failed".into()))
                } else {
                    Ok(("partial".into(), vec![]))
                })
                .is_err()
        );
        assert!(
            original
                .update(&edited, &opts, &token, |_, _| Ok((" ".into(), vec![])))
                .is_err()
        );
        assert!(matches!(
            original.update(&edited, &opts, &token, |_, _| {
                token.cancel();
                Ok(("partial".into(), vec![]))
            }),
            Err(UtError::Cancelled)
        ));
        assert_eq!(run(&original, &tr, &opts).updated, 0);
        assert_eq!(original.line(0).expect("original").text, "Translated Mary");
        assert!(
            original
                .export(&tr, &opts, false, SubtitleMode::PreserveCues, "wav")
                .is_err()
        );
    }

    #[test]
    fn plain_text_stays_inside_its_interval_even_for_very_short_cues() {
        let mut tr = sample();
        tr.units[0].text = "<b>Mary & Jo</b> --> ".repeat(12);
        tr.units[0].speaker = Some("A> <v Other".into());
        let review = Review::default()
            .update(&tr, &options(), &CancelToken::new(), |_, _| {
                Ok(("A\n\n00:00.000 --> 00:00.400\n<b>no</b>".into(), vec![]))
            })
            .expect("model");
        for ext in ["vtt", "srt"] {
            let (out, _) = review
                .export(&tr, &options(), false, SubtitleMode::PreserveCues, ext)
                .expect("safe");
            assert_eq!(out.matches("-->").count(), 4);
            assert!(!out.contains("<b>") && !out.contains("<v Other"));
            let (out, _) = original(&tr, SubtitleMode::ResegmentTurns, ext).expect("source");
            assert_eq!(out.matches("-->").count(), 4);
            let cues = if ext == "vtt" {
                parse_webvtt(&out)
            } else {
                parse_srt(&out)
            };
            assert_eq!(
                (cues[0].start_ms, cues[0].end_ms, cues[1].start_ms),
                (0, 60, 60)
            );
            assert!(cues[0].lines.join(" ").contains("<b>Mary & Jo</b>"));
        }
    }

    #[test]
    fn malformed_imports_fail_before_use_and_old_transcripts_still_open() {
        use ut_audio::AsrWord;
        let tr = sample();
        let path =
            std::env::temp_dir().join(format!("{}.ut-transcript.json", JobId::new().as_str()));
        let mut legacy = serde_json::to_value(&tr).expect("json");
        legacy.as_object_mut().expect("object").remove("demo");
        fs::write(&path, legacy.to_string()).expect("legacy");
        let (old, digest) = load(&path).expect("old");
        assert_eq!(old.units, tr.units);
        assert_eq!(digest, sha256_file(&path).expect("hash"));
        assert!(old.recording_sha256.is_none());
        for i in 0..11 {
            let mut bad = tr.clone();
            match i {
                0 => bad.units[1].id = tr.units[0].id.clone(),
                1 => bad.units[1].start_ms = 5,
                2 => bad.units[0].end_ms = 0,
                3 => bad.duration_ms = 1500,
                4 => bad.units[2].text = "hidden".into(),
                5 => bad.units[0].speaker = Some("speaker\n\ninjection".into()),
                6 => bad.units[0].confidence = 1.1,
                7 => bad.units[0].words.push(AsrWord {
                    text: "Mary".into(),
                    start_ms: 10,
                    end_ms: 2000,
                    confidence: 0.5,
                    speaker: None,
                }),
                8 => bad.recording_sha256 = Some(ContentHash("".into())),
                9 => bad.units[0].text = "\0".into(),
                _ => bad.units[3].text = "invented words".into(),
            }
            assert!(encode(&bad).is_err(), "case {i}");
            fs::write(&path, serde_json::to_vec(&bad).expect("serialize")).expect("write");
            assert!(load(&path).is_err());
            assert!(inspect_file(&path, &OoxmlPolicy::default()).is_err());
            assert!(identify_file(&path).is_err());
        }
        let mut overlap = tr;
        overlap.units[1].start_ms = 50;
        overlap.units[1].has_overlap = true;
        assert!(encode(&overlap).is_ok());
        File::create(&path)
            .expect("large")
            .set_len(LIMIT + 1)
            .expect("size");
        assert!(
            matches!(load(&path),Err(UtError::UnsupportedInput{code,..}) if code=="TRANSCRIPT_TOO_LARGE")
        );
        fs::remove_file(&path).expect("cleanup");
    }
}
