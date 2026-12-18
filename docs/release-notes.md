Preview 13 can compare two translations on your own machine, keep the reasons for each choice and resume an interrupted folder. The unsigned archives include the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/docs/windows.md). **Try sample** and **Run demo** show scripted output.
3. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/docs/local-models.md) to use installed models. Weights, inference runtimes and the optional Python speech environment come separately.

### New in Preview 13

- [Run the optional batch comparison](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/docs/local-comparison.md) with Index 9B and Hy-MT3 7B. Use Python 3.10 or newer with both local models installed. Keep the original and both drafts. Add a return translation or watch for new files. The runner handles short UTF-8 text files. Its working folder contains the full text.
- [Compare 720 translations across 15 languages](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/docs/local-comparison.md#what-did-the-two-models-actually-do). Try an eight-line mystery and see when [a fluent draft changes the story](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/docs/translation-practice.md). The new checks identify specific inconsistencies. They cannot certify accuracy.
- Plain text jobs now locate warnings by line and preserve the source on blocking errors. Checks recognize additional Korean and French clock formats, Korean currency endings and changes to protected links and addresses. [Replay the cases](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/docs/translation-checks.md).
- [Explore unfamiliar writing](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/docs/reading-unknown-scripts.md) with controls for misleading similarities, competing readings and held-out evidence.

### Known limits

Both models can agree on the same mistake. The comparison does not yet reconcile images, Office files or audio. Speech tests use synthetic samples. Names, amounts and spontaneous corrections need particular care. PDF support covers structural inspection. Protected Office content may remain untranslated. Discovery experiments with known words and generated languages cannot establish a reading of an unknown script. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.13/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
