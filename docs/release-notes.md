Preview 8 adds word pattern discovery, source worksheets and repeatable local validation. The unsigned archives include the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/docs/windows.md). **Try sample** and **Run demo** show scripted output.
3. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/docs/local-models.md) to use installed models. Weights, inference runtimes and the optional Python speech environment come separately.

### Changes

- Open **Discover → Word patterns** to follow a wrong Swahili prediction, add counterexamples and see which new forms the evidence supports. [Reproduce the steps in the CLI](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/docs/word-patterns.md).
- Select **Allow exceptions** to test rules on larger word sets. Inspect supporting lines and exceptions. [Compare published noun forms](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/docs/word-patterns.md#independent-noun-forms) with held-out references.
- Export a line-aligned worksheet, fill in a few readings or grammar notes and import them atomically. A changed source, line or token fails validation.
- [Check rule candidates](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/docs/research-families.md) locally. Included tests use Python and the native CLI. External provider labels only exchange files. Optional Ollama experiments check for local weights and cap the context at 4,096 tokens.

### Also included from preview 7

- Generate text and printed symbol systems, select teaching examples and measure unseen combinations and abstention. [Run the experiment](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/docs/language-lab.md) without weights or network access.
- Resume document translation or compare a directory of transcriptions against frozen evidence. Inspect failed items, duplicates and conflicting readings before adding evidence.
- [Review a document](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/docs/guide.md#review-a-document) with original warnings, draft and warning filters, stale approval protection and partial export details. Drafts last for the session.

### Limits

The word learner covers changes at one end of a word and cannot establish meaning. The synthetic composition learner assumes four fixed roles. The Maya and Navajo checks cover cited transcriptions and words only. The speech checks used synthetic audio. Live microphones, speakers, spontaneous conversation and overlapping speakers still need testing. Names and amounts can be misheard. Generated grammar explanations can be wrong. The French voice uses France French. Office documents may contain protected or untranslated content. PDF support covers structural inspection. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```

The CLI built from this revision with Rust 1.100.1 passed the [isolated CLI checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.8/scripts/test-offline.sh) under WSL on glibc 2.31. This test covered the CLI only.
