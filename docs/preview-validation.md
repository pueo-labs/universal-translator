# Reproducing the local preview

## Preview 9 checkpoint recovery

On Windows, Preview 8 returned error 3 when publishing the first Palenque comparison in a nested history folder. The final file would fit, but the staged path repeated the full destination name and job ID. The JSON report identified the failure while the test printed only empty standard error.

Preview 9 uses short random names in the destination directory. For long paths, it resolves the parent directory and leaves the final entry intact when calling [MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw). The test runner now includes the beginning of the structured report when standard error is empty.

The Windows build completed the previously failed comparison, then reused it on the second run. A separate directory containing accented and CJK characters produced a 324-character checkpoint path and reused it successfully. The frozen packet hash stayed unchanged. The interrupted test reused one completed result and computed the other 511. The number finished before termination can vary.

```powershell
cargo test --locked -p ut-store atomic::
$history = Join-Path $env:LOCALAPPDATA 'Universal Translator\Experiments\Field methods\Checkpoint recovery\Replays'
python -I -B scripts/research/repeat.py --translator target/release/translator.exe --history $history --seed 721170 --count 256 --interrupt
```

Build the CLI first or give the runner the extracted executable path. The interruption test targets a disposable child process. Use the same version when testing reuse because version changes can invalidate comparison keys. Checkpoints are distinct from user files. Other editors and filesystems can impose different limits.

## Earlier preview checks

The [research test loop](word-patterns.md#repeat-a-complete-local-run) uses only Python and the native CLI. It exercises three Swahili stages, independent scoring of generated word forms, printed symbols, held-out documents, retractions, fixed regression cases, record replay and optional interruption. Linux CI runs this suite in an isolated network namespace. The Windows package check reopens a saved study and drives all three stages and undo through the desktop.

For preview 3, see the [new model checks](model-trials.md) and [desktop workflows](guide.md). The package script also verifies attaching a deck and rejecting a non-HTTPS shortcut.

December 16, 2026. All inputs below were generated locally. No customer material, model download, live recording or public release is required. The [delivery plan](delivery-waves.md) records the remaining work.

## Windows package

Build the CLI, library and desktop from the same checkout. In PowerShell use a new destination. This example uses the repository root and honors an existing Cargo target directory.

```powershell
cargo build --locked --release -p ut-cli -p ut-ffi
cargo build --locked --release --manifest-path apps/desktop/Cargo.toml
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$dest = Join-Path 'target' ('preview-' + [guid]::NewGuid())
./scripts/package-windows.ps1 -Tag v0.1.0-preview.8 -ReleaseDir "$target/release" -Destination $dest
$zip = Get-ChildItem -LiteralPath $dest -Filter '*.zip'
$sum = Join-Path $dest 'SHA256SUMS.txt'
"$((Get-FileHash $zip.FullName).Hash.ToLowerInvariant())  $($zip.Name)" | Set-Content -Encoding ascii $sum
./scripts/test-windows-preview.ps1 -Archive $zip.FullName -Checksums $sum
```

For a received package, verify against a trusted checksum. Calculating your own checksum only establishes the bytes of your local build. The test requires exactly one matching entry and expands a trusted ZIP into a fresh directory. It temporarily uses a separate jobs database, empty registry and System32-only PATH. It checks the packaged DLL and skill file, renders Slint in software, inspects without a model, verifies missing-pack exit 3 and exercises Quick Text, two file jobs and a real Windows destination lock. A second save must have the staged digest and leave the occupied file intact. The test leaves a local `qualification.json` and synthetic files in the reported temporary folder.

Use `-Backend ollama:gemma4:e2b` only with that model already installed and running locally. Add `-Office` to open the synthetic reviewed copies, edit, save, reopen and render both slides using installed Word and PowerPoint. The test skips no assertions silently and stops if Office is already in use. The baseline demo uses `fake:expand` and the lock test uses `fake` independently of the selected backend.

## Preview 3 follow-up

The [Windows and isolated Linux results](model-trials.md) cover three translation models, six Office jobs, a sign correction, and slow server startup. The desktop shutdown test uses a child process in place of the recording helper. It verifies that closing the session cancels and reaps the child. It does not open an audio device.

## Office measurements for preview 2

The desktop test selects `slide:1/shape:2/p:0` and confirms the exact segment in Review. In a separate real-model run PowerPoint 16 measured the translated heading at 64.8 pt with 24.75 pt available inside shape 2. The reviewed title “Status” measured 21.6 pt. The [Office script](../scripts/test-office.ps1) saves both slide renders, `bounds.json`, and a PDF rendered by Word for inspection of the styled paragraph. It also reopens both edited documents. These measurements depend on the fonts, editor, translation and page setup.

## Earlier observations on this machine

- Windows x64 build 26300, RTX 4090, Ollama 0.40.21, `gemma4:e2b` Q4_K_M, digest `7fbdbf8f5e45a75bb122155ed546e765b4d9c53a1285f62fd9f506baa1c5a47e`. The runtime reported a 4,096-token context. No peak memory or model eviction measurement was made.
- The first Quick Text series used `Review the budget of 125 euros.` from English to German. All three outputs matched byte for byte with zero QA warnings. Single observations in milliseconds follow. The restart recreated the worker while the model could remain resident.

| Phase | Worker startup | Compute | Until validated output |
| --- | ---: | ---: | ---: |
| First | 111 | 7,270 | 7,383 |
| Reused | 0 | 342 | 342 |
| Restarted | 67 | 353 | 421 |

- The original local model trial translated seven DOCX segments with one skipped in 2,715 ms and ten PPTX segments in 3,582 ms. Both receipts were `partial` because embedded image text remained outside the Office translation. The deck flagged `slide:1/shape:2/p:0` for overflow. Approving `Quartalsplan 2026` and `<g1>Status</g1>` in separate documents preserved the inline structure. Word 16 opened nine paragraphs and PowerPoint 16 opened two slides. Further edits survived a second save and reopen. The shortened heading fit in the slide render. A literal German phrase and the untranslated image show why a successful structural check cannot certify fidelity.
- Synthetic controls include interrupted work, cancellation while a three-file batch runs, changed source and staged bytes, a wrong project or language pair, multiple pack versions, malformed local responses, protected tags and a shared CLI and FFI job. See [journey tests](../crates/ut-cli/tests/user_journeys.rs) and [local runtime tests](../crates/ut-cli/tests/local_runtime.rs).
- Windows used a clean app profile on an existing machine. The desktop check covers software rendering. Interactive desktop navigation is still unverified. The local CLI drove translation, review and export. There was no Windows packet capture or OS network block. A separately running Ollama instance can perform its own update activity. A doctor or receipt field describes policy only.

## Offline checks and security

```text
cargo fmt --all -- --check
cargo fmt --manifest-path apps/desktop/Cargo.toml -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo llvm-cov --workspace --locked --summary-only --fail-under-lines 80
cargo clippy --locked --manifest-path apps/desktop/Cargo.toml -- -D warnings
cargo deny check bans licenses
cargo audit
cargo audit --file apps/desktop/Cargo.lock
```

For the preview 2 build, see the [local validation report](local-validation.md). For comparison, the preview 1 workspace passed 88 tests on Windows and 87 on Linux under WSL. Using Rust 1.100.1 and cargo-llvm-cov, Windows line coverage for preview 1 was 81.26% for the 14-crate workspace. The standalone desktop is built and linted separately. The checks do not measure desktop UI coverage.

A command-line regression test creates a synthetic project and imports a disposable pack. It checks that nested help, extra targets, duplicate database paths and unsupported removal options leave both intact. Explicit deletion of each test resource must still work.

On Linux, build the CLI and run `bash scripts/test-offline.sh target/release/translator`, adapting the path for `CARGO_TARGET_DIR`. The script requires `unshare -rn`. On Ubuntu x86_64 under WSL the isolated version, doctor, fixtures, preset, inspection, file, prompt, evaluation, encounter benchmark, quick and replay checks succeeded with synthetic backends. A namespace without external routes demonstrates offline operation for those commands. It does not qualify third-party model servers.

Both lockfiles now use the updated SQLite binding for [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459.html). The dependency audits reported no remaining vulnerability advisories. Desktop still reports seven unmaintained transitive crates, `bincode`, `chrono`, `pin-utils`, `ttf-parser`, `zbus_names`, `zvariant` and `zvariant_derive`. Track upstream replacements without suppressing advisories. The checks also cover worker cancellation, loopback response completeness and output recovery. External model binaries, a hostile local administrator and OS sandbox enforcement remain outside this result.

## Additional local trials

Use the CLI from the build or the archive. Choose a fresh folder for fixture generation and distinct output names.

```text
translator fixtures generate sample
translator detect "OK" --json
translator detect "OK" --from en --to de --json
translator eval index-prompt --file docs/index-examples.json --json
translator eval quick --text "Review the budget of 125 euros." --from en --to de --backend fake --json
translator replay sample/turns.json --file sample/interview-sample.wav --from en --to de --backend fake --out sample/captions-demo.vtt --json
translator replay sample/turns.json --file sample/interview-sample.wav --from en --to de --backend fake --block one --text "Maria pays 12 euros." --json
```

**Timed and visual text.** The WAV contains tones with scripted annotations. Replay checks the original media digest, IDs, rectangular bounds and intervals. A correction applies to the selected block in that invocation. Keep the original packet for comparison. The JSON contains the original, correction and result. Times use half-open intervals in milliseconds, rectangles use pixel coordinates `[x,y,width,height]`. A null reading stays unreadable or inaudible. WebVTT is opt-in. These tracks do not start capture, run speech recognition, write translation memory or modify the media.

Use Windows PowerShell 5.1 with a locally installed OCR language and a slide render from the Office test. For the separate clip test, pass an existing FFmpeg executable with drawtext support. It generates a four-second MP4 and a local Windows stock voice with scripted annotations.

```powershell
powershell.exe -NoProfile -File scripts/read-image.ps1 -Image rendered-2.png -Output still.json
translator replay still.json --file rendered-2.png --from en --to de --backend fake --json
./scripts/test-clip.ps1 -Translator (Get-Command translator).Source -FFmpeg (Get-Command ffmpeg).Source
```

On the rendered slide Windows en-US OCR found eight lines including `EXIT 7`. Correcting one split German word left its original box intact. The local model left the sign unchanged, which returns `unchanged_review`. An explicit `EXIT` to `Ausgang` glossary produced `AUSGANG 7`. On the MP4, unguided results included `Torre 7` and `Tor 8`. Adding the travel term `Gate` to `Flugsteig` yielded consistent `Flugsteig 7` and `Flugsteig 8`. The spoken ticket price remained 12 euros on its own track. At 1,000 ms the sign disappeared and at 2,000 ms only the new sign appeared. This measures annotation handling and a translation failure case. Automatic video recognition remains unverified.

**Evidence without a partner.** Create a UTF-8 file named `lines.txt` containing `ma ku` and `na ku` on separate lines. The packet includes source text, so handle it as private data. Reopen either the packet or a permitted exported report after moving it. The command recomputes findings from the underlying sources and anchors.

```text
translator explore new archive.json --file lines.txt
translator explore anchor archive.json --document 1 --line 1 --signal ku --meaning cup --kind parallel
translator explore anchor archive.json --document 1 --line 2 --signal ku --meaning tray --kind name
translator explore report archive.json --out disputed.json --json
translator explore undo archive.json
translator explore report disputed.json --json
```

**An encounter.** The two-token exercise is synthetic. Agreements apply only to that session. Declining evidence with `--feedback skip` differs from negative feedback. Preserve the observation when correcting a mistaken example. Neither this exercise nor the archive claims to decipher an unknown language. `--no-export` restricts the built-in export command. It does not encrypt a local file or prevent copying stdout.

```text
translator first-contact init session.json --partner A --objects cup,lamp,tray --no-export
translator first-contact observe session.json --signal "ka lu" --action give --object cup
translator first-contact confirm session.json --event 1 --signal lu --meaning cup
translator first-contact observe session.json --signal "ka lu" --action give --object tray --correct-event 1
translator first-contact summary session.json --json
```
