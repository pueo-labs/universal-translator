Preview 17 adds offline comedy script validation, the selective caption undo ledger, targeted bug fixes, input-bound security hardening, and refreshed documentation. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 17

- **Offline Comedy validation & rehearsal hardening ([Issue #13](https://github.com/pueo-labs/universal-translator/issues/13)):** Added `translator comedy check` (works offline without a model or Python environment on plain scripts and `.utset` files) and a **Check script** action in the desktop Comedy view. Checks beats, `A:`/`B:` dialogue balance, text-estimated spoken duration, Japanese homophone reading traps (`十分`, `一日`, `何`, `明日`, `今日`), stage notes, duplicate lines, required phrases across `{display|reading}` annotations, and broken setup/callback edits. Worker comedy generation now retries short formats on missing phrases/errors and rejects cross-part duplicate lines in five-part sets. Desktop prompts before discarding edited Comedy scripts on close or **New set**. `scripts/local_voice.py` adds `--check-script`, symlinked folder rejection, and partial-bundle cleanup on error.
- **Selective caption undo foundation ([Issue #12](https://github.com/pueo-labs/universal-translator/issues/12)):** Added `CaptionEditLedger` (`crates/ut-engine/src/captions.rs`) with per-field text/timing revision tracking, non-mutating undo preview, local `SelectiveUndoReceipt` status reporting, conflict refusal after later human wording edits (including edit-away-and-back) or split cues, post-restart `Unsupported` refusal, and WebVTT round-trip checks with planted timing-rollback rejection.
- **Bug fixes & security hardening:** Normalized pasted multiline caption edits in the desktop editor, added active worker cancellation of `curl` page loads and RFC 9110 case-insensitive MIME parsing, joined voice helper stdin threads cleanly with completion status, added UTF-16BE BOM support to OOXML XML decoding, cleaned up orphan `.ut-tmp.*` files on failed CLI output commits, and enforced 4 MiB regular-file bounds on glossary/preset loads plus 64 KiB text caps and directory-path refusals in `mcp-serve`.
- **Documentation:** Streamlined [README](../README.md) with scannable Quick Start and linked [guide](guide.md), [comedy](comedy.md), [delivery waves](delivery-waves.md), and [security](evaluation-and-security.md) docs.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.17/docs/windows.md).
3. Launch with an installed local model or local Ollama, or try offline Comedy validation with `translator comedy check docs/examples/office-lights.utset --json`.

### Known limits

Japanese dialogue uses one synthetic voice; blind native listener trials and multi-room live performances remain open. Real microphones, speakers, desktop dialogs, and manual screen-reader listening tests remain open on Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.17/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
