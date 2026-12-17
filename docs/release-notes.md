Preview 4 adds timed transcription, control over the tutor’s tools, CPU and GPU settings, and a way to compare possible word boundaries in unfamiliar writing. The unsigned archives contain the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download an archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. **Try sample** and **Run demo** show scripted output.
3. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.4/docs/local-models.md) to use installed models. Weights, inference runtimes and the optional Python speech environment come separately.

### Changes

- Transcribe a recording with Silero and Parakeet. Edit the words, export bilingual subtitles or use the transcript for a lesson. The CLI now needs `--asr fake` for a standalone demo transcription. Real translation backends reject scripted ASR for raw recordings.
- Choose the tutor’s tool budget and a second local model for worked examples. Compare a learner’s reply with a reference. A wording difference alone does not indicate a mistake.
- Check available memory and model integrity with `translator doctor --verify-models`. Leave device selection automatic or choose a CPU or a supported accelerator for managed llama.cpp models.
- Use **Split** in Discover to compare possible boundaries using evidence on other lines. No meanings are assigned.
- Audio decoding now bounds decoded samples and rejects malformed audio. The [validation report](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.4/docs/preview-4.md) includes real Windows and Linux inference results, the unedited transcript and known errors.

### Limits

The speech checks used synthetic audio. Live microphones, speakers, spontaneous conversation and overlapping speakers still need testing. Names and amounts can be misheard. Generated grammar explanations can be wrong. The French voice uses France French. Office documents may contain protected or untranslated content. PDF support covers structural inspection. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.4/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```

The CLI built from this revision with Rust 1.100.1 passed the [isolated CLI checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.4/scripts/test-offline.sh) under WSL on glibc 2.31. This test covered the CLI only.
