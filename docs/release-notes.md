Preview 18 wires selective caption undo and occurrence-wide media updates into the desktop UI, adds offline comedy script and rehearsal-bundle diffing, and completes bounded file-read hardening across FFI, CAS manifests, engine inspection, and TMX/XLIFF imports. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 18

- **Desktop Captions Selective Undo & Independent Retiming ([Issue #12](https://github.com/pueo-labs/universal-translator/issues/12)):** Wired `CaptionEditLedger` into the desktop Captions view (`apps/desktop/src/captions.rs`, `ui/app.slint`). Editors can apply alternate readings (`Use suggestion`), adjust cue `start_ms`/`end_ms` independently (`Timing`), preview selective undo (`Undo suggestion`) with explicit **Cancel** vs. **Confirm undo**, and review compact `SelectiveUndoReceipt` status notices with conflict refusal after manual text overwrites or cue splits.
- **Desktop Media Occurrence Parity ([Issue #9](https://github.com/pueo-labs/universal-translator/issues/9)):** Added **Update occurrence (N)** alongside **Update line** in desktop Media (`apps/desktop/src/media.rs`, `ui/app.slint`), matching `translator replay --occurrence` by applying an edited wording across every block sharing the selected sign's `occurrence` ID while leaving separate signs with identical text untouched.
- **Offline Comedy Script & Bundle Diff ([Issue #13](https://github.com/pueo-labs/universal-translator/issues/13)):** Added `translator comedy diff <before.txt|.utset> <after.txt|.utset>` reporting beat-by-beat diffs, duration delta, `(role, reading)` audio-cache reuse vs. rerender counts, and callback breakage; added pure-stdlib `scripts/local_voice.py --diff <before_dir> <after_dir>` comparing saved `cues.json` durations and exact `pcm_sha256` reuse counts without requiring `numpy`.
- **Bounded File-Read & Staging Hardening:** Enforced a 4 MiB regular-file bound on FFI `glossary_path`, 1 MiB symlink-safe manifest reads and unique cleanup-safe staging temp names in `ut-registry`, 64 MiB regular-file bounds across `ut-engine` `inspect_file` and text/subtitle/localization routes, `is_file()` guards in `Track::open` and `live_captions::replay_file`, and 32 MiB regular-file bounds on CLI `tm import` and `review import-xliff`.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.18/docs/windows.md).
3. Launch with an installed local model or local Ollama, or try offline Comedy validation and diffing with `translator comedy check docs/examples/office-lights.utset --json`.

### Known limits

Japanese dialogue uses one synthetic voice; blind native listener trials and multi-room live performances remain open. Synthetic clip linking, real microphones, speakers, desktop dialogs, and manual screen-reader listening tests remain open on Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.18/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
