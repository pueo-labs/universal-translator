Preview 3 brings documents, pictures, short speech turns and text into one editor. It includes a local language tutor, an audience-directed joke writer and a reproducible evaluation set. The unsigned archives contain the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download an archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Choose **Try sample** and **Run demo** for synthetic output, or choose an installed model for a translation.
3. Open [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.3/docs/local-models.md) and the [guide](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.3/docs/guide.md). Model weights, llama.cpp, Ollama and the optional Python voice environment come separately.

### Changes

- Drag a file, paste text or open a shortcut. **Load page** explicitly contacts the HTTPS site. Check the extracted text before sending. Appearance follows the system by default.
- Translate with pinned Index 9B Q4 or Q6, or Hy-MT3 7B. Drop a picture for translation with a compatible vision model. The numeric checker now recognizes amounts inside parentheses before a sentence boundary.
- Select **Make a joke** with an audience or **Tutor** with a learning goal. Both support follow-ups with a local chat model. The Rust tutor can identify, translate and check text.
- With the voice helper, speak for five seconds or transcribe a short mono WAV. Check the words, translate and read the result aloud. Closing the app stops the voice helper. English, German and French voices were exercised with synthetic material.
- The [multimodal tests](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.3/docs/model-trials.md) separate transcription mistakes from translation and voice readback. The [research roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.3/docs/decipherment.md) defines eight historical research targets.

### Limits

This preview handles individual speech turns. Physical microphone, speaker and accessibility checks remain open. Spoken and visual output can omit words. The current French voice uses France French. Creative quality varies with the model. Office documents can have untranslated protected content, and PDFs have structural inspection only. See the [project roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.3/ROADMAP.md) for open work.

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```

The CLI built from this revision with Rust 1.100.1 passed the [isolated CLI checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.3/scripts/test-offline.sh) there under WSL. This test covered the CLI only.
