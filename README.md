# Universal Translator

**Make language the only thing that has to change.** Get an editable document, readable transcript, or useful translation back without giving up the original, its structure, or your privacy.

Our ambition is to build the best universal translator ever made: excellent for everyday work, and useful even when neither side starts with a shared language.

**Status:** Active local-first Rust implementation (Waves 0–5 core workspace, `ut-ffi` C-ABI boundary, native Slint desktop app, and First Contact offline synthetic proof). Model backends remain explicit and replaceable — no weights are bundled or downloaded automatically.

## What it will do

- **Editable documents:** Choose a source language (or detect it), target language, and optional glossary. Get an editable copy beside the original (DOCX and PPTX first; Markdown, HTML, subtitles, safe XLSX, localization files, and PDF/OCR as separate later tiers). Flag skipped text, layout overflow, and unresolved terms with exact locators instead of silently shrinking or dropping content.
- **Quick text:** Paste text for fast local translation while protecting names, numbers, dates, units, URLs, and placeholders, with optional glossary and side-by-side review.
- **Audio clips & subtitles:** Transcribe locally with timestamps, review and edit the verbatim transcript, translate to any supported target language, and export separate source/target text, SRT, or WebVTT. Inaudible spans are marked honestly rather than hallucinated. Optional stock or consented speech output is a later, labeled feature.
- **First Contact (parallel research goal):** When neither side shares a known language, learn from grounded examples instead of guessing — capture a signal with permission, compare competing hypotheses, propose the next exchange that resolves ambiguity, and keep a portable session that survives restarting or swapping models. Planned research, not a claim to decode arbitrary signals on demand.

## How it is built

1. **CLI first, shared Rust core:** One minimal-dependency Rust workspace powers the document engine, audio pipeline, terminology/QA engine, resumable SQLite job store, and CLI (`translator`). No Python, Node, or JVM runtime.
2. **True native apps, no web wrappers:** Desktop apps for macOS, Windows, and Linux (no Electron, no Tauri/WebView) come after the headless CLI proves real round-trip quality — with the core boundary (`Read + Seek` I/O, pluggable backend traits, checkpointed jobs, UniFFI-ready API) designed from day one so native **iOS and Android** apps can follow later.
3. **Minimal, auditable dependencies & isolated local models:** Keep the core crate tree small and strictly offline by construction (zero HTTP/TLS crates in translation code). Inference runtimes (`llama.cpp`, `whisper.cpp`, ONNX) run out-of-process in network-denied workers against SHA-256-verified local weights — replaceable, explicit, and local by default.

## CLI usage

Build and run the CLI (zero network crates, zero Python/Node/JVM):

```text
cargo build --release -p ut-cli
translator fixtures generate ./demo
translator inspect "./demo/quarterly-plan.docx" --json
translator translate "./demo/quarterly-plan.docx" --to de --out "./demo/quarterly-plan.de.docx" --backend fake --receipt
translator translate "./demo/quarterly-plan.docx" --to de --backend ollama:<installed-local-model>
translator translate "./demo/quarterly-plan.docx" --to de --backend llama-server-gguf:/path/to/model.gguf
translator transcribe "./demo/interview-sample.wav" --out "./demo/interview.ut-transcript.json"
translator translate "./demo/interview.ut-transcript.json" --to ja --out "./demo/interview.ja.vtt"
translator translate "./demo/captions.vtt" --to ja --subtitle-mode resegment-turns --out "./demo/captions.ja.vtt"
translator review list rev:<job_id>
translator review export-doc rev:<job_id> --out "./demo/quarterly-plan.reviewed.de.docx"
translator eval run --backend fake:glossary --compare fake
translator first-contact benchmark --seeds 50 --budget 10
```

Launch the native desktop workspace (separate crate in `apps/desktop`, zero WebView):

```text
cargo run --manifest-path apps/desktop/Cargo.toml
```

## Native Desktop Workspace (Zero WebView)

Built directly over the shared Rust core with Slint (`apps/desktop/`, no Electron/Tauri/WebView). Screenshots rendered directly from the live native app using local RTX 4090 (`ollama:gemma4:e2b`) translations and shared SQLite WAL review state:

| Files & Local OOXML Inspection | Side-by-Side Review, Provenance & Tag Lock |
| :---: | :---: |
| ![Files tab inspecting quarterly-plan.docx locally with exact OOXML warning locators](docs/screenshots/desktop-files.png) | ![Review tab showing RTX 4090 German translations, APPROVED TM / POLISH DIFF / FRESH MT badges, and XLIFF 2.2 inline tag editor](docs/screenshots/desktop-review.png) |

<details>
<summary>First Contact Workbench (Offline 40-Seed BOED/EIG Proof & 5-Layer Contamination Controls)</summary>

![First Contact workbench showing 100% held-out BOED/EIG accuracy, 0.00% wrong-confident rate, and 100% isomorphism abstention](docs/screenshots/desktop-first-contact.png)

</details>

Plain output for people; versioned JSON (`schema_version: 1`) and deterministic exit codes (`0, 1, 2, 3, 4, 5, 6, 130`) for scripts and harnesses. Missing models or unsupported content return actionable diagnostics — never an interactive prompt, implicit download, silent pivot, or cloud fallback in unattended mode.

## Hard boundaries

- **Minimal dependencies:** Small, audited Rust core; no bundled browser, Python, Node, or JVM; no LGPL/GPL C codecs statically linked into the core.
- **Offline by construction:** Zero accounts, telemetry, background updaters, API spend, or outbound network during translation. Model installation is always an explicit separate action.
- **Non-destructive & honest:** Originals never move; atomic outputs never silently overwrite; text never silently shrinks; every warning points to an exact slide, paragraph, or timestamp.
- **No false parity claims:** Valid XML does not guarantee good visual layout, and a local workflow earns each format, language pair, editor, and platform separately.

## Documentation

| Document | What it covers |
|---|---|
| [Product Vision](VISION.md) | Target user experience, "DeepL-class quality locally" bar, and explicit non-goals. |
| [Roadmap](ROADMAP.md) | Sequenced Waves 0–5, acceptance proofs, and parallel First Contact track. |
| [Architecture & Language Stack](docs/architecture-and-stack.md) | Why Rust wins for the core, minimal-dependency workspace firewall, native desktop + mobile UI trade-offs (zero web wrappers), Wave 2 UI spike criteria, worker isolation, SQLite parity, and offline packaging. |
| [Document Round-Trip & Fidelity](docs/document-roundtrip.md) | Surgical OOXML byte-span patching (`zip` + `roxmltree` + `quick-xml`), DOCX/PPTX/XLSX traps, XLIFF 2.2 inline tag protection, untrusted-file security, layout overflow checks, and Wave 4 format tiers (including PDF/OCR). |
| [Local Models & Inference Runtimes](docs/models-and-inference.md) | 2025–2026 Apache-2.0 MT models vs. license traps, managed `llama.cpp` sidecar vs. `mistral.rs`/`ort`/FFI, quantization & Gated DeltaNet caching hazards, hardware tiers, and constrained decoding. |
| [Index-Translate Evaluation Plan](docs/index-translate-evaluation.md) | Focused source review and trial plan for Index-Translate (`#2`). |
| [Audio, Subtitles & Speech](docs/audio-and-subtitles.md) | Pure-Rust audio ingestion vs. opt-in FFmpeg, Silero VAD & hallucination suppression, cascaded ASR→MT, diarization, script-aware subtitle CPS/CPL + SubER, and TTS/dubbing/live-speech gates. |
| [Terminology, Memory & QA](docs/terminology-memory-and-qa.md) | Prescriptive glossary vs. provenance-gated TM vs. style profiles, TBX/TMX/SRX/XLIFF 2.2/ICU MF2, 4-tier revision alignment ("fix one thing without starting over"), morphological matching, deterministic QA, and invariant-locked Polish. |
| [Evaluation & Security](docs/evaluation-and-security.md) | WMT24–26 cESA human eval, neural metric blind spots, document-cluster bootstrap stats, adversarial prompt-injection defenses, C/C++ inference CVEs, and OS-level zero-egress enforcement. |
| [RTX 4090, Office 16, & FFI Benchmarks](docs/benchmarks-rtx4090.md) | Reproducible local RTX 4090 14-case leaderboard (`gemma4:26b`, `gemma4:e2b`, `qwen2.5:14b`), `B=10,000` bootstrap CIs, real Word/PowerPoint/Excel 16 COM proofs, multi-codec audio tests, and live `.NET 10` → `ut_ffi.dll` verification. |
| [Native OS Bindings (`ut-ffi`)](bindings/README.md) | Panic-safe C-ABI header plus thin zero-wrapper Swift (macOS/iOS), Kotlin (Android), and C# (.NET/WinUI 3) bindings sharing one Rust engine. |
| [First Contact Spec](docs/first-contact.md) | Unknown-language interactive workbench goals, offline toy proof, and historical decipherment track. |
| [First Contact Research](docs/first-contact-research.md) | CSWL & Sequential BOED/EIG algorithms, event-sourced `EquivalenceClass` abstention schema, CLDF/ELAN fieldwork standards, sign-language ethics, 5-layer decipherment contamination controls, and bioacoustic limits. |
| [Translation Product Landscape](docs/translation-product-landscape.md) | DeepL capability map, competitor lessons, and intentional non-goals. |
| [Portable Agent Skill](skills/universal-translator/SKILL.md) | Safe CLI inspection, translation, receipt auditing, review, and offline eval instructions for host AI agents. |

Existing tools inform parts of the design (Nemalo for source-bound reading, Scribe for local transcription workflows, Retonr for fidelity-gated re-expression); none is a runtime dependency.
