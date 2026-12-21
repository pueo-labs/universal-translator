Preview 16 adds a Comedy workspace, Japanese speech rehearsal and Linux x64 builds for Ubuntu 24.04 and Debian 13. The unsigned archives include the CLI, desktop and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.16/docs/windows.md).
3. The app looks for models already on the computer, including those of a local Ollama, and starts on the best fit. With none it says so. Follow [model and voice setup](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.16/docs/local-models.md) to add one. Weights, inference runtimes and the optional Python speech environment are not included.

### Try the Japanese dialogue

Open **Comedy** in the sidebar and choose **Open set**. Select `docs/examples/office-lights.utset` in the extracted archive. Edit the exchange without a model or use a local Ollama chat model to draft a joke, dialogue or longer set for a specific audience. **Compare drafts** switches between two versions. Save a set before starting another one.

With the optional [Japanese voice helper](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.16/docs/comedy.md#listen-and-revise), change a reading or pause, then rehearse either part while the app plays the other lines. Export both parts to WAV with captions, script and cue sheet. The helper checks script, timing and audio before reusing a previous take. Only reuse recordings you trust.

### Known limits

Japanese dialogue uses one synthetic voice. Review facts, names, readings and the fit for your audience before performing. Native listener and live performance trials are pending. Linux checks run without a display. Real microphones, speakers, desktop dialogs and screen readers still need hands-on checks. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.16/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. Preview 15 required 2.43 on x64. The release checks the CLI, desktop and shared library and runs the same x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
