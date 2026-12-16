# Universal Translator

**Make language the only thing that has to change.** Get an editable document, readable transcript, or useful translation back without giving up the original, its structure, or your privacy.

Our ambition is to build the best universal translator ever made: excellent for everyday work, and useful even when neither side starts with a shared language.

**[Preview builds](https://github.com/pueo-labs/universal-translator/releases).** Choose the archive for your operating system and verify its SHA-256 checksum. Extract the entire archive and start `bin/ut-desktop` or `bin/ut-desktop.exe` on Windows.

The desktop opens on Quick Text. Choose **Try sample** and **Run demo** to see the workflow, or use **Open file** to inspect a document without a model. The default `fake` backend produces sample output. Select an installed local model for real translation. No weights are bundled or downloaded automatically. Licensed under [Apache-2.0](LICENSE).

See the [delivery waves and screen map](docs/delivery-waves.md) for all eleven open issues and the [local checks and examples](docs/preview-validation.md) for results and limits.

![Quick Text in demo mode with project, language, glossary and local backend controls](docs/screenshots/quick-text.png)

## What it does

- **Editable documents & localization files:** Choose a source language (or detect it with `--from auto`), target language, formality, portable project preset, and optional glossary. Get an editable copy beside the original across **DOCX, PPTX, formula-safe XLSX, Markdown, HTML, SRX-segmented plain text, SRT/WebVTT, PO, `.xcstrings`, Android `strings.xml`, Fluent `.ftl`, ICU MessageFormat 2.0 (`.mf2`), Flutter `.arb`, and OASIS XLIFF 2.2 review packages**. Flag skipped text, layout overflow, and unresolved terms with exact locators instead of silently shrinking or dropping content. *(PDF files undergo pure-Rust structural inspection with an explicit `PDF_FIDELITY_TIER` notice; PDF/OCR reading/conversion is a separate Wave 6 tier.)*
- **Quick text:** Translate strings or piped stdin locally (`translator text - --to de --out out.txt`) or via the Desktop Quick Text tab (with language swap, formality, one-click clipboard copy, and export) while protecting names, numbers, dates, units, URLs, and placeholders.
- **Audio clips & subtitles:** Decode WAV, FLAC, MP3, M4A, and OGG Vorbis in pure Rust (`symphonia`, with explicit `--allow-ffmpeg` opt-in for Opus/video), transcribe locally with timestamps, edit the verbatim `.ut-transcript.json`, translate to any supported target language (`preserve-cues` or `resegment-turns`), and export separate or bilingual SRT/WebVTT. Inaudible spans (`[inaudible]`) are protected rather than hallucinated. *(Neural ONNX VAD/ASR packs are Wave 6; optional stock or consented speech output is Wave 8.)*
- **First Contact (Phase 1 offline proof & workbench):** When neither side shares a known language, learn from grounded examples instead of guessing — capture a signal with consent, compare competing hypotheses, propose the highest-EIG next exchange, abstain formally via `EquivalenceClass` when interpretations are indistinguishable, export CLDF/ELAN, and survive restarts or adapter swaps. *(Real-world spoken audio, visual/sign, and anchored historical corpora remain Phase 2 research — not a claim to decode arbitrary signals on demand.)*

## How it is built

1. **CLI first, minimal-dependency shared Rust core:** One 14-crate synchronous Rust workspace (zero HTTP/TLS crates, zero `tokio`, zero Python/Node/JVM) powers the document engine, audio pipeline, terminology/QA engine, resumable SQLite WAL store, MCP server, eval harness, and `translator` CLI.
2. **True native apps, no web wrappers:** A standalone native **Slint 1.19** desktop workspace (`apps/desktop/`, zero Electron/WebView) shares the Rust core and SQLite WAL database directly, while a panic-safe **C-ABI (`ut-ffi`, `universal_translator.h`)** with thin Swift, C#, and Kotlin wrappers (`bindings/`) enables native macOS/iOS, Windows, Linux, and Android shells.
3. **Auditable isolation & explicit local models:** Enforced at compile time (`cargo deny check bans licenses` + `cargo tree` firewall) and out-of-process at runtime (`translator __worker` over stdio NDJSON pipes, Windows Job Objects, Linux `PR_SET_PDEATHSIG`, SHA-256 air-gapped CAS model packs). Local inference backends (`llama-cli`, managed `llama-server-gguf`, zero-crate loopback `ollama`, `whisper-cli`) are always explicit and local by default. *(OS kernel sandboxes `seccomp`/AppContainer/App Sandbox and ONNX packs are tracked in Waves 6–7.)*

## CLI usage

Build with `cargo build --release --locked -p ut-cli`. Run `translator` from the release directory or put its directory on PATH. Start with a new `demo` folder. Use `translator inspect --help` or `translator translate --help` for command syntax.

```text
translator doctor --json
translator fixtures generate ./demo
translator inspect "./demo/quarterly-plan.docx" --json
translator detect "./demo/quarterly-plan.docx" --to de --json
translator translate "./demo/quarterly-plan.docx" --from en --to de --formality formal --out "./demo/quarterly-plan.demo.docx" --backend fake --receipt
translator eval quick --text "Review the budget of 125 euros." --from en --to de --backend fake --json
translator replay ./demo/turns.json --file ./demo/interview-sample.wav --from en --to de --backend fake --json
translator preset init "./demo/client-de.ut-preset.json" --name "Client Formal DE" --project demo --from en --to de --formality formal --glossary "./demo/glossary.csv"
translator transcribe "./demo/interview-sample.wav" --out "./demo/interview.ut-transcript.json"
translator translate "./demo/interview.ut-transcript.json" --to ja --out "./demo/interview.ja.vtt"
translator translate "./demo/captions.vtt" --to ja --subtitle-mode resegment-turns --out "./demo/captions.ja.vtt"
translator review list rev:<job_id>
translator review impact rev:<job_id> --glossary "./demo/glossary.csv" --formality formal
translator review export-doc rev:<job_id> --out "./demo/quarterly-plan.reviewed.de.docx"
translator eval run --backend fake:glossary --compare fake
translator first-contact benchmark --seeds 50 --budget 10
translator completions bash   # or zsh | fish | powershell
```

For real text use `--backend ollama:<installed-model>` or `--backend pack:<id>@<version>` with a local GGUF and llama-cli. For actual transcription choose `--asr whisper-cli:<local-model.bin>`. The default speech recognizer is also a demo. `--from auto` returns `SOURCE_UNCERTAIN` for insufficient or mixed evidence. Inspect the spans and set `--from` to override it. A `partial` receipt means some content still needs attention, even if the command succeeded.

New outputs default to refusing collisions. `--collision next-available` keeps both copies. For a staged output run `translator jobs retry-save <job_id> --collision next-available`. Resume interrupted work with `translator jobs resume <job_id>`. The original must still match the recorded digest.

Use `--help` at any command level to see usage without changing your files. To translate text that begins with a flag, put it after `--`, as in `translator text --from en --to de -- "--help"`. Removing a model pack deletes **all versions** of that pack. Check `translator models list` first.

Launch the native desktop with `cargo run --locked --manifest-path apps/desktop/Cargo.toml`.

## Native Desktop Workspace (Zero WebView)

Built directly over the shared Rust core with Slint 1.19 (`apps/desktop/`, no Electron/Tauri/WebView). Earlier workflow screenshots rendered from the native app using local RTX 4090 (`ollama:gemma4:e2b`) translations and shared SQLite WAL review state:

| Files & Local OOXML Inspection | Side-by-Side Review, Provenance & Invariant Polish |
| :---: | :---: |
| ![Files tab inspecting quarterly-plan.docx locally with formality, presets, and exact OOXML warning locators](docs/screenshots/desktop-files.png) | ![Review tab showing RTX 4090 German translations, APPROVED TM / POLISH DIFF / FRESH MT badges, preserved base revision banner, and XLIFF 2.2 inline tag editor](docs/screenshots/desktop-review.png) |

<details>
<summary>First Contact Workbench (Offline 40-Seed BOED/EIG Proof & 5-Layer Contamination Controls)</summary>

![First Contact workbench showing 100% held-out BOED/EIG accuracy, 0.00% wrong-confident rate, and 100% isomorphism abstention](docs/screenshots/desktop-first-contact.png)

</details>

Use `--json` for machine-readable results. Exit codes are `0` success, `1` runtime error, `2` usage, `3` missing model, `4` unsupported or blocked input, `5` collision or lock, `6` blocking QA, and `130` cancellation. [Windows preview instructions](docs/preview-validation.md) cover a local unsigned build and checksum verification. Signed installers are planned for Wave 7.

## Hard boundaries

- **Minimal dependencies:** Small, audited Rust core (`cargo deny`); no bundled browser, Python, Node, or JVM; no LGPL/GPL C codecs statically linked into the core.
- **Local processing.** The translator has no account requirement or automatic model downloads. External runtimes are separate programs with their own settings. A policy field in a receipt does not prove OS isolation. See the [Linux namespace checks](scripts/test-offline.sh).
- **Originals and coverage.** Translate to a separate copy and read the warnings. A raster inside Office may still contain untranslated text. Automated checks cannot certify meaning or layout.
- **No false parity claims:** Valid XML does not guarantee good visual layout, and a local workflow earns each format, language pair, editor, and platform separately.

## Documentation

| Document | What it covers |
|---|---|
| [Product Vision](VISION.md) | Target user experience, "DeepL-class quality locally" bar, and explicit non-goals. |
| [Roadmap](ROADMAP.md) | Completed & verified foundations (Waves 0–5 + First Contact Phase 1) vs. Next Waves (Waves 6–8 + Phase 2). |
| [Architecture & Language Stack](docs/architecture-and-stack.md) | Why Rust wins for the core, 14-crate workspace firewall, Slint 1.19 + `ut-ffi` C-ABI native architecture, worker isolation, SQLite WAL parity, and mobile realities. |
| [Document Round-Trip & Fidelity](docs/document-roundtrip.md) | Surgical OOXML byte-span patching (`zip` + `roxmltree` + `quick-xml`), DOCX/PPTX/XLSX traps, XLIFF 2.2 inline tag protection, untrusted-file security, overflow checks, and Wave 4/6 format tiers. |
| [Local Models & Inference Runtimes](docs/models-and-inference.md) | 2025–2026 Apache-2.0 MT models vs. license traps, managed `llama.cpp` sidecar vs. `mistral.rs`/`ort`/FFI, quantization & Gated DeltaNet caching hazards, hardware tiers, and constrained decoding. |
| [Index-Translate Evaluation Plan](docs/index-translate-evaluation.md) | Focused source review and trial plan for Index-Translate (`#2`). |
| [Audio, Subtitles & Speech](docs/audio-and-subtitles.md) | Pure-Rust audio ingestion vs. opt-in FFmpeg, VAD & hallucination suppression, cascaded ASR→MT, diarization, script-aware subtitle CPS/CPL + SubER, and Wave 6/8 neural speech gates. |
| [Terminology, Memory & QA](docs/terminology-memory-and-qa.md) | Prescriptive glossary vs. provenance-gated TM vs. style/preset profiles, TBX/TMX/SRX/XLIFF 2.2/ICU MF2, 4-tier revision alignment ("fix one thing without starting over"), morphological matching, deterministic QA, and invariant-locked Polish. |
| [Evaluation & Security](docs/evaluation-and-security.md) | WMT24–26 cESA human eval, neural metric blind spots, document-cluster bootstrap stats, adversarial prompt-injection defenses, C/C++ inference CVEs, and compile-time + Wave 7 OS zero-egress enforcement. |
| [RTX 4090, Office 16, & FFI Benchmarks](docs/benchmarks-rtx4090.md) | Reproducible local RTX 4090 14-case leaderboard (`gemma4:26b`, `gemma4:e2b`, `qwen2.5:14b`), `B=10,000` bootstrap CIs, real Word/PowerPoint/Excel 16 COM proofs, multi-codec audio tests, and live `.NET 10` → `ut_ffi.dll` verification. |
| [Native OS Bindings (`ut-ffi`)](bindings/README.md) | Panic-safe C-ABI header plus thin zero-wrapper Swift (macOS/iOS), Kotlin (Android), and C# (.NET/WinUI 3) bindings sharing one Rust engine. |
| [First Contact Spec](docs/first-contact.md) | Unknown-language interactive workbench goals, offline proof, and historical decipherment track. |
| [First Contact Research](docs/first-contact-research.md) | CSWL & Sequential BOED/EIG algorithms, event-sourced `EquivalenceClass` abstention schema, CLDF/ELAN fieldwork standards, sign-language ethics, 5-layer decipherment contamination controls, and bioacoustic limits. |
| [Translation Product Landscape](docs/translation-product-landscape.md) | DeepL capability map, competitor lessons, and intentional non-goals. |
| [Portable Agent Skill](skills/universal-translator/SKILL.md) | Safe CLI inspection, translation, receipt auditing, presets, review, and offline eval instructions for host AI agents. |
| [License](LICENSE) | Apache License 2.0. |

Existing tools inform parts of the design (Nemalo for source-bound reading, Scribe for local transcription workflows, Retonr for fidelity-gated re-expression); none is a runtime dependency.
