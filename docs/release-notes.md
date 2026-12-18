Preview 12 lets you choose between likely languages in the editor and test which example would settle a question about an unfamiliar word ending. The unsigned archives include the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/windows.md). **Try sample** and **Run demo** show scripted output.
3. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/local-models.md) to use installed models. Weights, inference runtimes and the optional Python speech environment come separately.

### Changes since Preview 9

- [Compare a saved pair of text files](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/translation-checks.md) with `translator review check`. Replay 45 real model outputs offline. The checker now catches a missing 09:30 departure and recognizes localized digits, selected clock formats and additional negative expressions.
- Previews 10 and 11 were test builds. Preview 12 includes their changes and the corrections found during local validation.

- The Preview 10 candidate recognized Finnish but failed to translate it with Index. The app now includes prompt labels for every desktop language. The CLI checks Index language tags before loading a model. Use `detect` with `--to` and `--backend index:q4` to check the request without running inference. A configured prompt cannot guarantee a correct translation.

- Check the language before translation. If several languages fit, choose a name beside your text or add context. You can explore unknown text directly. Language recognition and installed model support are separate.
- Ten new Latin-script profiles and changes to how repeated clues count reduced incorrect labels from 729 to 30 in [a 2,100-sentence comparison](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/source-identification.md). The app withheld more answers and lost some correct Spanish labels. Short input remains difficult.
- Run `translator first-contact contrast` to [test a possible plural](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/count-contrast.md). Supply observations, inspect competing rules and see what to try next. This small offline experiment needs labeled replies.
- Finish active batch studies before switching versions. The CLI checks the version when reusing checkpoints.

### Also included from Preview 9

- Checkpoints and exports use short temporary names. Long Windows paths work with both create and replace. A local test recovered the original failed study and reused a 324-character checkpoint path. [Reproduce the recovery checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/preview-validation.md#preview-9-checkpoint-recovery).
- The research runner now reports batch errors even when the CLI returned them in JSON. Use the same CLI version to reuse checkpoints. A version change can require recomputation.
- [Compare 33 English to German outputs](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/field-experiments.md#translation-in-context) and run a controlled study of Finnish plurals. The recorded translation cases use Preview 8 and include failures with no warnings. The Finnish corpus is a separate download.
- Read [how linguists and translators work](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/field-and-translation-methods.md), from testing a possible meaning to reviewing a final file.

### Also included from Preview 8

- Open **Discover → Word patterns** to follow a wrong Swahili prediction, add counterexamples and see which new forms the evidence supports. [Reproduce the steps in the CLI](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/word-patterns.md).
- Select **Allow exceptions** to test rules on larger word sets. Inspect supporting lines and exceptions. [Compare published noun forms](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/word-patterns.md#independent-noun-forms) with held-out references.
- Export a line-aligned worksheet, fill in a few readings or grammar notes and import them atomically. A changed source, line or token fails validation.
- [Check rule candidates](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/research-families.md) locally. Included tests use Python and the native CLI. External provider labels only exchange files. Optional Ollama experiments check for local weights and cap the context at 4,096 tokens.

### Also included from Preview 7

- Generate text and printed symbol systems, select teaching examples and measure unseen combinations and abstention. [Run the experiment](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/language-lab.md) without weights or network access.
- Resume document translation or compare a directory of transcriptions against frozen evidence. Inspect failed items, duplicates and conflicting readings before adding evidence.
- [Review a document](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/docs/guide.md#review-a-document) with original warnings, draft and warning filters, stale approval protection and partial export details. Drafts last for the session.

### Limits

The word learner covers changes at one end of a word and cannot establish meaning. The synthetic composition learner assumes four fixed roles. The Maya and Navajo checks cover cited transcriptions and words only. The speech checks used synthetic audio. Live microphones, speakers, spontaneous conversation and overlapping speakers still need testing. Names and amounts can be misheard. Generated grammar explanations can be wrong. The French voice uses France French. Office documents may contain protected or untranslated content. PDF support covers structural inspection. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```

The CLI built from this revision with Rust 1.100.1 passed the [isolated CLI checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.12/scripts/test-offline.sh) under WSL on glibc 2.31. This test covered the CLI only.
