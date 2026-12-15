# Roadmap

The [vision](VISION.md) is a local translator for real work: bring in text, an editable file or an audio clip and leave with a faithful, usable result. Preserve the original, keep structure and timing where they matter, and tell the user what needs attention. The model is interchangeable infrastructure, not a milestone in itself. Each wave earns its file, language, and platform claims separately.

## 0. Prove the package survives

Start with small synthetic DOCX and PPTX fixtures. Inspect files locally and round-trip with a deterministic fake translator. Preserve unchanged package parts by content, original bytes on disk, relationships, styles, embedded images, numbering, and notes policy. Bound XML/ZIP reads; do not execute content, follow external relationships, or expand unsupported data. Explicitly warn or refuse on password protection, macros, digital signatures, tracked changes, equations or diagrams until supported. Do not let a translated payload inject markup.

Translate whole logical segments with protected placeholders for styles/links rather than ask the model to translate each formatting run separately. Report unmatched placeholders rather than silently dropping them. Expose coverage and exact skipped locators. Test mixed bold/link runs, table text, placeholder/field controls, an English-to-German expansion in a tight slide box, and later RTL/CJK fonts. Do not silently shrink text. Rendering checks detect overflow and clipping separately from XML structure. Only claim editors actually tested, starting with one available editor and recording any Office/LibreOffice differences.

## 1. Deliver the first editable translation

Open a real Word document or PowerPoint deck, choose a language, and get back an editable copy that preserves the original's meaning and useful structure. Show an actionable list of skipped text, overflow, and unresolved terms, with links back to the affected locations. Prove the result in a named editor: the copy opens, can still be edited, and the source remains unchanged. Use an explicit local route and a separate atomic copy; collisions and cancellation leave existing files intact. Bring the same contract to the desktop and then to audio: editable transcript, translated subtitles, intact timestamps.

## 2. Native desktop and batch parity

macOS, Windows, Linux. Choose a Rust UI toolkit only after testing drag/drop, file chooser, keyboard and screen-reader flow. Share CLI job IDs, progress, output policies and receipt schema. Start with queue, cancel/retry, side-by-side preview, overflow indicators and “open output folder.” Qualify install → translate → recover with an actual package on each claimed platform. A portable skill can teach the installed CLI later; plugin/MCP only if a named host needs it.

## 3. Audio clips and subtitles

Reuse local transcription patterns from Scribe. Start with WAV, segment timings and editable source transcript; add codecs when needed. For arbitrary targets use transcription then text translation; do not assume an ASR engine's direct translation supports every target. Verify subtitle timing, speaker labels when available, numeric/name fidelity, and preservation of silence. Export source + translated transcript/SRT/WebVTT. Later optional stock-voice previews and consented dubbing with no hidden cloning, not live meetings by default.

## 4. Earn wider format support

TXT/Markdown and subtitle files; then XLSX strings without changing formulas, and PDF/OCR as a separate fidelity tier. Add glossary import/export, formality controls, local translation memory and explicit language coverage. Live speech and document features inspired by DeepL are independent milestones, not parity claims.

## 5. Earn the review and everyday workflow

Add source-linked segment review and selective retry before adding model-only scores. Test a revised deck where an approved passage moves, one term changes, and one box overflows; only the affected segments should reopen. Earn approved project memory and portable glossary export without silent cross-project reuse. Then evaluate opt-in screenshot/selection shortcuts, offline language packs, and a short, real two-way conversation. Live speech, dubbing and host integrations remain separate opt-in milestones.

## Parallel research: First Contact

Prove that two parties with no shared lexicon can build one useful exchange. Start with an offline synthetic symbol-and-tone game: grounded examples, a question that resolves ambiguity, a held-out combination and a correction that survives restart. Then qualify spoken and visual/sign/gesture modes independently. Keep the model replaceable and local session evidence portable. This is a core long-term capability, not a gate on the editable-document release. See [design and acceptance](docs/first-contact.md).

## Supporting research

[Model evaluation](docs/index-translate-evaluation.md) ([#2](https://github.com/pueo-labs/universal-translator/issues/2)) is an implementation check. Run comparisons only when they help choose a backend for a user task; do not use model size or benchmark rank as product acceptance.

## References

- [DeepL document translation](https://developers.deepl.com/api-reference/document/upload-and-translate-a-document), product reference only.
- [Microsoft WordprocessingML structure](https://learn.microsoft.com/en-us/office/open-xml/word/structure-of-a-wordprocessingml-document) and [Open XML package parts](https://learn.microsoft.com/en-us/office/open-xml/general/how-to-copy-the-contents-of-an-open-xml-package-part-to-a-document-part-in-a-dif).
- [Whisper.cpp CLI](https://github.com/ggml-org/whisper.cpp) is an ASR candidate, not a bundled dependency.

See [the translation product landscape](docs/translation-product-landscape.md) for the documented market capabilities, intentional non-goals and proof criteria by feature.
