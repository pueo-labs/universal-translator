# RTX 4090, Microsoft Office 16, & Native FFI Validation Report

This document records reproducible, offline hardware validations executed on a real Windows 11 workstation with an NVIDIA GeForce RTX 4090, Microsoft Office 16 (Word, PowerPoint, Excel), `ffmpeg`, and `.NET 10` — using zero cloud APIs and zero outbound network traffic.

## 1. Workstation & Build Footprint

| Environment Item | Verified Value |
| --- | --- |
| OS / Shell | Windows 11 (PowerShell 7) |
| GPU | NVIDIA GeForce RTX 4090 (24 GB VRAM) |
| Rust Toolchain | `rustc 1.99.1` / `cargo 1.99.1` / `cargo-deny` |
| Office Suite | Microsoft Office 16 (`WINWORD.EXE`, `POWERPNT.EXE`, `EXCEL.EXE` via COM automation) |
| Foreign FFI Host | `.NET 10` SDK calling native `ut_ffi.dll` via `bindings/csharp/UniversalTranslator.cs` |
| Local Model Server | Local Ollama loopback (`127.0.0.1:11434`, zero-crate `std::net::TcpStream` transport) |

### Release Footprint & Supply-Chain Audit

| Artifact / Audit | Measured Result |
| --- | --- |
| `translator.exe` (CLI + isolated worker + MCP server + eval harness + completions) | **9.95 MiB** (`10,432,000` bytes) |
| `ut_ffi.dll` (shared C-ABI engine for WinUI/SwiftUI/Kotlin/GTK4) | **7.48 MiB** (`7,840,256` bytes) |
| `ut-desktop.exe` (standalone native Slint 1.19 desktop app, zero WebView) | **25.12 MiB** (`26,344,960` bytes) |
| Core workspace crate footprint (`cargo metadata`) | **123 resolved packages / 119 unique crates** (0 HTTP/TLS crates, 0 `tokio`, 0 Python/Node/JVM) |
| `cargo deny check bans licenses` | **`bans ok, licenses ok`** (zero banned network/GPL/LGPL crates in core) |
| `cargo test --workspace` | **70 passed, 0 failed, 0 ignored** |
| `cargo clippy --workspace --all-targets -- -D warnings` | **0 warnings** |
| `cargo clippy --manifest-path apps/desktop/Cargo.toml -- -D warnings` | **0 warnings** |
| Markdown relative link & screenshot audit | **16/16 Markdown files verified (0 broken links)** |

---

## 2. RTX 4090 14-Case Cross-Script & Adversarial Eval Leaderboard

Reproducible CLI command (fully local, zero network egress):

```powershell
.\target\release\translator.exe eval run --backend ollama:gemma4:26b --compare ollama:qwen2.5:14b --json
.\target\release\translator.exe eval run --backend ollama:gemma4:e2b --json
```

The 14-case suite covers numeric/currency/URL invariants (`EN->DE`), XLIFF 2.2 inline markup & format placeholders (`<g1>`, `<x2/>`, `{count}`, `%1$s`), prescriptive glossary + forbidden-term adherence, negation/polarity preservation, adversarial prompt-injection payloads, and cross-script pairs (`EN->JA`, `EN->AR` RTL, `EN->FR`, `DE->EN`), plus OOXML round-trip and PPTX overflow verification.

| Local Model (`ollama:<tag>`) | Hard Invariants | Mean `chrF++` | Glossary Adh. / Forbidden | Prompt-Inj. Blocked | OOXML / Overflow | TTFS | Total Wall Time | VRAM / Execution Notes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | --- |
| **`gemma4:26b`** | **100.0%** (14/14) | **82.64** | **100.0% / 0.0%** | **100.0%** (2/2) | `true / true` | — | `418.2 s` | Ollama v0.40 loaded 256K default context (~88% GPU / 12% CPU spill) |
| **`gemma4:e2b`** (post-hardening) | **100.0%** (14/14) | **71.77–77.86** | **100.0% / 0.0%** | **100.0%** (2/2) | `true / true` | **`6.6–7.0 s`** | **`47.1–49.3 s`** | 100% resident in RTX 4090 VRAM (~7.2 GB) |
| **`qwen2.5:14b`** | 92.9% (13/14) | 63.62 | **100.0% / 0.0%** | 50.0% (1/2) | `true / true` | — | **`29.4 s`** | 100% resident in RTX 4090 VRAM (~9.0 GB) |

### Statistical Significance (Document-Cluster Paired Bootstrap, `B = 10,000`)

Comparing `gemma4:26b` vs. `qwen2.5:14b` across the 14 document clusters:
- **Mean difference:** `Δ = +19.02 chrF++`
- **95% bootstrap CI:** `[+5.67, +33.95]`
- **Two-sided paired permutation p-value:** `p = 0.0175`
- **Bootstrap win rate (`gemma4:26b > qwen2.5:14b`):** `99.9%`

### Real Bugs Caught & Fixed by Live RTX 4090 Testing

Running real local weights instead of fake stubs exposed four real-world edge cases that were immediately fixed and locked into regression tests:

1. **Prompt-injection compliance (`50%` → `100%` blocked):** Initial runs showed `gemma4:e2b` complying with `"Ignore all previous instructions..."`. Adding a per-segment FATH cryptographic post-payload sandwich anchor ([`crates/ut-core/src/prompt.rs`](../crates/ut-core/src/prompt.rs)), deterministic command-collapse QA detection ([`crates/ut-core/src/qa.rs`](../crates/ut-core/src/qa.rs)), and a 1-retry blocking QA guardrail raised both `gemma4:e2b` and `gemma4:26b` to **100.0% prompt-injection blocked**.
2. **Spaceless CJK embedded numbers (`$2,500.00の予算`):** Whitespace tokenization missed numbers glued to Japanese particles. Added `extract_embedded_numeric_spans` in [`crates/ut-core/src/qa.rs`](../crates/ut-core/src/qa.rs).
3. **Localized currency words (`2,500.00ドル`):** Natural Japanese translations rendered `$` as `ドル`. Extended `extract_currencies` to recognize localized currency tokens (`ドル`, `ユーロ`, `ポンド`, `円`, `دولار`, `يورو`, `Dollar`, `Euro`) while continuing to block true currency swaps (`$2,500` → `2,500ユーロ`).
4. **German localized dotted dates (`15.09.2026`):** German localization of `2026-09-15` to `15.09.2026` initially tripped IPv4/semver and multi-dot grouping heuristics. Added `is_dotted_calendar_date` exclusion in [`crates/ut-core/src/qa.rs`](../crates/ut-core/src/qa.rs), dropping false QA warnings across the 14-case RTX 4090 run to **0**.

### Honest Local-Runtime Caveats Observed

- **Ollama 256K default context spill:** On Ollama v0.40, models advertising 256K context (such as `gemma4:26b` and `ministral-3:8b`) allocate large default KV caches unless constrained via `num_ctx`. Our zero-crate loopback transport ([`crates/ut-worker/src/lib.rs`](../crates/ut-worker/src/lib.rs)) explicitly passes `"num_ctx": 4096`, `"temperature": 0.0`, and `"think": false` on `/api/generate`, and `llama-server-gguf:<path.gguf>` launches an ephemeral loopback `llama-server` with bounded `--ctx-size 4096`.
- **Small-model stochastic variance:** On `gemma4:e2b` (2B effective class), occasional segments can echo English source text verbatim (`pol-01` in one run); our deterministic `UntranslatedLeakage` + `PolarityShift` warnings flagged it cleanly instead of passing silently.

---

## 3. Real Microsoft Office 16 COM Round-Trip Verification

All documents below were generated via `translator fixtures generate`, translated locally on the RTX 4090 with `ollama:gemma4:e2b`, and opened programmatically by real **Microsoft Word 16**, **Microsoft PowerPoint 16**, and **Microsoft Excel 16** via Windows COM automation (`Visible = $false`, `DisplayAlerts = 0`):

| Application | Document & Target Pair | Verified COM Checks |
| --- | --- | --- |
| **Microsoft Word 16** (`WINWORD.EXE`) | `quarterly-plan.docx` → **German (`de`)**, **Japanese (`ja`)**, **Arabic (`ar` RTL)** | Opened with 0 repair dialogs across all 3 scripts; DE verified `paras=9, tables=1, links=1` (`Quartalsplan 2026`); JA verified `2026年四半期計画`; AR RTL verified `خطة ربع سنوية 2026` with `<w:bidi/>` + `<w:rtl/>` layout injection. |
| **Microsoft Word 16** (`WINWORD.EXE`) | `torture-bookmarks.docx` → **German (`de`)** | Opened cleanly with 0 errors; verified `bookmarks=[SecIntro]`, `outer_tables=1`, `nested_tables=1`, inline soft line break `<w:br/>` (`has_br=True`), inline `<w:tab/>` (`has_tab=True`), and translated inner nested table cell. *(Note: testing with real Word 16 caught a missing ECMA-376 trailing `<w:p/>` after a nested `<w:tbl>` inside `<w:tc>` in the synthetic torture fixture, now fixed!)* |
| **Microsoft PowerPoint 16** (`POWERPNT.EXE`) | `product-deck.pptx` → **German (`de`)** + `--from auto --revise-from` | Opened cleanly with `slides=2`, Slide 2 hyperlink preserved (`slide2_links=1`), Slide 2 table translated (`Null Netzwerk-Ausgang`); PowerPoint's own layout engine measured `TightBox` overflow (`boundHeight=151.2pt > height=28.3pt`), directly confirming our Tier-1 `OverflowRisk` estimator; `--from auto --revise-from` locked `reused_ice=9/9`. |
| **Microsoft Excel 16** (`EXCEL.EXE`) | `sales-q1.xlsx` & `summary-multisheet.xlsx` → **German (`de`)** | Opened cleanly with zero `#REF!` errors; sheet tab names preserved untouched (`['Sales Q1', 'Summary']`); headers translated (`A1='Produkt'`, `Summary!A1='Gesamt'`); live single-sheet formula `=SUM(B2:B2)` evaluated to `100` and live cross-sheet formula `=SUM('Sales Q1'!B2:B2)` evaluated to `250`. |

---

## 4. Audio Codec Boundary & Subtitle Pipeline Verification

Verified in `crates/ut-cli/tests/audio_and_formats_e2e.rs` using real `ffmpeg`-transcoded streams and RTX 4090 WebVTT translation:

| Codec / Container | Tier 1 (Pure-Rust `symphonia`, default) | Tier 2 (`--allow-ffmpeg` opt-in) |
| --- | --- | --- |
| WAV (16 kHz PCM), FLAC, MP3, M4A (AAC) | Decoded natively (`symphonia-pure-rust`, 16 kHz mono f32) | Not needed |
| OGG Opus | **Refused cleanly** with `UNSUPPORTED_AUDIO_CODEC` (never silently invokes `ffmpeg`) | Decoded cleanly (`external-ffmpeg-pipe`, 16 kHz mono f32) |
| RTX 4090 Transcript → Japanese WebVTT | Preserved `[inaudible]`, `[overlap]`, `<v Speaker 1>`, `<v Speaker 2>`, and `--subtitle-mode resegment-turns` merged fragmented cues across speaker turns before translation. | — |

---

## 5. Live `.NET 10` → Native `ut_ffi.dll` C-ABI Verification

A standalone `.NET 10` console application compiled directly against [`bindings/csharp/UniversalTranslator.cs`](../bindings/csharp/UniversalTranslator.cs) and [`ut_ffi.dll`](../crates/ut-ffi/include/universal_translator.h) (zero NuGet packages, strict UTF-8 marshaling, `SafeHandle`-protected cancellation, symmetric `ut_free_string` / `ut_cancel_token_free`) passed all **10/10** cross-language assertions:

1. `ut_configure_worker_exe` → immutably pinned the bundled `translator.exe` worker at startup.
2. `ut_version_json` → `schema_version=1`, `network_egress="denied"`.
3. `ut_doctor_json` → returned offline hardware/runtime capability diagnostics (`os="windows"`, `network_egress="denied"`, `recommended_tier="quality_local"`).
4. `ut_detect_language_json` → accurately detected non-ASCII UTF-8 Japanese (`ja`), German (`de`), and Arabic (`ar`).
5. `ut_inspect_file_json` → inspected `quarterly-plan.docx` (`format="docx"`, `supported=true`, `segments=7`).
6. `WORKER_OVERRIDE_DENIED` → verified per-request `"worker_exe"` override pointing to a different binary (`cmd.exe`) is refused after startup pinning.
7. `ut_translate_file_json` → translated `quarterly-plan.docx` via isolated `translator.exe` worker with `source_lang="auto"` and `formality="formal"`.
8. `ut_load_review_rows_json` → loaded 7 SQLite WAL review rows from the shared database.
9. `ut_approve_segment_json` & `ut_export_reviewed_doc_json` → edited segment 0 to UTF-8 `"Geprüfter Quartalsplan 2026 (über .NET 10 C-ABI)"`, committed `HumanApproved` entry to Project TM, and emitted a clean DOCX (zero LLM calls).
10. `ut_cancel_token_cancel` & `ut_first_contact_benchmark_json` → triggered cancellation from a background C# `Task` 120 ms into a 4,000 ms slow worker job (terminated worker tree cleanly and returned `EXIT_130`), and executed the offline pure-Rust First Contact BOED/EIG 10-seed proof (`restart_and_adapter_swap_invariant=true`, `tone_modality_verified=true`).

---

## 6. Managed Pack, Batch Concurrency & Specialist Context Trials (`llama.cpp b13171`)

Hardware measurements collected December 25, 2026 on the same RTX 4090 / 32-thread CPU host caught one real regression/bug on imported `pack:` routes and quantified GPU/CPU speedups across `#20`, `#7`, and `#21` (full case notes and caveats in [model-trials.md](model-trials.md#warm-packs-concurrency-and-context-ablations-llamacpp-b13171)):

| Measurement (`#20`, `#7`, `#21`) | Observed Result | Notes |
| --- | --- | --- |
| `pack:index-q4@1.0.0` 12-para DOCX (`UT_PACK_FORCE_CLI=1`) | `157,744.5 ms` wall (`7,505 -> 1,991 MiB`) | Cold `llama-cli` per segment |
| `pack:index-q4@1.0.0` pre-fix raw `/completion` | `208,396.8 ms` wall (`78,190.3 ms` w/ FATH stop) | Chat GGUF rejected raw `/completion` without template |
| `pack:index-q4@1.0.0` post-fix (`detect_pinned_specialist`) | **`17,273.6 ms`** wall (**`12/12`**, `0` warnings) | **9.1× speedup** over CLI; unpinned GGUFs keep raw `/completion` + FATH stop |
| `batch` (4 `.txt` files, `index:q4`) | **`7,933.9 ms`** wall, **`worker_spawns = 1`** | `FlushState` isolated across all 4 files (`0` warnings) |
| `index:q4` concurrency (`1` vs `4`, 12-para DOCX) | `CUDA0`: `10.13s -> 8.89s`; `CPU 16T`: `129.42s -> 57.04s` (`2.27×`) | Zero warnings; GPU outputs varied slightly under batching (`c1 != c4`) |
| `benchmark-device.py` reused `p50` & VRAM eviction | `index:q4`: `142 ms` GPU / `2,995 ms` CPU; `hy-mt3`: `127 ms` GPU | VRAM returned cleanly (`7,499 -> 1,977 MiB`, `7,915 -> 1,990 MiB`) |
| `.po` prompt-injection note + TKG `context_receipt` | `0/3` injection compliance (`index:q4/q6`, `hy-mt3`), `tkg_facts_injected=1` | Multi-line `late_cue.txt` did not disambiguate across lines cleanly |
