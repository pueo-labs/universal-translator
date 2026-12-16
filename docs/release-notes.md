Preview 2 adds passage review, visual captions and two ways to work with unfamiliar text. It includes the native desktop, CLI and libraries for Windows x64, Apple silicon, Linux x64 and Linux ARM64. The archives are unsigned.

### Try it

1. Download the archive for your platform and `SHA256SUMS.txt`. Compare the SHA-256 against the entry for that filename using `Get-FileHash`, `shasum -a 256` or `sha256sum`.
2. Extract the entire archive. Open `bin/ut-desktop` or `bin/ut-desktop.exe`. **Try sample** inserts an editable train message. **Run demo** produces synthetic text.
3. Choose an installed model under **Model and project** to translate. Weights and recognition engines come separately. See the [real sample and RTX 4090 results](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.2/docs/local-validation.md).

### Changes

- The desktop follows the system theme by default. Choose **Light** or **Dark** to save a preference. Language menus show names and include an option for custom locale codes.
- Quick Text blocks lost formatting tags and numbers moved to the wrong formatted span. German and Thai checks recognize more ways to state a prohibition.
- Translate keeps blank lines, supports larger text, identifies mixed passages and lets you work on one passage at a time. The CLI can compare repeated requests with a reused or restarted worker.
- A PowerPoint warning can open its exact shape in Review. Check partial receipts for untranslated images and protected content before sharing a document.
- Transcript editing protects timestamps and inaudible markers. Bilingual captions keep the source and translation in the same turn, even when one language needs more space.
- Look and replay shows editable annotations over a still PNG or in a timed list. Correct one line, compare with the original, use a travel glossary or export captions. Scripted two-speaker replay uses the appropriate language direction for each turn.
- Discover retains sources and citations alongside proposed readings. First Contact keeps separate partner sessions, corrections and retractable agreements.
- The [guide](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.2/docs/guide.md) includes sample commands and recovery steps. The Windows package check now tests nine desktop scenarios.

### Limits

The media examples use annotations. Live recording, automatic video recognition, signed installers and mobile apps remain future work. Office 16 reopen checks cover the synthetic Word and PowerPoint documents on Windows. Interactive accessibility and other editors need separate checks.

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. The x64 archive uses glibc 2.43 symbols and the ARM64 archive uses glibc 2.39 symbols. These requirements apply to the CLI, desktop app and shared library.

For an older Linux installation, download the **Source code** archive for this tag and extract it. With Rust, Cargo and a C toolchain installed, run the following from the project root. Cargo may need network access to obtain missing build dependencies.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```

The CLI built from this revision with Rust 1.100.1 passed the [isolated CLI checks](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.2/scripts/test-offline.sh) there under WSL. This test covered the CLI only.
