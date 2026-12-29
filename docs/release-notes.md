**Universal Translator v1.4.0** adds deterministic First Contact held-out pair rotation, complete disjoint K-fold cross-validation, variable opaque inventory evaluation, grounded correction isolation, and six planted negative controls (#3, #57), plus contradictory explicit Japanese minute-reading checks (#56). The C ABI stays at version 1.

### What changed since v1.3.0

- **First Contact held-out rotation, K-fold CV, correction isolation, and negative controls (#3, #57).** Adds `ut-first-contact::heldout` and `translator first-contact heldout-bench [--seeds 1..=512] [--budget 1..=18] [--folds 2..=6] [--json]` while keeping the legacy `first-contact benchmark` JSON contract unchanged. Permutes action and object ontology orderings per seed, rotates teachable six-pair held-out splits (`256` distinct splits across `256` seeds, `0` confident errors, active `1,490/1,536` at budget 6 and `1,536/1,536` at budget 8), partitions all 24 pairs across complete disjoint K-folds, evaluates variable opaque `3x5`/`4x6`/`5x7` inventories, verifies grounded correction isolation (`158/158` affected restored, `226/226` unrelated preserved, selective commitment retirement, and save/reopen parity), and passes six planted negative controls (hidden object, hidden action, planted single-fault corruption vs. `RobustSession`, contradictory shuffled signals, split leakage/unteachable rejection, and cross-partner isolation) (`docs/question-selection.md`).
- **Japanese minute-reading contradiction checks (#56).** Flags explicit `{display|reading}` annotations that contradict Japanese minute-counter sandhi in `comedy check` and short-film localization checks, with regression coverage in `ut-engine`.

### Included from v1.3.x and v1.2.x

- **Short-film localization harness and single-beat repair (#48, #54).** Optional embedded `.utset` `"storyboard"` section, `translator eval short-film` frozen development/held-out contrast splits, reveal-timing and deadpan-contrast checks, and non-destructive `translator comedy repair`.
- **Offline conversation captions and guarded playback replay (#10, #53).** Scripted conversation correction suites, guarded playback ledger blocking stale/superseded/post-stop speech, and `translator live-captions --playback`.
- **Offline run-manifest verification (#47, #52).** `translator manifest verify` checks `ut-run-manifest.v1` artifact digests and optional binary SHA-256 parity offline.
- **Japanese rehearsal.** Prepare a [listening study](https://github.com/pueo-labs/universal-translator/blob/v1.4.0/docs/comedy.md#blind-listening-study) and give each person their own folder. Open `listen.html` locally, listen in Japanese or English and return ratings as JSON. The scorer keeps missing answers out of paired comparisons and rejects duplicate returns.
- **Desktop and integration.** Edit a Windows selection preview before copying or replacing; loopback HTTP supports 1 to 16 execution slots, project-scoped cancellation, and overload handling; Linux release checks verify 12 views across Ubuntu and Debian containers.

Read the [quick start](https://github.com/pueo-labs/universal-translator/blob/v1.4.0/README.md#quick-start), [question-selection study](https://github.com/pueo-labs/universal-translator/blob/v1.4.0/docs/question-selection.md), [short-film localization guide](https://github.com/pueo-labs/universal-translator/blob/v1.4.0/docs/short-film-localization.md), [service guide](https://github.com/pueo-labs/universal-translator/blob/v1.4.0/docs/local-service.md) and [remaining qualification work](https://github.com/pueo-labs/universal-translator/blob/v1.4.0/ROADMAP.md).

### Install and verify

1. Download the archive for your platform and `SHA256SUMS.txt`. Verify the digest with `Get-FileHash`, `sha256sum` or `shasum -a 256`. The binaries are unsigned. Verify GitHub build provenance with `gh attestation verify ARCHIVE --repo pueo-labs/universal-translator`.
2. Extract the whole archive and run `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can [add a shortcut](https://github.com/pueo-labs/universal-translator/blob/v1.4.0/docs/windows.md).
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
