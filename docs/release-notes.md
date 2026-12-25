## Unreleased (main)

Adds Wave 4 enhancements on `main` (building on Preview 24):
- **Format-Wide QA Parity & Strict Masking (`#19`):** All 11 README formats plus Android `strings.xml`, `.ut-transcript.json`, audio-to-subtitles, and `translator pdf overlay` now run `check_segment_qa` and strict placeholder parity checks, prevent rejected drafts from entering `Past-K`, mask printf/`%@` placeholders (`find_printf_placeholders`), emit empty `msgstr` / `"needs_review"` on blocked localization units, and guard Markdown structure via `pulldown-cmark`.
- **Warm Packs & Batch Worker Reuse (`#20`):** `pack:` automatically uses managed `llama-server-gguf:` (`--offline --no-cache-prompt --parallel 1`) with start/end SHA-256 verification when `llama-server` is installed, and `run_batch` reuses one `SharedBatchWorker` across compatible files with mandatory `FlushState` isolation.
- **Specialist & TKG Context Delivery (`#21`):** Bounded, sanitized `section_heading`, `next_source`, `translator_notes`, `past_context`, and `fuzzy_examples` now flow into `index` soft constraints and `hy-mt3` `[Background Information]` blocks alongside generic FATH `<ctx_nonce>` envelopes, multi-line Quick Text gains local line context, and `HarnessRuntime` injects confirmed non-`web_untrusted` TKG facts with truthful `context_receipt` counters.
- **Resumable Budgeted MCP `2026-07-28` (`#22`) & Dependabot (`#23`):** `translator mcp-serve` adds `server/discover`, `outputSchema`, `structuredContent` + 20 KiB text cap, `SYNTHETIC_BACKEND` warnings, `time_budget_ms` checkpoint pauses, `ut_resume_job`, and `ut_cancel_job`, plus daily grouped `.github/dependabot.yml`.

---

Preview 24 completes Waves 1–3 of the [10× Roadmap Research](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.24/docs/10x-roadmap-research.md) with a final security hardening, bug-hunt, documentation, and QoL polish pass atop Preview 21–23. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 24

- **Security Hardening & Bug Fixes:** `translator tui` now zeroes and wipes transcript buffers on `/clear` (`crates/ut-cli/src/tui.rs`), `translator pdf` guards against canonicalized `SAME_PATH` aliases (`./report.pdf`, case variants) and symlink targets (`crates/ut-cli/src/main.rs`), `hardened_https_fetch` terminates `curl` immediately on oversized chunked streams (`crates/ut-cli/src/agent.rs`), and `/ToUnicode` CMap decoding deduplicates shared font CMap streams per page (`crates/ut-formats/src/pdf.rs`).
- **QoL & Responsiveness Polish:** Desktop Home routes `/repair` asynchronously so local LLM repair keeps `CompanionOrb` responsive and cancellable (`apps/desktop/src/agent.rs`), while CLI `translator doctor` and Desktop Doctor summaries display active out-of-process worker isolation and kernel sandbox status.
- **Documentation Sync:** Updated [10x-roadmap-research.md](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.24/docs/10x-roadmap-research.md), [evaluation-and-security.md](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.24/docs/evaluation-and-security.md), and the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.24/ROADMAP.md) to reflect shipped Waves 1–3 cleanly alongside remaining open hardware, kernel, and human trials.

Previous Wave 1–3 features remain included: Linux `x86_64`/`aarch64` `seccomp-bpf` offline socket denial, Unix `RLIMIT_CORE = 0`, Windows Job UI limits, `--sandbox-canary`, live `/repair` + redacted `translate_file` discourse checks, coordinate-anchored PDF IR / `/ToUnicode` CMaps / bilingual HTML overlays / `ocr-track`, `--syntax-compare`, Desktop **Home** `CompanionOrb`, bitemporal TKG, `translator tui`, and `--ephemeral`.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.24/docs/windows.md).
3. Inspect sandbox & device posture (`translator doctor`, `translator doctor --json`, `translator __worker --backend fake --sandbox-canary`), try `/repair` in `translator agent --ephemeral --backend fake`, or run `translator pdf extract|overlay|ocr-track` on local PDFs.

### Known limits

On `twins-sealed.json`, baseline-checked detection remains `123 / 168` (`entity` substitutions outside Latin mid-sentence slots, `time_swap`, and Dutch `role` swaps remain open). Linux Landlock filesystem rules, macOS App Sandbox entitlements, Windows `AppContainer`, scanned-PDF VLM/OCR execution (`#16`), continuous microphone capture, physical speaker interruption, real video OCR tracks, Japanese listener trials, and manual screen-reader listening tests remain open across Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.24/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
