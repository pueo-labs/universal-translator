# Universal Translator: Vision

**Build the best universal translator ever made.**

For an everyday task, make language the only thing that has to change. At first contact, help two parties learn enough to understand each other. The standard is what people can actually read, use or communicate, not a language count, a particular model, or a benchmark trophy.

Open a document, clip, image, or passage in a language you don't read. Get something you can use, edit, or share in a language you do, without surrendering the original or sending it to a service. Know what translated cleanly, and where your judgment still matters.

Universal Translator is a private, local-first workspace for reading, translating and communicating across languages. It should be delightful for one sentence and dependable for a folder of documents. “Universal” is the direction, not a claim that every format, language or device already works.

## The experience to beat

Drop an editable deck into the app. Pick a language and a project glossary. Get an editable deck back with the same layout and styling where possible. If German expands past a text box, a chart label lives in an image, or a glossary entry is ambiguous, the app names the slide and shows the original beside the proposed fix. Correct the term once, apply it to matching passages deliberately, and retranslate only what changed. The original never moves. The CLI can do the same job, with the same warnings and result.

Drop in a recorded clip. Read an editable, timestamped transcript beside the translation and click a segment to hear its source. Correct a name once, update the affected subtitles, and export either language or both. If the speaker was inaudible, the app marks it rather than writing something that sounds plausible. A spoken version is optional and labeled as synthesized.

## The tool you’d want on first contact

Like Grace and Rocky in *Project Hail Mary*, two parties should be able to start with no shared language and build one useful exchange at a time. Capture or import an unfamiliar word, glyph, tone, sign or gesture alongside what happened. Offer more than one possible meaning, propose an example that distinguishes them, and let each party correct the record. Grow from agreed signals to new combinations, without requiring a vendor to add the language or the app to train a new foundation model.

What makes this useful is not a confident answer to an unknowable recording. It’s knowing what has actually been established, staying honest about uncertainty, and making the next exchange easier. Keep the evidence, vocabulary and corrections in a portable local session that survives swapping models. [First Contact](docs/first-contact.md) specifies the first proof.

## The bar: DeepL-class quality, without sending the work away

“Better” must mean something the project can test. For each supported language pair and task, compare a pinned local model against a strong local baseline and a legitimately available DeepL reference on the same public or synthetic inputs. No private files go to a comparison service, no paid run without explicit approval, and no “beats DeepL” claim when a comparable reference is unavailable. Report the language, register, format, model, hardware and evaluation date. Score meaning and errors blind where feasible, and keep layout, terminology, privacy, time to a usable result and recovery separate. A local workflow may be better to use without being the more fluent translator for every language.

Use varied workloads rather than tuning only for a polished demo: a slide deck, a document with product terminology, a correspondence with the wrong register, an app string with placeholders, and a short noisy conversation. Build on one translation and review engine, not separate apps for every use. Generality is earned by the work that survives round-trip and review.

## What belongs here

| Capability | Direction |
|---|---|
| **Quick translation** | Paste, select, or drop text. Detect language with a clear override, choose region and formality where supported, compare alternatives in context, then copy or export. Add an explicit keyboard shortcut and source-linked word or phrase explanations once the basics feel instant. No background clipboard capture. |
| **Editable documents** | DOCX and PPTX first; then plain text, Markdown, HTML, subtitles, safe spreadsheet strings, and localization formats where the same engine protects variables, tags, keys, and plurals. Earn PDF, scans, screenshots and OCR separately as a reading/overlay or conversion tier rather than claiming OOXML editability. Keep formulas, links, layout, styles, reading order and accessibility metadata within a documented support profile. State which parts weren’t handled rather than calling a partial job complete. |
| **Audio and speech** | Local clip transcription, text translation, bilingual subtitles, and audio-linked review. Later optional stock/consented speech and dubbing with timing controls. Consider live two-way translation only once latency, interruption, language switching, and privacy work on real devices. Live meetings and hosted integrations are not prerequisites. |
| **Terminology and repeat work** | A glossary for required terms, a separate approved translation memory, do-not-translate rules, and clear register controls. Named, portable project presets. Reuse approved segments only when language, project, meaning and surrounding context still match; distinguish fuzzy suggestions from approved text. Optional polishing is a separate change the user can reject. |
| **Review and delivery** | Side-by-side source and target, click from any warning to the slide, paragraph or timestamp, selectively retry, and export a clean copy plus an optional receipt. Batch jobs can pause and resume without redoing finished work. Same meaning and output rules in the native desktop app and the CLI. |

## Where we can be better

- **Keep the edit local.** Every job names the model and where it will run. Local operation works with network denied once the chosen models are installed. No account, telemetry, automatic downloads, paid fallback, or hidden provider switch. Model installation is its own explicit action. Local projects, history and translation memory are owned, portable and deletable; no text is retained across projects by default.
- **Make coverage and uncertainty useful.** Distinguish translated, intentionally unchanged, skipped, suspicious and inaccessible content. Warn about detectable issues, not a single confidence number that looks like a guarantee. Meaning, terminology, formatting, layout, timing and completion are separate checks. Whether polished or rough, a translation cannot quietly change a number, name, date, unit or negation without a reviewable signal from the checks we actually support.
- **Fix one thing without starting over.** After an interrupted job or a source revision, preserve approved work and recheck affected segments. Align by stable source identity and surrounding context, not position alone. A changed glossary, model, source, or style has a visible impact on what can be reused. No silent overwrite and no invisible use of an old translation.
- **Know what each device can do.** Show supported language pairs and file/media modes per model and platform. Prefer a small local model when it does the job; offer a larger local option when quality warrants it. CPU-only is a legitimate target to measure, not a promise for every model. No quiet pivot via a third language.

## Engineering and proof

One primary Rust codebase. An optional backend can live outside the shipped app, but neither the core CLI nor desktop should need Python, a managed server, or a particular provider. Use maintained libraries when they are safer than writing codecs, archive parsers or cryptography ourselves. Ship native macOS, Windows and Linux packages only as they are qualified. A portable skill can teach the CLI, and a thin plugin can package it if a named harness needs it. Neither gets extra authority to send content or start jobs.

Measure against strong references, including bilingual fixtures checked by people who know the language. Prove a supported deck opens and edits normally in named editors, not just that its ZIP parses. Exercise a long or right-to-left translation, protected identifiers, a changed glossary, a partial job and an offline missing-model case. For audio, check transcription, translation, segment timing and intelligibility independently. Track time to first useful output, not just tokens per second.

The reversible DOCX/PPTX round trip established the first milestone and now anchors a broader local-first workspace. The [roadmap](ROADMAP.md) separates completed, verified foundations from future waves; the [product landscape](docs/translation-product-landscape.md) explains which outside ideas are worth borrowing. We are not trying to become a full Office editor, DAW, enterprise portal, meeting platform or hosted translation marketplace.
