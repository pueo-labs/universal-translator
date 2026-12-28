**Universal Translator v1.2.1** is a patch release fixing a revision-diff regression in comedy brief guards (#49, #50), building on v1.2.0's bilingual offline listening page, editable translation previews, two-way session terms and cancellable parallel HTTP requests. The C ABI stays at version 1.

### What changed since v1.2.0

- **Comedy revision diffs (#49, #50).** `comedy diff` now preserves `.utset` embedded brief guard warnings (protected facts, register rules and boundary guards) by reusing guarded checking on the loaded revision snapshot while keeping unchanged audio reuse estimates intact.

### Included from v1.2.0

- **Japanese rehearsal.** Prepare a [listening study](https://github.com/pueo-labs/universal-translator/blob/v1.2.1/docs/comedy.md#blind-listening-study) and give each person their own folder. Open `listen.html` locally, listen in Japanese or English and return ratings as JSON. The scorer keeps missing answers out of paired comparisons and rejects duplicate returns.
- **Desktop.** Edit a Windows selection preview before copying or replacing. Interpret now reverses temporary terms on replies and offers a confirmed **End session** action that clears drafts, turns and terms.
- **Integration.** Loopback HTTP supports 1 to 16 execution slots, project-scoped cancellation and overload responses. Operators can limit serialized input size. The offline OpenAPI document includes the new method.
- **Research.** First Contact keeps manual time ranges without inventing a recording digest. Earlier versions can require a digest when opening time-only observations. Review old digests against original media. Two reviewers can compare digest-linked glosses without printing their private answers.
- **Linux.** Release checks open 12 views on isolated virtual displays, inspect accessible controls and keyboard focus, then verify a Word document correction across fresh Ubuntu and Debian containers.

Read the [quick start](https://github.com/pueo-labs/universal-translator/blob/v1.2.1/README.md#quick-start), [service guide](https://github.com/pueo-labs/universal-translator/blob/v1.2.1/docs/local-service.md) and [remaining qualification work](https://github.com/pueo-labs/universal-translator/blob/v1.2.1/ROADMAP.md).

### Install and verify

1. Download the archive for your platform and `SHA256SUMS.txt`. Verify the digest with `Get-FileHash`, `sha256sum` or `shasum -a 256`. The binaries are unsigned. Verify GitHub build provenance with `gh attestation verify ARCHIVE --repo pueo-labs/universal-translator`.
2. Extract the whole archive and run `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can [add a shortcut](https://github.com/pueo-labs/universal-translator/blob/v1.2.1/docs/windows.md).
3. Run `bin/translator doctor --json` to check local dependencies. Translation weights and voice packs are separate. The default service backend is a synthetic demo.

### Limits

Stdio and native IPC remain serial. Parallel HTTP is for trusted local clients. Project names scope retries and provide no authentication. Physical audio, live assistive technology, listener comparisons, independent human language exchanges and film evidence still need separate qualification.

### Linux compatibility

Check your glibc version with getconf GNU_LIBC_VERSION before downloading. Linux x64 and ARM64 require glibc 2.39 or newer. The release workflow checks the CLI, desktop and shared library against this ceiling. It exercises the same x64 archive in Ubuntu 24.04 and Debian 13 containers with networking disabled, including a headless caption correction and WebVTT export.

For an older Linux installation, extract the **Source code** archive for this tag and use the following source build commands.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
