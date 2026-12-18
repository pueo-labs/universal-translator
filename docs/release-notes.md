Preview 14 adds side-by-side review for local batch jobs and improves how First Contact chooses its next question. The unsigned archives include the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/windows.md). **Try sample** and **Run demo** show scripted output.
3. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/local-models.md) to use installed models. Weights, inference runtimes and the optional Python speech environment come separately.

### New in Preview 14

- [Check one passage against a sign and a recording](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/paired-media.md) with `--evidence png wav`. Inspect the timed transcript and direct image translation alongside the two text drafts. This option requires separately installed local models.

- Open `review.html` beside the completed draft. See both translations, filter disputed lines and expand the return translations. The page works offline and contains private text. [Try the eight-line story](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/local-comparison.md).
- The folder watcher now recovers when an inbox disappears, reports troubleshooting hints and notices replaced files during retry delays. Keep work in a private local directory.
- [Replay the Korean departure time and seven fares](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/local-comparison.md#the-missing-departure-time). The checker understands more currency forms and additional Japanese and Chinese clocks.
- [Compare four question strategies](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/question-selection.md) in the CLI or open **Discover**, **First Contact**, **Synthetic test**. We now rank eligible questions directly and test corrections separately for each method. Results apply to a small generated system with a known inventory.

### Included from the Preview 13 test build

- [Run the optional batch comparison](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/local-comparison.md) with Index 9B and Hy-MT3 7B. Use Python 3.10 or newer with both local models installed. Keep the original and both drafts. Add a return translation or watch for new files. The runner handles short UTF-8 text files. Its working folder contains the full text.
- [Compare 720 translations across 15 languages](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/local-comparison.md#what-did-the-two-models-actually-do). Try an eight-line mystery and see when [a fluent draft changes the story](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/translation-practice.md). The new checks identify specific inconsistencies. They cannot certify accuracy.
- Plain text jobs now locate warnings by line and preserve the source on blocking errors. Checks recognize additional Korean and French clock formats, Korean currency endings and changes to protected links and addresses. [Replay the cases](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/translation-checks.md).
- [Explore unfamiliar writing](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/reading-unknown-scripts.md) with controls for misleading similarities, competing readings and held-out evidence.

### Known limits

Both models can agree on the same mistake. Paired media can flag disagreements. It cannot yet reconcile individual regions, Office edits or audio turns. Speech tests use synthetic samples. Names, amounts and spontaneous corrections need particular care. PDF support covers structural inspection. Protected Office content may remain untranslated. Discovery experiments with known words and generated languages cannot establish a reading of an unknown script. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
