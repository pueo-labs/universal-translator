# Roadmap

The [vision](VISION.md) is a local-first universal translator for real work: bring in text, an editable document, or an audio clip and leave with a faithful, usable result. Models are interchangeable infrastructure, not milestones. Each wave earns its format, language, editor, and platform claims separately.

---

## Wave 0 — Prove the package survives (headless, deterministic fake model)

Build the minimal-dependency Rust core (`ut-core`, `ut-ooxml`, `ut-cli`) with zero ML or UI dependencies and prove surgical DOCX and PPTX round-tripping. Details: [document-roundtrip.md](docs/document-roundtrip.md), [architecture-and-stack.md](docs/architecture-and-stack.md), [evaluation-and-security.md](docs/evaluation-and-security.md).

- **Surgical preservation:** Copy untouched OPC ZIP parts raw (`raw_copy_file`); byte-span patch only mutated XML parts (`roxmltree` + `quick-xml`) and re-parse to verify well-formedness. Preserve styles, relationships, images, numbering, and explicit notes/master-layout policies.
- **OOXML edge-case fixtures:** Fragmented runs (`rsid*`/`proofErr`), `xml:space="preserve"`, mixed bold/hyperlink runs, tables, complex/PPTX fields, `mc:AlternateContent` (`mc:Choice`/`mc:Fallback`), proofing language updates (`w:lang`/`a:rPr/@lang`), alt text (`@descr`), and stable segment locators/hashes early to support Wave 5 incremental alignment.
- **Whole-segment inline protection:** Translate logical segments using XLIFF-style protected placeholders with legal reordering/splitting rules; report unmatched placeholders rather than silently dropping them or dumping text into the first run.
- **Explicit refusal & security hardening:** Bound ZIP/XML reads (`.take()` quotas, DTD ban, duplicate-entry rejection, XML attribute/depth caps); sniff OLE2 magic bytes to distinguish encrypted OOXML from legacy `.doc`/`.ppt`; ignore external relationships; warn/refuse macros, digital signatures, tracked changes, equations, SmartArt, embedded-Excel charts, and data-bound/locked `w:sdt` content controls; include adversarial prompt-injection fixtures; enforce a CI zero-network crate firewall (`cargo deny`/`cargo tree`).
- **Layout & editor proof:** Separate XML validity from visual layout. Test English→German expansion in a tight PPTX box using pinned open fonts (*Noto Sans* / *Liberation Sans*) so font substitution does not mask overflow. Do not silently shrink text. Prove files open and edit cleanly in a named editor and record any Office vs. LibreOffice differences.

## Wave 1 — Deliver the first real editable translation (headless CLI + isolated worker)

Connect the Wave 0 engine to one explicit, replaceable local translation backend and prove real-world DOCX/PPTX delivery end to end. Details: [models-and-inference.md](docs/models-and-inference.md), [index-translate-evaluation.md](docs/index-translate-evaluation.md), [evaluation-and-security.md](docs/evaluation-and-security.md).

- **Sandboxed out-of-process worker:** Run local inference (starting with one pinned `llama.cpp` sidecar route over stdio pipes / UDS / named pipe, never in-process C++ FFI) against SHA-256-verified local GGUF weights. Ignore embedded GGUF `tokenizer.chat_template` and render prompts strictly in versioned Rust adapters with randomized nonce delimiters.
- **Honest failure & deterministic QA:** Check protected tags, URLs, numbers/units/dates, and off-target drift deterministically. Permit at most one targeted local retry on hard failure; otherwise leave the source segment intact with exact slide/paragraph locators.
- **Atomic delivery & recovery:** Stage outputs in the destination directory, enforce non-clobbering collision policies, handle Windows open-file locks (`OUTPUT_FILE_LOCKED`) without losing work, and prove mid-generation cancellation cleanly aborts decode and frees RAM/VRAM.
- **Editor proof:** Open and edit a real translated Word document and PowerPoint deck in a named editor while the source stays untouched, with zero outbound network.

## Wave 2 — Native desktop apps & batch parity (zero web wrappers)

Bring the exact CLI job engine, SQLite WAL state, progress events, and receipt schema to native macOS, Windows, and Linux desktop apps without Electron or WebView wrappers. Details: [architecture-and-stack.md](docs/architecture-and-stack.md).

- **Pre-commitment UI spike (mandatory gate):** Before writing the desktop app, run a 6-test bake-off comparing **Rust Core + `UniFFI` + thin native OS shells** (starting with primary OS) against **`Slint` (`femtovg` + `Parley`)** (and optionally `GPUI`). Must verify: (1) OS drag/drop & native chooser (`rfd`/portals), (2) keyboard & screen-reader flow (VoiceOver, NVDA, Orca), (3) **mixed Arabic BiDi editing, Devanagari, Thai, and CJK IME composition**, (4) 5,000-row virtualized segment table with tag pills, (5) waveform/overflow preview at 0% idle CPU, and (6) binary/RAM/dependency/license budgets.
- **Shared core parity:** Same job IDs, queue, pause/resume, cancel/retry, side-by-side segment preview, overflow indicators, and "open output folder."
- **Platform qualification & recovery:** Ship signed/notarized native packages only as earned (macOS stapled `.dmg`, Windows signed `.msi`, Linux `.deb`/AppImage). Qualify `install → translate → recover` per OS across three real failure modes: killed worker crash/OOM recovery, Windows Office open-file lock recovery, and OS-enforced zero-egress runs (macOS App Sandbox, Windows AppContainer, Linux `seccomp`/`bwrap`).

## Wave 3 — Audio clips & subtitles (cascaded `ASR → Transcript → Text MT`)

Reuse local transcription patterns from Scribe to produce editable source transcripts and timed translated subtitles. Details: [audio-and-subtitles.md](docs/audio-and-subtitles.md).

- **Rust audio ingestion & codec boundary:** Start with built-in pure-Rust decoding/resampling (`symphonia` + `rubato` + `hound` for WAV/FLAC/MP3/AAC/M4A; optional static BSD `libopus` for `.ogg`/`.webm`), with an explicit non-auto-downloading external `ffmpeg` adapter for video/proprietary codecs.
- **Mandatory VAD & honest `[inaudible]` handling:** Front-end MIT **Silero VAD v5** (preserving original silence timestamps), `condition_on_previous_text = false`, and an explicit silence/noise/muffled-speech fixture proving zero Whisper hallucinations and honest `[inaudible]` markers protected through text MT.
- **Cascaded translation:** Always transcribe then translate via the Wave 1 text engine (do not rely on ASR direct translation — `whisper-large-v3-turbo` is ASR-only and other S2TT models cover narrow pairs). Support pluggable sandboxed ASR workers (`whisper.cpp`, `sherpa-onnx` Parakeet TDT / SenseVoice / Qwen3-ASR) and opt-in license-audited diarization with word-level speaker joins.
- **Script-aware subtitles & evaluation:** Translate whole utterances and re-segment using target-script CPS/CPL profiles (Latin, CJK, Arabic RTL + BiDi isolates). Export separate source and target SRT/WebVTT (plus explicit `--bilingual` mode) and evaluate ASR WER, MT adequacy, and **SubER** independently.
- **Deferred spoken output:** Optional stock voices and consented dubbing stay separate opt-in milestones gated on permissive G2P/weight licenses (avoiding GPL `espeak-ng`/`piper1-gpl` and CC-BY-NC weights), C2PA/AudioSeal provenance, and isochronous timing bounds.

## Wave 4 — Wider formats, terminology & memory

Expand document coverage and add structured project terminology without enterprise TMS bloat. Details: [document-roundtrip.md](docs/document-roundtrip.md), [terminology-memory-and-qa.md](docs/terminology-memory-and-qa.md).

- **Text, web & subtitle files:** Byte-preserving Markdown (`pulldown-cmark` offset splicing) and HTML (`lol_html`), plus direct SRT/WebVTT translation (`preserve-cues` vs. `resegment-turns`).
- **Formula-safe XLSX:** Translate cell strings with cell-scoped `sharedStrings.xml` allocation while never modifying formulas (`<f>`), cached formula results (`t="str"`), or cross-sheet tab names by default.
- **Localization formats & PDF/OCR (separate tiers):** Localization strings (XLIFF 2.2, PO, Android XML, `.xcstrings`, ICU MessageFormat 2.0, Fluent) with CLDR plural expansion; PDF/OCR explicitly separated as a reading/overlay or conversion tier rather than editable-OOXML parity.
- **Terminology, style & memory:** Keep concept-oriented prescriptive glossaries (CSV/TBX-Basic with preferred/forbidden/DNT), style/register profiles, and project-scoped approved translation memory (TMX 1.4b) strictly separate. Support morphological glossary matching and explicit language coverage labels.

## Wave 5 — Incremental review, everyday workflow & opt-in expansions

Deliver source-linked review and surgical re-translation, then evaluate mobile and live-speech milestones separately. Details: [terminology-memory-and-qa.md](docs/terminology-memory-and-qa.md), [architecture-and-stack.md](docs/architecture-and-stack.md), [evaluation-and-security.md](docs/evaluation-and-security.md).

- **Fix one thing without starting over:** Implement 4-tier revision alignment (Patience diff + ICE 101%/102% context match + advisory OOXML anchors + dependency invalidation). Pass the revised-deck proof: an approved passage moves intact (0 segments reopened), one glossary term changes (only matching segments reopen), and one box overflows (only that box reopens).
- **Provenance-gated memory & invariant-locked Polish:** Enforce SQLite write-gating so only `HumanApproved` segments enter durable TM (preventing unreviewed MT laundering). Add opt-in separate-layer Polish passes locked against numeric, currency, unit, placeholder, and glossary drift. Verify cross-project canary isolation and local `purge`.
- **Separate opt-in later tracks (never gates on desktop):**
  - **Mobile native apps (iOS & Android):** SwiftUI (shared with macOS) + Jetpack Compose over `ut-ffi`, respecting iOS Jetsam/Share Extension caps, Android 16 KB alignment/SAF, and small or OS-provided local models.
  - **Host integrations:** Portable `SKILL.md` teaching the installed CLI first; thin path-confined `stdio` MCP wrapper only if a named host requires it, with zero extra network or write authority.
  - **QoL & live speech:** Explicit opt-in selection/screenshot shortcuts, offline language packs, and short two-way speech gated on pure-Rust echo cancellation (`aec3`), push-to-talk language control, revision-flicker bounds, and sustained laptop thermals.

---

## Parallel research: First Contact

Prove that two parties with no shared lexicon can build one useful exchange — without blocking everyday document releases. Details: [first-contact.md](docs/first-contact.md), [first-contact-research.md](docs/first-contact-research.md).

- **Offline pure-Rust synthetic proof:** Run a sealed cooperative glyph and synthesized tone/tap game comparing Lookup, Passive Bayesian, and Active BOED (Expected Information Gain) policies on the same interaction budget. Prove held-out compositional transfer, 1-turn selective recovery on contradiction, 100% abstention via formal `EquivalenceClass` on indistinguishable signals, and lossless restart/adapter-swap over an event-sourced local session (exportable to CLDF/ELAN).
- **Staged modality & historical expansion:** Earn manually aligned local audio, visual/sign modes (grounded in community ethics and CARE principles), and one controlled historical decipherment fixture under a 5-layer contamination protocol (`ΔNC` no-evidence check, bijective glyph relabeling, synthetic conlang control, and exact-isomorphism abstention).

---

## Supporting evaluation & benchmarks

Quality claims against local baselines or legitimately available DeepL references use blind side-by-side **cESA** (WMT26), multi-axis non-composite scorecards, document-cluster paired bootstrap statistics, and strict judge/optimizer separation. See [evaluation-and-security.md](docs/evaluation-and-security.md), [index-translate-evaluation.md](docs/index-translate-evaluation.md) (`#2`), and [translation-product-landscape.md](docs/translation-product-landscape.md).
