Preview 25 delivers Waves 4–8 of the [10× Roadmap Research](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.25/docs/10x-roadmap-research.md), advancing quality checks, format-wide QA parity, worker concurrency, Linux Landlock + Windows Job isolation, MCP resumability, PDF IR 2.0, and Japanese comedy prosody on top of Preview 24. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 25

- **Format-Wide QA Parity & Universal Monotonic Self-Repair (`#19`, `#2`, `#15`):** All 11 README formats plus Android `strings.xml`, `.ut-transcript.json`, audio-to-subtitles, and `translator pdf overlay` run `check_segment_qa`, strict placeholder parity (`find_printf_placeholders`), `pulldown-cmark` Markdown structural parity, `Past-K` acceptance gating, and bounded 1-attempt strictly monotonic verifier-guided repair (`fake:repair-on-retry`).
- **Blind Sealed Check Upgrade (`#15`, `#2`):** Unified clause-pair bindings, localized clock and month-day ranges, diacritic/exonym/kanji entity links, Dutch/English transfer verb rules, and Spanish negation fixes raise blind `docs/eval/twins-sealed.json` detection from `123 / 168` to **`141 / 168`** (`role 18->21/21`, `entity 0->15/21`, `0` good false alarms, `3` harmless false alarms; `twins-dev.json` `168 / 168`, `0` false alarms).
- **Warm Packs, Batch Reuse & Bounded Concurrency (`#20`, `#7`):** `pack:` automatically uses managed `llama-server-gguf:` (`--offline --no-cache-prompt --parallel <1..=8>`) with start/end SHA-256 verification; `run_batch` reuses one `SharedBatchWorker` across compatible files with `FlushState` isolation; `TranslateMany` IPC, `--concurrency <1..=8>`, `UT_LLAMA_PARALLEL`, and OOXML/TXT/subtitle worker prewarm speed up multi-segment jobs.
- **Specialist & TKG Context Delivery (`#21`):** Bounded, sanitized `section_heading`, `next_source`, `translator_notes`, `past_context`, and `fuzzy_examples` flow into `index` soft constraints, `hy-mt3` `[Background Information]` blocks, generic FATH `<ctx_nonce>` envelopes, multi-line Quick Text, and `HarnessRuntime` confirmed TKG facts (`context_receipt` accounting).
- **Linux Landlock LSM & Windows Job ActiveProcessLimit (`#17`):** Offline Linux workers add pure-`libc` Landlock ABI v1+ filesystem confinement alongside `seccomp-bpf` (`LLVM_PROFILE_FILE`-aware); Windows Job Objects add `ActiveProcessLimit = 4`; `translator __worker --sandbox-canary` verifies `fs_write_denied`.
- **Comedy Prosody & PDF IR 2.0 (`#13`, `#16`):** Offline `comedy check` / `comedy diff` expand to 36 Japanese homograph traps, `MISSING_PRE_PUNCHLINE_PAUSE`, `CUMULATIVE_BREATH_OVERLOAD`, and pause ratio / `pace_summary` reporting; PDF IR adds Form XObject extraction (depth/cycle bounded), wrapped prose merging + soft ASCII de-hyphenation, context propagation, and zero-script warning-annotated overlays (`render_bilingual_overlay_html_with_warnings`).
- **Resumable Budgeted MCP `2026-07-28` (`#22`) & Dependabot (`#23`):** `translator mcp-serve` adds `server/discover`, `outputSchema`, `structuredContent` + 20 KiB text cap, `SYNTHETIC_BACKEND` warnings, `time_budget_ms` checkpoint pauses, `ut_resume_job`, and `ut_cancel_job`, plus daily grouped `.github/dependabot.yml`.

Previous Wave 1–3 features remain included: Linux `x86_64`/`aarch64` `seccomp-bpf` offline socket denial, Unix `RLIMIT_CORE = 0`, Windows Job UI limits, `--sandbox-canary`, live `/repair` + redacted `translate_file` discourse checks, `/ToUnicode` PDF CMaps / `ocr-track`, `--syntax-compare`, Desktop **Home** `CompanionOrb`, bitemporal TKG, `translator tui` `/clear` zeroing, canonical PDF `SAME_PATH` refusal, and `--ephemeral`.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.25/docs/windows.md).
3. Inspect sandbox & device posture (`translator doctor --json`, `translator __worker --backend fake --sandbox-canary`), try bounded concurrency (`translator translate report.docx --to de --backend fake --concurrency 4`), check comedy prosody (`translator comedy check docs/examples/office-lights.utset --json`), or run `translator pdf extract|overlay|ocr-track` on local PDFs.

### Known limits

On `twins-sealed.json`, `27 / 168` adversarial cases (`time_swap` and `6` remaining `entity` cases) remain open. macOS App Sandbox entitlements, Windows `AppContainer`, scanned-PDF VLM/OCR execution (`#16`), real `llama.cpp` multi-slot throughput ablations, external MCP client tests, continuous microphone capture, physical speaker interruption, real video OCR tracks, Japanese listener trials, and manual screen-reader listening tests remain open across Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.25/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
