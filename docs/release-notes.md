Preview 5 lets you replay a caption, correct a misheard word and update the affected translation. Discover can check a separate transcription against your existing evidence. The unsigned archives contain the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download an archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. **Try sample** and **Run demo** show scripted output.
3. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.5/docs/local-models.md) to use installed models. Weights, inference runtimes and the optional Python speech environment come separately.

### Changes

- Review the source and translation side by side. Export the original, the translation or both. Save your transcript and drop it into Translate to resume.
- Play one interval from a matching recording. The app checks the recording fingerprint before playback. Older transcripts remain editable as text.
- Keep corrections in memory during review. Invalid intervals, duplicate IDs, oversized transcripts, disguised playlists and unsafe subtitle markup have new safeguards.
- Choose **Compare file** in Discover to see which readings have citations, which conflict and which are still unknown. The comparison leaves the evidence unchanged.

See the [before and after screenshots, model tests and known errors](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.5/docs/preview-5.md).

### Limits

The speech checks used synthetic audio. Live microphones, speakers, spontaneous conversation and overlapping speakers still need testing. Names and amounts can be misheard. Generated grammar explanations can be wrong. The French voice uses France French. Office documents may contain protected or untranslated content. PDF support covers structural inspection. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.5/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```

The CLI built from this revision with Rust 1.100.1 passed the [isolated CLI checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.5/scripts/test-offline.sh) under WSL on glibc 2.31. This test covered the CLI only.
