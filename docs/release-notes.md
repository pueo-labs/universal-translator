Preview 6 lets you separate two phrases the recognizer combined, then practice translating one of them. Windows users can add the app to Start. The unsigned archives include the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.6/docs/windows.md). **Try sample** and **Run demo** show scripted output.
3. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.6/docs/local-models.md) to use installed models. Weights, inference runtimes and the optional Python speech environment come separately.

### Changes

- Select **Split** in Media, adjust the two phrases and confirm the estimated time. **Undo split** restores the previous caption and timing. Unchanged lines keep their translations even if their row numbers change.
- Select **Practice** on a translated line. Try your own answer before revealing the reference. Listen with a configured voice or ask an installed Ollama tutor for feedback. **Back to captions** clears the attempt and keeps the draft in Translate.
- The Windows installer verifies a local archive and adds a Start menu shortcut without editing the system PATH. Keep the previous version for rollback.

See [screenshots, model tests and limitations](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.6/docs/preview-6.md).

### Limits

The speech checks used synthetic audio. Live microphones, speakers, spontaneous conversation and overlapping speakers still need testing. Names and amounts can be misheard. Generated grammar explanations can be wrong. The French voice uses France French. Office documents may contain protected or untranslated content. PDF support covers structural inspection. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.6/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```

The CLI built from this revision with Rust 1.100.1 passed the [isolated CLI checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.6/scripts/test-offline.sh) under WSL on glibc 2.31. This test covered the CLI only.
