Preview 15 rebuilds the desktop around a sidebar and a two-pane Translate view, starts on a model it finds on the computer, adds a two-way Interpret view and, on Windows, translates a selection in another application with Ctrl+Alt+T. The unsigned archives include the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/windows.md).
3. The app looks for models already on the computer, including those of a local Ollama, and starts on the best fit. With none it says so. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/local-models.md) to add one. Weights, inference runtimes and the optional Python speech environment are not included.

### New in Preview 15

- **A real model from the first launch.** The app no longer opens on a demo. It picks an installed model, remembers the one you choose and says plainly when none is installed. On one Windows PC, Qwen2.5 14B through Ollama on the processor translated two sentences in about a minute.
- **Sidebar and two panes.** The modes and this session's recent translations sit in a sidebar. Translate shows the original on the left and the result on the right. See the [guide](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/guide.md).
- **[Interpret](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/interpret.md)** translates a two-way conversation one turn at a time, typed or from five seconds of speech with the voice helper.
- **[Ctrl+Alt+T on Windows](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/shortcut-strip.md)** reads the selected text in another application, translates it and shows it in a small window on top with Copy, Open in app and Close. Password fields are refused. Start with `--no-shortcut` to turn it off. **Use selection** in the app reads the [last window's selection](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/selection.md) on request.
- **Keyboard and screen-reader names.** Every control has a name, shortcuts work before the first click and nineteen tests read the accessibility tree on each commit. No screen reader has been listened to yet. See [the checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/keyboard-and-screen-reader.md).
- **Source identification** gained ten language profiles and no longer mislabels close languages as often. See [the measurements](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/source-identification.md).
- **[Paired cases](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/check-cases.md)** measure what the translation checks catch and what they flag wrongly.
- **Decks and tracks.** Untranslated text on slide masters is named line by line, and per-frame text boxes can be linked into a corrected track.
- **[Live caption policy](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/live-captions.md).** A word is shown only after two recognition passes agree on it. This is a policy with tests, not a live captions feature.
- The record of what was run for each open issue is in the [delivery tests](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/delivery-waves.md).

### Known limits

The Ctrl+Alt+T strip was checked with test text boxes only, not with Word, browsers or terminals, and exists on Windows only. Interpret works one typed or five-second spoken turn at a time; it does not listen continuously. Captions for system audio are not built. Voice, the Save dialog and screen readers were not checked in this build. Language detection can be wrong on short text: in one check the Swedish sentence "Vi kommer hem i morgon kväll." was named as Slovak. Check the detected language before translating. Both models can agree on the same mistake. Paired media can flag disagreements. It cannot yet reconcile individual regions, Office edits or audio turns. Speech tests use synthetic samples. Names, amounts and spontaneous corrections need particular care. PDF support covers structural inspection. Protected Office content may remain untranslated. Discovery experiments with known words and generated languages cannot establish a reading of an unknown script. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
