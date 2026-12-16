This unsigned preview includes a native desktop app and CLI for Windows x64, macOS Apple silicon, and Linux x64 and ARM64.

### Get started

1. Download the archive for your platform and `SHA256SUMS.txt`. Compare the SHA-256 digest with the matching filename. Use `Get-FileHash` on Windows, `shasum -a 256` on macOS or `sha256sum` on Linux.
2. Extract the entire archive. Open `bin/ut-desktop` or `bin/ut-desktop.exe` on Windows. **Try sample** runs a labeled demo. **Open file** inspects a document without a model.
3. For real translation, choose an installed local backend. Model weights and recognition engines come separately. Run `bin/translator doctor` to check this machine.

### What to try

- Quick Text keeps the last result visible, supports cancellation and asks for more evidence when the source is uncertain.
- Translate a Word or PowerPoint copy, review warnings and approve a correction for the document or save it to the project. Retry a locked save without translating again.
- Run `translator fixtures generate demo` for synthetic documents and scripted audio examples. See `docs/preview-validation.md` for local checks, timed replay, visual text and evidence workflows.

### Limits

A partial receipt can include untranslated text in images or protected fields. Check formatting and meaning before relying on a result. Office 16 reopen tests were performed on Windows. Other editors and interactive desktop accessibility need separate checks. Media replay uses annotations. Live capture, signed installers and mobile apps are outside this preview.
