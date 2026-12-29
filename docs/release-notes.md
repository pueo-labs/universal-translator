**Universal Translator v1.3.0** adds offline `ut-run-manifest.v1` verification (#47), offline conversation caption corrections and guarded `--playback` CLI replay (#10), and an offline context-aware short-film localization harness with frozen development/held-out contrast splits and non-destructive single-beat repair (#48). The C ABI stays at version 1.

### What changed since v1.2.1

- **Short-film localization harness and single-beat repair (#48, #54).** Reuses `.utset` v1 files via an optional embedded `"storyboard"` section without introducing a parallel project format. Validates 45 to 75 s duration envelopes, visual-context shot digests, deadpan visual-hyperbole contrast, unintended past-effort implications, literal gym slogans, faithful/serious factual invention leaks, premature punchline reveal timing, Japanese caption reading load and typography, and offstage gloss separation. Adds `translator comedy repair` for non-destructive single-beat edits with untouched-beat digest and earlier WebVTT cue continuity checks, `comedy diff` detection of unguarded wholesale rewrites, the synthetic fictional `docs/examples/craftsman-year-end.utset` fixture, and `translator eval short-film` with 12 development and 12 disjoint held-out text/shot contrast cases (`docs/short-film-localization.md`).
- **Offline conversation captions and guarded playback replay (#10, #53).** Adds scripted conversation correction suites, a guarded playback ledger blocking stale, superseded, or post-stop spoken output, and `translator live-captions --playback` CLI replay.
- **Offline run-manifest verification (#47, #52).** Adds `translator manifest verify` to validate `ut-run-manifest.v1` artifact digests (`--source`, `--out`, `--model-file`, `--langpack`, `--receipt-file`, and optional `--check-binary`) offline with fail-closed mismatch reporting.

### Included from v1.2.x

- **Comedy revision diffs (#49, #50).** `comedy diff` preserves `.utset` embedded brief guard warnings while keeping unchanged audio reuse estimates intact.
- **Japanese rehearsal.** Prepare a [listening study](https://github.com/pueo-labs/universal-translator/blob/v1.3.0/docs/comedy.md#blind-listening-study) and give each person their own folder. Open `listen.html` locally, listen in Japanese or English and return ratings as JSON. The scorer keeps missing answers out of paired comparisons and rejects duplicate returns.
- **Desktop.** Edit a Windows selection preview before copying or replacing. Interpret reverses temporary terms on replies and offers a confirmed **End session** action that clears drafts, turns and terms.
- **Integration.** Loopback HTTP supports 1 to 16 execution slots, project-scoped cancellation and overload responses. Operators can limit serialized input size. The offline OpenAPI document includes the full v1 method set.
- **Research.** First Contact keeps manual time ranges without inventing a recording digest. Two reviewers can compare digest-linked glosses without printing their private answers.
- **Linux.** Release checks open 12 views on isolated virtual displays, inspect accessible controls and keyboard focus, then verify a Word document correction across fresh Ubuntu and Debian containers.

Read the [quick start](https://github.com/pueo-labs/universal-translator/blob/v1.3.0/README.md#quick-start), [short-film localization guide](https://github.com/pueo-labs/universal-translator/blob/v1.3.0/docs/short-film-localization.md), [service guide](https://github.com/pueo-labs/universal-translator/blob/v1.3.0/docs/local-service.md) and [remaining qualification work](https://github.com/pueo-labs/universal-translator/blob/v1.3.0/ROADMAP.md).

### Install and verify

1. Download the archive for your platform and `SHA256SUMS.txt`. Verify the digest with `Get-FileHash`, `sha256sum` or `shasum -a 256`. The binaries are unsigned. Verify GitHub build provenance with `gh attestation verify ARCHIVE --repo pueo-labs/universal-translator`.
2. Extract the whole archive and run `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can [add a shortcut](https://github.com/pueo-labs/universal-translator/blob/v1.3.0/docs/windows.md).
3. Run `bin/translator doctor --json` to check local dependencies. Translation weights and voice packs are separate. The default service backend is a synthetic demo.

### Limits

Stdio and native IPC remain serial. Parallel HTTP is for trusted local clients. Project names scope retries and provide no authentication. Native Japanese speaker review, live local Japanese voice synthesis, physical audio, live assistive technology, listener comparisons, independent human language exchanges and film evidence still need separate qualification.

### Linux compatibility

Check your glibc version with getconf GNU_LIBC_VERSION before downloading. Linux x64 and ARM64 require glibc 2.39 or newer. The release workflow checks the CLI, desktop and shared library against this ceiling. It exercises the same x64 archive in Ubuntu 24.04 and Debian 13 containers with networking disabled, including a headless caption correction and WebVTT export.

For an older Linux installation, extract the **Source code** archive for this tag and use the following source build commands.

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
