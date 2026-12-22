Preview 23 delivers Wave 3 of the [10× Roadmap Research](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.23/docs/10x-roadmap-research.md), adding OS kernel worker process hardening (Linux `x86_64`/`aarch64` `seccomp-bpf` `AF_INET`/`AF_INET6` denial for offline backends, Unix `RLIMIT_CORE = 0`, Windows Job UI restrictions, `translator __worker --sandbox-canary`, and `doctor` `worker_sandbox` reporting), live `verifier_guided_repair` in the agentic harness (`/repair`) plus redacted document-wide `DiscourseTracker` checks in `translate_file`, and Type0 `/ToUnicode` PDF CMap decoding paired with `translator pdf ocr-track` manifests. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 23

- **OS Kernel Worker Hardening & Network Canary ([Issue #17](https://github.com/pueo-labs/universal-translator/issues/17)):** Added `crates/ut-model-ipc/src/sandbox.rs` (`apply_worker_process_hardening`, `is_offline_worker_backend`, upgraded `WorkerSandboxAudit` / `worker_sandbox_audit()`), Windows `JobObjectBasicUIRestrictions` in `crates/ut-model-ipc/src/supervisor.rs`, `run_worker_sandbox_canary` / `translator __worker --sandbox-canary`, and `worker_sandbox` inside `DeviceDoctorReport` (`translator doctor --json`). Loopback HTTP backends (`ollama:*`, `index:*`, `hy-mt3:7b`, `llama-server*`) remain unblocked on `127.0.0.1` while offline backends (`fake*`, `llama-cli:*`) deny `AF_INET`/`AF_INET6` sockets with `EPERM` on Linux.
- **Live Verifier-Guided Repair & Document Discourse Checks ([Issue #15](https://github.com/pueo-labs/universal-translator/issues/15), [Issue #1](https://github.com/pueo-labs/universal-translator/issues/1)):** Added `QuickSession::translate_candidate` in `crates/ut-engine/src/quick.rs`, wired `/repair <source> || <draft>` and non-fake auto-repair into `HarnessRuntime` (`crates/ut-engine/src/harness.rs`), and wired `collect_redacted_discourse_warnings` across stored document segments in `translate_file` (`crates/ut-engine/src/lib.rs`) using scoped `project:<id>` TKG `preferred_*` terms without leaking raw document text into receipts.
- **Type0 `/ToUnicode` PDF CMaps & Visual OCR Track Manifests ([Issue #16](https://github.com/pueo-labs/universal-translator/issues/16), [Issue #9](https://github.com/pueo-labs/universal-translator/issues/9)):** Upgraded `crates/ut-formats/src/pdf.rs` to parse bounded `/ToUnicode` `beginbfchar`/`beginbfrange` font maps, added `PdfOcrPageSlot` / `PdfOcrTrackManifest` / `export_pdf_ocr_track_manifest`, and wired `translator pdf ocr-track` in `crates/ut-cli`.

All Wave 1, Wave 2, and Preview 20 capabilities remain included (`extract_pdf_ir`, `render_bilingual_overlay_html`, `/pdf <path>`, `--syntax-compare`, expanded bindings, 16-trap Japanese comedy lints, executable morphology rules, Desktop **Home** `CompanionOrb`, bitemporal TKG, `translator tui`, and `--ephemeral`).

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.23/docs/windows.md).
3. Inspect sandbox guarantees (`translator doctor --json`, `translator __worker --backend fake --sandbox-canary`), try `/repair Pay 50 euros by Friday. || Zahlen Sie 99 Euro bis Freitag.` in `translator agent --ephemeral --backend fake`, or export scanned PDF queues with `translator pdf ocr-track <file.pdf> --json`.

### Known limits

On `twins-sealed.json`, baseline-checked detection remains `123 / 168` (`entity` substitutions outside Latin mid-sentence slots, `time_swap`, and Dutch `role` swaps remain open). Linux Landlock filesystem rules, macOS App Sandbox entitlements, Windows `AppContainer`, scanned-PDF VLM/OCR execution (`#16`), continuous microphone capture, physical speaker interruption, real video OCR tracks, Japanese listener trials, and manual screen-reader listening tests remain open across Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.23/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
