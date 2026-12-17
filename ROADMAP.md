# Roadmap

The [vision](VISION.md) is a local translator for text, editable documents and recordings. The [delivery plan](docs/delivery-waves.md) maps all eleven open issues to working features and their next acceptance tests.

## Preview 8

[Learn a word pattern](docs/word-patterns.md), see the examples behind it and retract a bad reading. Compare entire unseen documents with line-aligned worksheets. [Repeat local evaluations](docs/word-patterns.md#repeat-a-complete-local-run) and [replay rule candidates](docs/research-families.md) without paid calls.

The [noun inflection checks](docs/word-patterns.md#independent-noun-forms) show where rules still fail. Next, test unrelated document families, uncertain boundaries and changes inside the stem. Keep form prediction and interpretation separate until both have independent supporting evidence.

## Preview 7

[Run a language experiment](docs/language-lab.md) on generated text and printed symbols, then test cited readings on separate documents. Resume interrupted studies and translation batches. [Review a saved passage](docs/guide.md#review-a-document) with its original warning and keep unsaved edits while moving between passages.

Next, test whole document families and withheld affix combinations, add line-aligned grammar examples, and measure whether a correction survives rendering in Office. Keep document and language experiments reproducible on CPU before comparing optional accelerators.

## Preview 6

[Split a caption and practice the line](docs/preview-6.md) inside Media. Try your own translation before revealing a reference. Windows users can [install to Start](docs/windows.md) and switch between verified previews.

Next, carry that same correction workflow into document review. Keep the original visible, let the user check one revised shape in context and return to the warning after reopening the file. Measure language quality, layout and time to recover separately.

## Preview 5

[Correct one spoken line](docs/preview-5.md), compare the translation and export either language or both. Discover also tests cited readings on a separate document without adding it to the evidence.

Next, carry one passage through intake, correction and recovery, measure the model and hardware choices on those same tasks, then extend recorded turns to live dialogue. Archive and encounter controls can run independently. The [ordered work and acceptance tests](docs/delivery-waves.md) cover all eleven open issues.

## Preview 4

[Measurements and examples](docs/preview-4.md) cover automatic speech intervals, bilingual captions, tutor tool limits, a second local translation model and competing word boundaries. [Model setup](docs/local-models.md) includes CPU, CUDA and ROCm choices. The [delivery plan](docs/delivery-waves.md) tracks remaining acceptance tests for each issue.

1. Measure endpoint delay on spontaneous speech, including overlap and interruptions. Compare other accents, names and amounts with the same controls.
2. Check tutor examples against learner-selected dictionaries, add optional lesson history and verify the quality of corrections independently.
3. Add region citations and blinded segmentation tests on rights-cleared texts. Keep structural observations separate from readings.

## Preview 3

Use one entry point for pasted text and links, dropped files, speech and pictures. Select translation, humor or tutoring below the editor. See [setup](docs/local-models.md), [measured model and voice results](docs/model-trials.md) and the [shared challenge set](docs/eval/v1.json).

1. Expand the English and German speech controls to spontaneous multilingual recordings, speaker changes, noise and pronunciation. Compare endpoint accuracy and latency separately. Add longer turns, interruption and additional voices, including Canadian French.
2. Extend the bounded Rust tutor with learner-controlled lesson history, spaced practice and cited examples from a chosen glossary. Compare humor quality by locale and by audience feedback. Continue testing turns that request unsupported actions.
3. Build the [decipherment workbench](docs/decipherment.md) for each of the eight historical research targets. Start with known answers, confounded controls and cataloged source regions. Keep unknown meanings provisional.

## Preview 2

- Translate a three-paragraph sample, review mixed-language passages and send unfamiliar text to Discover. See the [desktop screenshot and RTX 4090 measurements](docs/local-validation.md).
- Open an Office warning at its saved slide and shape. Check [edited files and recovery](docs/preview-validation.md) against an installed editor.
- Review an annotated still or timed track in Media. Keep possible readings in Discover and partner agreements in First Contact. The [guide](docs/guide.md) walks through these workflows.

See the [December 16 research-to-roadmap map](docs/research-to-roadmap-2026-12-16.md) for the paper's findings, issue owners, acceptance tests, and deferred research boundaries.

---

## Section A — Completed & Verified Foundations (Waves 0–5 + Security, QA & QoL Hardening)

Section A records earlier milestones. See [historical benchmarks](docs/benchmarks-rtx4090.md) for the original setup and [current checks](docs/preview-validation.md) for what was rerun on this revision.

### Wave 0 — Surgical OOXML Core & Untrusted-File Hardening (Done)

- **14-crate minimal-dependency Rust workspace:** Zero HTTP/TLS crates, zero `tokio`, zero Python/Node/JVM, enforced in CI via `cargo deny check bans licenses` and a `cargo tree` firewall. Details: [architecture-and-stack.md](docs/architecture-and-stack.md).
- **Surgical OPC/XML preservation (`ut-ooxml`):** Untouched ZIP entries are copied raw (`raw_copy_file`); mutated XML parts are byte-span patched (`roxmltree` + `quick-xml`) and re-parsed for well-formedness. Handles fragmented runs (`rsid*`/`proofErr`), `xml:space="preserve"`, nested hyperlinks, tables, fields, `mc:AlternateContent` (`mc:Choice`/`mc:Fallback`), proofing languages (`w:lang`/`a:rPr/@lang`), RTL layout toggles, alt text (`@descr`), UTF-16LE XML parts, and stable segment locators/hashes. Details: [document-roundtrip.md](docs/document-roundtrip.md).
- **Whole-segment XLIFF 2.2 inline protection (`ut-core`):** Projects `<pc>`/`<ph>` into minimal wire syntax (`<g1>...</g1>`, `<x2/>`) with `canReorder`/`canCopy`/`canDelete` enforcement, illegal XML control-char rejection, and honest source preservation on hard failure.
- **Security & real Office 16 proof:** Bounded ZIP/XML reads (`.take()` quotas, DTD ban, duplicate case-insensitive entry refusal, streaming `quick-xml` depth/attribute/namespace caps), OLE2 magic-byte sniffing (encrypted OOXML vs. legacy `.doc`/`.ppt`), external relationship classification, macro/digital-signature/tracked-changes/locked-SDT warnings & refusals, Tier-1 pure-Rust PPTX overflow estimation (`unicode-width` + EMU geometry), and real **Microsoft Word 16, PowerPoint 16, and Excel 16 COM** open/edit/formula verification.
- *Honest boundary kept:* Tier-2 rendered visual diffing (headless LibreOffice / PDF glyph bounding-box CI) and LibreOffice vs. Office parity matrix move to **Wave 7**.

### Wave 1 — Isolated Local Workers, Atomic Delivery & Deterministic QA (Done)

- **Out-of-process worker (`ut-model-ipc`, `ut-worker`):** Multi-call `translator __worker` communicates over plain stdio NDJSON pipes with Windows Job Object (`KILL_ON_JOB_CLOSE`), Linux `PR_SET_PDEATHSIG`, Unix process-group kill, proxy env scrubbing, and immediate mid-generation cancellation.
- **Explicit local backends & air-gapped CAS registry (`ut-registry`):** SHA-256 content-addressed model packs (`models import/list/verify/remove` with `--pairs`, `--min-ram-gb`, `--backend`), `llama-cli:<gguf>`, managed `llama-server-gguf:<gguf>` (ephemeral `127.0.0.1` + 256-bit OS CSPRNG `--api-key`), and zero-crate loopback `ollama:<model>` (`127.0.0.1:11434`, full HTTP/1.1 framing, `num_ctx: 4096`, `think: false`). The original completion backend ignores embedded GGUF templates. Preview 3 specialist chat uses the pinned template. For ordinary completion jobs, prompts render in Rust with 128-bit OS CSPRNG FATH nonce fences.
- **Deterministic QA & atomic delivery (`ut-core`, `ut-store`):** Checks inline tags, URLs/emails, numbers (including spaceless CJK & Unicode minus), localized currencies/dates, units, glossary adherence/forbidden terms, polarity/modality tripwires, and prompt-injection collapse with ≤1 targeted local retry. Stages outputs in the destination directory with non-clobbering collision policies and Windows open-file lock recovery (`OUTPUT_FILE_LOCKED` → `jobs retry-save`).
- **RTX 4090 proof:** 14-case local leaderboard (`gemma4:26b`, `gemma4:e2b`, `qwen2.5:14b`) with 100% hard invariants and 100% prompt-injection blocking. Details: [models-and-inference.md](docs/models-and-inference.md), [benchmarks-rtx4090.md](docs/benchmarks-rtx4090.md).

### Wave 2 — Native Slint Desktop App & Panic-Safe C-ABI (`ut-ffi`) (Done — Core App & Bindings; Installers/Sandboxes in Wave 7)

- **Native Slint 1.19 desktop workspace (`apps/desktop/`, zero WebView):** Shares the Rust core, SQLite WAL job database, CAS registry, and isolated worker across Files (with presets, formality, and warning-to-review jump), Side-by-Side Review (with provenance badges, base-revision diff banner, retry feedback, 5,000-row BiDi/CJK/Devanagari/Thai stress fixture, and zero-LLM glossary impact preview), Audio & Subtitles, Quick Text (swap/copy/export), Jobs & Receipts (resume/retry-save/purge), Models & Privacy (live Device Doctor + one-click pack selection), and First Contact Workbench, plus keyboard shortcuts (`Ctrl+Enter`, `Esc`, `Alt+1..8`). Built in CI on Linux (with `fontique/fontconfig-dlopen`), macOS ARM64, and Windows x64.
- **Panic-safe C-ABI (`ut-ffi`) & thin native wrappers (`bindings/`):** Exposes `universal_translator.h` + Swift (`withExtendedLifetime`), Kotlin (`ReentrantReadWriteLock`), and C# (`SafeHandle`) bindings with immutable `ut_configure_worker_exe` pinning, `ut_doctor_json`, and live `.NET 10` → `ut_ffi.dll` verification.
- *Honest boundary kept:* Signed/notarized OS installers (`.dmg`, `.msi`, `.deb`/AppImage), OS kernel sandboxes (`seccomp-bpf`/Landlock, macOS App Sandbox, Windows AppContainer), OS file drag-and-drop (`DropArea`), and per-OS screen-reader/IME qualification matrices move explicitly to **Wave 7**.

### Wave 3 — Audio Ingestion, Editable Transcripts & Script-Aware Subtitles (Done — Core Pipeline; ONNX Neural Packs in Wave 6)

- **Tier-1 pure-Rust audio + Tier-2 opt-in FFmpeg (`ut-audio`):** Pure-Rust decoding (`symphonia` + `hound` + mono 16 kHz resampler) handles WAV, FLAC, MP3, M4A (AAC), and OGG Vorbis with zero external binaries. OGG Opus and video containers fail cleanly with `UNSUPPORTED_AUDIO_CODEC` unless the user explicitly passes `--allow-ffmpeg` (confined with `-protocol_whitelist file,pipe`).
- **Cascaded `ASR → Editable Transcript → Text MT`:** Pure-Rust `EnergySpectralVad` (`VadEngine` trait), `whisper-cli:<model.bin>` (`-mc 0`), honest `[inaudible]` protection through MT, word-overlap speaker diarization joins, editable `.ut-transcript.json`, script-aware Latin/CJK/Arabic BiDi SRT/WebVTT (`preserve-cues` and `resegment-turns`, separate or `--bilingual`), and live `SubER` evaluation. Details: [audio-and-subtitles.md](docs/audio-and-subtitles.md).
- *Honest boundary kept:* Silero VAD v5 (`ort`), `sherpa-onnx` ASR workers (Parakeet TDT / SenseVoice / Qwen3-ASR), forced aligners, diarization model packs, and desktop waveform scrubbing move to **Wave 6**.

### Wave 4 — Wider Formats, Terminology, Presets & Memory (Done — Non-PDF Formats; PDF/OCR Reading Tier in Wave 6)

- **Documents & localization (`ut-formats`, `ut-ooxml`):** Formula-safe XLSX (cell-scoped `sharedStrings.xml`, invariant formulas & tab names, verified in Excel 16), byte-preserving Markdown (`pulldown-cmark`), zero-dependency pure-Rust HTML5 surgical rewriter, SRX-segmented plain text (`.txt` with pinned `srx_rules_hash`), direct SRT/WebVTT, GNU Gettext `.po`, Apple `.xcstrings`, Android `strings.xml`, Mozilla Fluent `.ftl`, ICU MessageFormat 1.0/2.0 (`.mf2`) with CLDR plural expansion, Flutter `.arb`, and OASIS XLIFF 2.2 review export/import.
- **Honest pure-Rust PDF structural inspection:** `inspect` parses PDF headers/metadata/page count/font streams/encryption/digital signatures (`SigFlags`/`ByteRange`) and returns an actionable `PDF_FIDELITY_TIER` blocker (distinguishing scanned image-only PDFs from text-layer PDFs) rather than claiming OOXML editability.
- **Terminology, presets & memory (`ut-core`, `ut-store`, `ut-review`):** Concept-oriented CSV/TBX-Basic glossaries (`preferred`, `admitted`, `forbidden`, `DNT`) with 4-layer pure-Rust morphological matching, `glossary diff`, portable `*.ut-preset.json` (`preset init|show|validate`) with full formality parity across CLI/MCP/FFI/Desktop, and provenance-tagged TMX 1.4b import/export. Details: [terminology-memory-and-qa.md](docs/terminology-memory-and-qa.md).

### Wave 5 — Incremental Review, Hardening, Diagnostics & Agent Surfaces (Done)

- **Fix one thing without starting over (`ut-review`, `ut-engine`):** Live 4-tier incremental revision alignment (`--revise-from`), zero-LLM `review impact` dry-run / stale marking, SQLite `CHECK`-enforced `HumanApproved` TM write-gate, invariant-locked Polish (`review polish`/`reject-polish`), cross-project canary isolation & `jobs purge`, language auto-detect (`--from auto`), batch directory translation, `doctor` offline hardware/runtime diagnostics, stdin/`--out` on `text`, and shell completions (`bash`, `zsh`, `fish`, `powershell`).
- **Offline eval & safe host integration (`ut-eval`, `ut-cli`):** 7-axis non-composite scorecard, `B = 10,000` document-cluster paired bootstrap CI & permutation p-value, randomized blind WMT24–26 cESA JSONL export, portable `skills/universal-translator/SKILL.md`, and path-confined + `--backend`-pinned stdio `mcp-serve`.

### Parallel Research — First Contact Phase 1 (Done)

- **Offline pure-Rust synthetic proof & workbench (`ut-first-contact`):** Exact Bayesian + Active BOED/EIG planner, formal `EquivalenceClass` abstention (100% isomorphism abstention, 0.00% wrong-confident rate), 1-turn contradiction recovery, synthesized WAV tone/tap modality, lossless restart + adapter-swap invariance, stateful CLI (`first-contact init|propose|observe|interpret|compose|export|benchmark|contamination`), Slint workbench tab, CLDF/ELAN export, and 5-layer synthetic contamination controls. Details: [first-contact.md](docs/first-contact.md), [first-contact-research.md](docs/first-contact-research.md).

---

## Section B — Next Waves (Earned Separately, Zero False Parity Claims)

### Wave 6 — Specialist Model Trials, Neural Audio Packs & PDF/OCR Reading Tier

- **Model packs & constrained decoding:** Compare pinned MT specialists (`Index-Translate 2B/9B/35B-A3B`, `Hy-MT2/3`, `EuroLLM-9B/22B`) head-to-head on RTX 4090 + CPU tiers ([index-translate-evaluation.md](docs/index-translate-evaluation.md)); add warm-vs-cold Gated DeltaNet state-caching tests; integrate `llguidance`/GBNF structural tag grammars inside `ut-worker`; optionally add an explicit, feature-gated `models install` binary (`ureq + rustls` strictly excluded from core translation crates).
- **Neural audio packs (`ort` / `sherpa-onnx` out-of-process):** Integrate MIT **Silero VAD v5**, Parakeet TDT 0.6B v3 / SenseVoiceSmall / Qwen3-ASR workers, INT8 CTC forced alignment, opt-in license-audited diarization (Sortformer v2 / pyannote), optional static BSD `libopus` decoding for Tier-1 `.ogg`/`.opus`, opt-in "Compress for reading speed" subtitle diff pass, and desktop audio waveform scrubbing.
- **PDF & OCR (separate reading/overlay & conversion tier):** Integrate pure-Rust [`hayro`](https://github.com/LaurenzV/hayro) (or `pdfium-render`) + local Rust OCR (`oar-ocr`/`ocrs`) for reading-overlay bilingual PDFs and structured Markdown/DOCX conversion, plus image-text extraction (`IMAGE_TEXT_UNHANDLED` follow-up) — always labeled honestly as a distinct fidelity tier from native OOXML.

### Wave 7 — OS Kernel Sandboxes, Signed Installers, Visual CI & Native Mobile Shells

- **OS-enforced zero-egress worker sandboxes:** Linux `seccomp-bpf` (`AF_INET`/`AF_INET6`/`AF_PACKET` blocked) + Landlock read-only model scoping, macOS signed App Sandbox entitlements (no network entitlement), Windows AppContainer (`CreateAppContainerProfile` zero-network capability) + CI outbound canary socket tests and `cargo deny check advisories` / `cargo audit`.
- **Signed installers & Tier-2 visual CI:** Unsigned preview archives ship first via automated release builds; earn signed/notarized macOS stapled `.dmg`, Windows Azure Artifact Signed `.msi`, and Linux `.deb`/AppImage packages. Add Tier-2 headless LibreOffice / native Office rendered PDF bounding-box CI, desktop OS file `DropArea`, and per-OS VoiceOver/NVDA/Orca + Arabic BiDi / Devanagari / Thai / CJK IME qualification matrices.
- **Mobile native shells (iOS & Android):** Build thin SwiftUI (macOS/iOS via XCFramework, optional Apple Translation / MLX Swift backend) and Jetpack Compose (Android via 16 KB-aligned `cargo-ndk` + SAF + WorkManager/FGS) shells over `ut-ffi`, respecting iOS Jetsam and ~120 MB Share Extension limits.

### Wave 8 — Opt-In Spoken Output & Live Two-Way Speech

- **License-audited stock TTS & consented dubbing:** Gate exclusively on permissive G2P + weights (avoiding GPL `espeak-ng`/`piper1-gpl` and CC-BY-NC weights), mandatory 3-layer provenance (visible badge, `c2pa-rs` manifest, optional Meta AudioSeal), local consent attestation, and isochronous timing bounds (`0.85×–1.18×`).
- **Live two-way local speech:** Gate on pure-Rust acoustic echo cancellation (`aec3`), push-to-talk language control, streaming endpointing, revision-flicker bounds, and sustained laptop thermal verification (`RTF < 1.0`).

### Parallel Research — First Contact Phase 2 (Multimodal & Anchored Historical)

- Extend synthetic proofs to affixation, unsegmented concatenation, homophony, and partner-slip noise ($\epsilon = 0.05$).
- Earn manually aligned real spoken field recordings (with pure-Rust DSP motif hints), community co-designed multi-track visual/sign tiers honoring CARE principles, and one rights-cleared anchored historical decipherment fixture under the 5-layer contamination protocol.

---

## Section C — Supporting Evaluation & Hard Boundaries

Quality claims against local baselines or legitimately available DeepL references use blind side-by-side **cESA** (WMT26), non-composite scorecards, document-cluster paired bootstrap statistics, and strict judge/optimizer separation. See [evaluation-and-security.md](docs/evaluation-and-security.md), [benchmarks-rtx4090.md](docs/benchmarks-rtx4090.md), [index-translate-evaluation.md](docs/index-translate-evaluation.md), and [translation-product-landscape.md](docs/translation-product-landscape.md).
