# Translation product landscape

Reviewed 2026-12-15. This is a capability map, not a provider benchmark, endorsement, or claim of shipped support. Available languages, file formats, plans, APIs and client features differ. Use plan-neutral references rather than copying limits or marketing claims into our contract.

## DeepL capability map

| Surface | Documented capabilities | Product decision for Universal Translator |
|---|---|---|
| [Translator](https://support.deepl.com/hc/en-us/articles/360019924399-About-DeepL-Translator) | Paste text, detect source language, dictionary, alternative wording, saved translations; web, macOS/Windows desktop and iOS/Android. [History](https://support.deepl.com/hc/en-us/articles/5873890995100-About-the-translation-history-feature) and [alternatives](https://support.deepl.com/hc/en-us/articles/4407359201938-Select-alternatives) have client/feature limits. | Desktop paste/compare/copy with explicit region and formality where supported. Local history opt-in and clearable. Alternatives must remain tied to the selected source segment; don't invent a dictionary. |
| [Document API](https://developers.deepl.com/api-reference/document/upload-and-translate-a-document) | Upload, poll, retrieve; formats include DOCX/PPTX/XLSX/XLSM, PDF, ODT/RTF, HTML/TXT/Markdown, XLIFF, SRT/WebVTT, IDML/MIF/DITA/SCORM, XML/JSON/YAML, properties/strings/RESX and JPEG/PNG. Format availability here is API-specific. | Editable DOCX/PPTX, formula-safe XLSX, Markdown, HTML, SRX plain text, subtitles, and core localization resources (`.po`, `.xcstrings`, Android XML, `.ftl`, `.mf2`, `.arb`, XLIFF 2.2) are shipped. PDF/OCR and image text stay separate Wave 6 fidelity tiers. Preserve formulas and non-translatable keys, variables, markup and cue times. No macro-enabled or specialist format commitment. |
| [Customization](https://www.deepl.com/en/products/translator) and [translation memory](https://support.deepl.com/hc/en-us/articles/32428657009180-Generate-a-translation-memory-from-translated-files) | Glossaries, style rules/profiles, formality, translation memory, and creation from past bilingual work or TMX import. | Glossary rules are strictly separate from approved bilingual memory and portable project presets (`*.ut-preset.json`). Shipped: CSV/TBX-Basic glossaries with DNT/forbidden terms, `glossary diff`, formality controls, and reviewed TMX 1.4b import/export with provenance badging; an old/other-project match never silently overrides an explicit term. |
| [Flows](https://support.deepl.com/hc/en-us/articles/26182761363612-About-translation-flows-in-DeepL) and [quality evaluation](https://support.deepl.com/hc/en-us/articles/26360433777436-About-quality-evaluation-for-file-translations) | Repeatable project flows, quality evaluation, review requests and status tracking depending on product/plan. | Local batches, exact job IDs, per-file resume, targeted review and reports. Separate deterministic errors (missing numbers/tags etc.) from model judgments; no model score alone can declare a file good. No enterprise approval service. |
| [DeepL Write](https://www.deepl.com/en/products/write) | Same-language spelling, grammar, clarity, alternatives, style and tone. | Optional “polish translation” as a separate accept/reject pass. Default output is faithful translation; never silently rewrite or relax protected details. Retonr is comparison prior art, not a dependency. |
| [Voice](https://www.deepl.com/en/products/voice) | Real-time meetings and face-to-face use, translated captions, domain terms, plus Voice API/speech output where supported. [Mobile dictation](https://support.deepl.com/hc/en-us/articles/5859102910876-Use-the-dictation-feature-in-DeepL-mobile-apps) is separate. | Recorded clips first: timestamped source transcript, editable target, subtitles, and later optional licensed speech. Live conversation, meetings and translated speech are separate projects to earn, not synonyms for offline transcription. |
| [Desktop shortcuts](https://support.deepl.com/hc/en-us/articles/360020613059-Use-DeepL-shortcuts-for-desktop-apps), [screen capture](https://support.deepl.com/hc/en-us/articles/4407878482962-Use-the-screen-capturing-feature), [browser](https://support.deepl.com/hc/en-us/articles/4407580229522-Translate-with-the-browser-extensions), [Office](https://support.deepl.com/hc/en-us/articles/13691524806684-Get-started-DeepL-for-Microsoft-PowerPoint) and [AI connectors](https://support.deepl.com/hc/en-us/articles/28876387688604-About-DeepL-AI-connectors) | Translate selections, screenshots, pages, and Office content; published integrations and connectors. | Explicit selection shortcut and local screenshot OCR are good later QoL. Clipboard and screen are never watched by default. Make the CLI easy to call before building browser, Office or host integration. |

## Alternatives to learn from

- [Google Translate consumer apps](https://support.google.com/translate/) illustrate camera/handwriting, conversation, transcription and downloadable offline language packs. Label exactly what works offline for each language and mode, not a global offline badge. [Google Cloud Advanced](https://docs.cloud.google.com/translate/docs/advanced/translate-documents) is a separate product: batches, document formatting, glossaries, custom models and [example-based adaptive translation](https://docs.cloud.google.com/translate/docs/advanced/adaptive-translation). Useful precedent for per-project examples, not a service dependency.
- [Microsoft Azure Translator](https://learn.microsoft.com/en-us/azure/ai-services/translator/document-translation/latest/overview) distinguishes one-file translation from asynchronous batches, PDF/OCR handling and batch translation of text inside Office images. An editable text box and an image containing text are different capabilities; count and report unhandled image text instead of claiming full coverage.
- [memoQ](https://docs.memoq.com/helpcenter/memoQ-desktop-app/Getting-Started/Dont-Type-Use-TM.htm) separates terminology from previously translated segments; [inline tag handling](https://docs.memoq.com/current/en/Concepts/concepts-tags.html) and segment review are strong professional references. Borrow the evidence and review behavior, not the complexity of a full translation management suite.
- [Argos Translate / LibreTranslate](https://github.com/argosopentech/argos-translate) illustrate installable local language pairs and pivoting. Any pivot must be visible and independently evaluated; do not make a Python stack a requirement. [Index-Translate](https://github.com/bilibili/Index-Translate) provides a candidate for exact-version offline trials, not a claim that every advertised language or modality is qualified on desktop hardware.

## Interface patterns in other translators

Checked in December 2026 from vendor pages, store listings and third-party write-ups. We did not use each app. Where a detail comes from one unofficial source, it says so.

| Product | Pattern |
| --- | --- |
| [DeepL desktop](https://support.deepl.com/hc/en-us/articles/360020613059-Use-DeepL-shortcuts-for-desktop-apps) | Select text in any app and press Ctrl+C twice. A small window opens over that app. A second shortcut captures text from a region of the screen. |
| [Bob](https://github.com/ripperhe/bob) and [Easydict](https://github.com/tisfeng/Easydict) on macOS | Driven by shortcuts: one for the selection, one for a screenshot, one for typed input. The result is a floating panel. History and favorites are lists. |
| [Windows live captions](https://www.microsoft.com/en-us/windows/learning-center/impact-of-copilot-plus-pc-live-captions) | A caption bar docked to the screen and fed by the computer's sound. It runs on the device. Translated captions need a Copilot+ PC. |
| [Apple Live Translation](https://www.apple.com/newsroom/2025/09/new-apple-intelligence-features-are-available-today/) | Built into Messages, FaceTime and Phone as a per-conversation switch or as captions on a call. There is no separate window to operate. |
| Google Translate | Two panes for text on the web. A [redesign found in an Android build](https://www.androidauthority.com/google-translate-redesign-3684635/), not yet released, has tabs for Translate, Live, Camera and Practice, with recent translations under the input. [Live translate](https://9to5google.com/2025/08/26/google-translate-ai/) shows a two-language transcript. |
| [Immersive Translate](https://immersivetranslate.com/en/) | On a page or PDF each translated paragraph sits under its original. A PDF can be saved as translation only or as both languages. |

None of these uses a chat thread for ordinary translation. A thread appears only for a live conversation, where a transcript is the natural record.

What the desktop takes from this:

- **Two panes for text.** The original is on the left and the translation on the right.
- **Modes in a sidebar.** Translate, Interpret, Documents, Captions and media, and Unknown language each need a different screen.
- **A thread only in Interpret.** Each turn shows both languages.
- **A shortcut and a small window over other apps** for the selection. See [the shortcut strip](shortcut-strip.md).
- **Recent translations as a list**, kept in memory for this run only.

What the desktop does not have yet: captions for the computer's sound, continuous listening, a tray icon, alternatives for a single word, and a both-languages export for documents.

## Product priorities and proof

1. First valuable flow: one installed command or desktop drop, explicit model/target, editable copy, annotated gaps and an unchanged original. Measure language quality, formatting/package integrity, and visible layout separately. Keep synthetic fixtures for overflow, text in images, links, tables, placeholders, fonts, right-to-left and mixed-language text. Start with one installed editor and one honest target pair.
2. Next useful controls: reusable named glossary, project-specific register, mixed-language handling, segment alternatives, deterministic QA (names, numbers, units, placeholders, URLs, tags, and unread regions), selective retranslations and exact artifact references. Maintain portable glossary and memory formats.
3. Keep batches local and resumable. Label offline availability by language pair/model/OS and media mode. A missing pack never triggers an unattended download, provider call or pivot. Receipts say what changed, what was skipped and why.
4. Audio test: independently measure transcript accuracy, translation quality, cue timing, and any optional speech lag. Test a noisy clip, language switches and a domain glossary. Capture/retain audio only when requested. Never let a good same-language transcript stand in for verified translation.
5. Avoid accounts, closed cloud dependencies, enterprise admin and extra languages in the codebase unless a concrete outcome requires them. Package and test the native Rust CLI/desktop first, before pursuing service parity.

## Beyond known-language products

These comparisons establish the everyday translation baseline. [First Contact](first-contact.md) is a separate differentiator: build a shared lexicon from new grounded examples, with evidence and corrections that survive model changes. Measure successful novel exchanges and honest abstention, not coverage claimed for an unknown signal.
