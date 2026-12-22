Preview 22 delivers Wave 2 of the [10× Roadmap Research](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.22/docs/10x-roadmap-research.md), adding coordinate-anchored local PDF text-span IR and non-destructive bilingual HTML overlays (`translator pdf extract|overlay`, `/pdf <path>`), syntax-boundary SimulST trigger comparison (`translator live-captions --syntax-compare`), and honest `WorkerSandboxAudit` isolation introspection with end-to-end zero-disk `--ephemeral` proof. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 22

- **Coordinate-Anchored Local PDF IR & Bilingual Overlays ([Issue #16](https://github.com/pueo-labs/universal-translator/issues/16)):** Added `extract_pdf_ir` and `render_bilingual_overlay_html` in `crates/ut-formats/src/pdf.rs` (pure-Rust `flate2`/`miniz_oxide` `rust_backend` with zero new workspace crates), multi-column reading order, math/code span protection, explicit `requires_ocr` flagging for scanned pages, bounded decompression-bomb limits (32 MiB input, 25k objects, 4 MiB/stream & 32 MiB cumulative inflation), HTML-escaped zero-script overlays, `/pdf <path>` in `crates/ut-engine/src/harness.rs`, and `translator pdf extract|overlay` with same-path overwrite refusal.
- **Syntax-Boundary SimulST Trigger Comparison ([Issue #10](https://github.com/pueo-labs/universal-translator/issues/10)):** Added `SyntaxReplayComparison`, `compare_syntax_trigger`, and `compare_syntax_trigger_file` in `crates/ut-engine/src/live_captions.rs` plus `translator live-captions <passes.json> --syntax-compare [--to <lang>] [--n 1..4]` comparing uniform `LocalAgreement-n` against syntax-boundary gated emission for SOV targets (`ja`, `de`, `ko`, `nl`).
- **Worker Isolation Audit & Zero-Disk Ephemeral Proof ([Issue #17](https://github.com/pueo-labs/universal-translator/issues/17)):** Added `WorkerSandboxAudit` and `worker_sandbox_audit()` in `crates/ut-worker/src/lib.rs` honestly surfacing stripped proxy variables and process containment while keeping OS kernel sandboxing enforcement explicitly marked open, paired with `ephemeral_mode_writes_zero_files_to_disk` in `crates/ut-cli/tests/agent_harness_e2e.rs`.

All Wave 1 and Preview 20 capabilities remain included: `verifier_guided_repair`, `/discourse` backed by scoped TKG terms, expanded bindings, 16-trap Japanese homograph/breath-mora comedy lints, executable morphology rules, the Pi-inspired Rust agentic harness (`Home`, `Alt+0`, `CompanionOrb`), bitemporal TKG, `translator tui`, and CaMeL document-taint enforcement.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.22/docs/windows.md).
3. Try coordinate-anchored PDF IR extraction & non-destructive HTML overlays (`translator pdf extract <file.pdf> --json`, `translator pdf overlay <file.pdf> --from en --to de --backend fake --out overlay.html`), `/pdf <file.pdf>` in `translator agent`, or `translator live-captions passes.json --syntax-compare --to ja --n 2 --json`.

### Known limits

On `twins-sealed.json`, baseline-checked detection remains `123 / 168` (`entity` substitutions outside Latin mid-sentence slots, `time_swap`, and Dutch `role` swaps remain open). Scanned-PDF local OCR/VLM decoding (`#16`), OS kernel worker sandboxing enforcement (`#17` `seccomp-bpf`/Landlock/`AppContainer`/App Sandbox + network canary tests), continuous microphone capture, physical speaker interruption, real video OCR tracks, Japanese listener trials, and manual screen-reader listening tests remain open across Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.22/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
