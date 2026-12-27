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

Build the CLI, library and desktop from the same checkout. In PowerShell use a new destination. This example uses the repository root and honors an existing Cargo target directory. Use `scripts/test-windows-release.ps1` (`scripts/test-windows-preview.ps1` remains as a compatibility shim).

```powershell
cargo build --locked --release -p ut-cli -p ut-ffi
cargo build --locked --release --manifest-path apps/desktop/Cargo.toml
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$dest = Join-Path 'target' ('release-' + [guid]::NewGuid())
./scripts/package-windows.ps1 -Tag v1.0.0 -ReleaseDir "$target/release" -Destination $dest
$zip = Get-ChildItem -LiteralPath $dest -Filter '*.zip'
$sum = Join-Path $dest 'SHA256SUMS.txt'
"$((Get-FileHash $zip.FullName).Hash.ToLowerInvariant())  $($zip.Name)" | Set-Content -Encoding ascii $sum
./scripts/test-windows-release.ps1 -Archive $zip.FullName -Checksums $sum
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

## Wave 16: Real Office 16 COM (#1) and Preview 25 Linux containers (#14)

### Microsoft Office 16 COM and `index:q4` round-trips (`#1`)

Measured on Windows 11 with Microsoft Office `16.0` (Word build `16.0.20625`, PowerPoint/Excel build `20625`) and `index:q4` (`Index-Translate-9B.Q4_K_M.gguf`) after confirming no active user Word/PowerPoint/Excel processes:

- **Format coverage and untouched OOXML parts**:
  - `quarterly-plan.docx`: `18,147 ms` (`partial`, `7/7` translated, `1` locked content control skipped, `5/6` ZIP parts byte-identical, only `word/document.xml` changed; inline `<g1>`/`<g2>`/`<x1/>`/`<x2/>` preserved).
  - `torture-bookmarks.docx`: `12,765 ms` (`completed`, `3/3` translated, `0` warnings, `2/3` ZIP parts identical); Word `16.0` reopened `7` paragraphs and `1` bookmark cleanly.
  - `product-deck.pptx`: `19,438 ms` default (`partial`, `10/10` translated, `13/16` ZIP parts identical; surfaced `OVERFLOW_RISK` and `3` `NUMBER_MISMATCH` warnings on short table cells), `15,951 ms` with `--translate-master-text`. On a synthetic deck containing a static text box (`"Confidential internal draft"`) on `ppt/slideMasters/slideMaster1.xml`, default translation skipped the master (`10` segments, `MASTER_LAYOUT_SKIPPED`) while `--translate-master-text` translated it (`11` segments, `"Vertraulicher interner Entwurf"`, `12/16` ZIP parts identical); PowerPoint `16.0` opened, edited, saved (`SaveCopyAs`), and reopened the deck cleanly.
  - `sales-q1.xlsx` (`12,310 ms`, `4/6` ZIP parts identical) and `summary-multisheet.xlsx` (`14,545 ms`, `4/7` ZIP parts identical): all XML `<f>` formulas (`SUM(B2:B2)`, `IF(B3>50,"OK","LOW")`, `SUM('Sales Q1'!B2:B2)`) matched the source byte-for-byte. Excel `16.0` `CalculateFull()` evaluated `B2=100`, `B3=100` (`=SUM(B2:B2)`), `C3=OK` (`=IF(B3>50,"OK","LOW")`), and cross-sheet `Summary!B1=250` (`=SUM('Sales Q1'!B2:B2)`).
- **Review approval, file-lock recovery, and Office COM layout (`scripts/test-office.ps1`)**:
  - Approving `word/document.xml:p:0` (`"Quartalsplan 2026"`), `ppt/slides/slide1.xml:sp:2:p:0` (`"<g1>Status</g1>"`; omitting `<g1>` exited with code `2`), and `slide:2/shape:tbl0_c1/p:0` (`"Status"`) exported reviewed DOCX (`5/6` identical ZIP parts) and PPTX (`13/16` identical ZIP parts), while source fixture SHA-256 digests stayed intact.
  - Holding an exclusive Win32 write lock (`CreateFileW` with `dwShareMode=0`) on `locked-target.docx` caused `translate --collision overwrite` to exit `5` (`awaiting_output_commit`, locked target SHA-256 unchanged), and `jobs retry-save <job_id> --collision next-available --json` wrote `locked-target (2).docx` (`3,001` bytes).
  - `scripts/test-office.ps1` passed on Word `16.0` (`paragraphs 9`, `title Quartalsplan 2026`, `reviewed-word.pdf` `54,039` bytes, `roundtrip.docx` `13,736` bytes, saved edit reopened) and PowerPoint `16.0` (`slides 2`, heading height shrank from `64.8` pt [`exceeds_inner_height: true` for `"Kurze status-Zusammenfassungsschachtel"`] to `21.6` pt within `24.75` pt [`exceeds_inner_height: false` for `"Status"`], `before-review.png` `6,076` bytes, `rendered-1.png` `4,007` bytes, `rendered-2.png` `51,154` bytes, `roundtrip.pptx` `15,622` bytes, saved edit reopened).

### Offline Preview 25 Linux containers (`#14`)

Verified the published `v0.1.0-preview.25` tarball (`universal-translator-v0.1.0-preview.25-linux-x86_64.tar.gz`, SHA-256 `6580808d36a1c0786efb13ca0773df7ff31955b764a92895bc89530dc5e28bdb`) inside clean `--network none` `Ubuntu 24.04.5 LTS` (`glibc 2.39`) and `Debian GNU/Linux 13 (trixie)` (`glibc 2.41`) Docker containers with zero compilers/build tools (`gcc`, `g++`, `clang`, `rustc`, `cargo` absent):

- **ABI & dependencies**: `scripts/check-glibc.sh 2.39` passed (`translator`, `ut-desktop`, `libut_ffi.so` all need `glibc 2.39, libstdc++ none, CXXABI none`; a `2.35` ceiling exits `1`). `ldd` reported `0` missing shared libraries (`libgcc_s.so.1`, `libm.so.6`, `libc.so.6`, `/lib64/ld-linux-x86-64.so.2`).
- **Offline runtime checks**: After installing minimal runtime packages (`fonts-dejavu-core`, `fontconfig`, `python3`, `binutils`), both distros passed Python `ctypes.CDLL` against `lib/libut_ffi.so` (`ut_version_json` `0.1.0-preview.25` / `network_egress=denied`, `ut_doctor_json(0)`, `ut_detect_language_json`), `./bin/translator doctor --json`, software-rendered `SLINT_BACKEND=software ./bin/ut-desktop --render-screenshot` (`1710x1140` PNG, `103,601` bytes), and synthetic `translator replay --block one --text "Maria pays 12 euros." --out captions.vtt` WebVTT export.
- **Minimal-image font caveat**: Running `ut-desktop --render-screenshot` in a stripped `ubuntu:24.04` image *without* `fonts-dejavu-core`/`fontconfig` panicked in `i-slint-renderer-software-1.19.1/fonts/systemfonts.rs:71:54` (`unwrap` on missing system font). Packaging or launch notes should keep system fonts + `fontconfig` listed as a desktop runtime prerequisite.

## Wave G Qualification & Clean-Profile Coverage Receipt (`main` `d63003cb`)

Executed against `main` (`d63003cb`) with zero repo source edits and zero stray background processes or temporary directories left behind (`UT_LLAMA_CTX_SIZE=4096` where GPU models ran):

### Clean-profile Windows & Office 16 (`#11`, `#6`)

- **Compact `#11` clean-profile coverage receipt:** Isolated temporary `%USERPROFILE%`/`%LOCALAPPDATA%` and restricted `PATH` (`System32` + PowerShell only, no Rust/`cargo`), using SHA-256 verified packaged binaries (`translator.exe` `9a011526…`, `ut-desktop.exe` `6cfdab23…`, `ut_ffi.dll` `3eb87da3…`).
- **Pre-pack inspection & missing-pack handling:** `translator inspect` reported `supported=true` on synthetic `product-deck.pptx` (`10` segments) and `quarterly-plan.docx` (`7` segments); a corrupt `.docx` exited `4` (matching `SKILL.md`); missing-pack `pack:missing` exited `3` on CLI, and `ut-desktop --render-screenshot` (`85,589` bytes) displayed `"No installed pack for this selection (English to Japanese). Import it in Models or choose another model."`.
- **Pack import & RTX 4090 offline translation (`UT_NETWORK_EGRESS=denied`):** Imported `index-q4@1.0.0` (`sha256: 9cc6758b…`, `models verify` `verified=true`), then translated `quarterly-plan.docx` (`22,101 ms`, `partial`, `7/7`) and `product-deck.pptx` (`25,308 ms`, `partial`, `10/10`) with `network_egress="denied"`.
- **Lock recovery & crash-resume:** Holding a Win32 `FileStream` exclusive lock on `occupied.pptx` caused `exit 5` (`awaiting_output_commit`, `staged_sha256=59ee2c57…`); `jobs retry-save --collision next-available` finished in **`126 ms`** without re-inference (`saved_sha256==staged_sha256`, `occupied.pptx` `"untouched"`, source SHA-256 unchanged). Interrupting `fake:crash-after:2` and running `jobs resume` recovered all `7` segments cleanly.
- **Desktop UI, accessibility & Office 16 COM:** `ut-desktop --render-screenshot` (`System` theme, `95,078` bytes) and `scripts/test-accessibility.ps1` passed **`27/27` views** (`1.0`/`1.5`/`2.0` scales, `0` unnamed controls, `0` out-of-bounds controls, `0` focus escapes). Under PowerShell 7 (`pwsh`), `scripts/test-office.ps1` passed across Word `16.0` (`9` paragraphs, `Quartalsplan 2026`, `reviewed-word.pdf` `54,039` bytes, `roundtrip.docx` `13,736` bytes) and PowerPoint `16.0` (`2` slides, `Status`, heading height `64.8 -> 21.6 pt` within `24.75 pt`, `roundtrip.pptx` `15,619` bytes).
- **Honest caveats & unverified boundaries (`#11` / `#6`):** In Wave G (`d63003cb`), `scripts/test-office.ps1` failed under Windows PowerShell `5.1` with `NonRefArgumentToRefParameterMsg` on PowerPoint COM late-binding while passing in `pwsh` 7 (subsequently fixed in Wave H `9f010d54` and verified passing in both PS `5.1` and `7.6` in Wave I below). Physical macOS clean-profile packaging, live screen-reader listening (NVDA/VoiceOver/Orca), and interactive human IME input remain explicit unverified boundaries.

### Linux `d63003cb` containers & kernel sandbox proof (`#14`, `#17` Checkbox 3)

- **Archive & ABI (`ubuntu:24.04`, `rustc 1.101.0`):** Rebuilt tarball (`sha256: 6e3152e5c061ab1dacdc8dd89f47b33787a7a5709dd4816dbb188665e57e27f9`) passed `scripts/check-glibc.sh 2.39` across `translator`, `ut-desktop`, and `libut_ffi.so` (`glibc 2.39, libstdc++ none, CXXABI none`).
- **Zero-compiler `--network none` `Ubuntu 24.04.5 LTS` (`glibc 2.39`) & `Debian GNU/Linux 13 trixie` (`glibc 2.41`):** `zero_compilers=true`, `ldd_missing=0`, Python `ctypes.CDLL("./lib/libut_ffi.so")` (`ut_version_json` `network_egress="denied"`), `translator doctor --json` (`network_egress="denied"`, `linux_seccomp_offline_net_deny=true`, `linux_landlock_supported=true`, `core_dumps_disabled_on_worker=true`).
- **In-kernel worker confinement proof (`translator __worker --backend fake --sandbox-canary`):** Proved `core_dumps_disabled=true` (`RLIMIT_CORE=0`), `linux_no_new_privs=true`, `linux_seccomp_net_denied=true`, `linux_landlock_fs_confined=true`, `tcp_denied=true`, `udp_denied=true`, `outbound_tcp_denied=true`, `outbound_udp_denied=true`, `fs_write_denied=true`, and `profile_write_denied=true` on both distributions.
- **Offline recovery & headless UI:** Cold `fake:crash-after:2` (`exit 1` -> `jobs resume`), collision `retry-save` (`exit 5`, `awaiting_output_commit` -> `jobs retry-save --collision next-available` -> `/tmp/work/occupied (2).pptx`, `7,807` bytes, `occupied.pptx` `"untouched"`), `replay` WebVTT (`replay.vtt`, `demo.vtt`), and headless `ut-desktop --render-screenshot` (`launch.png`, `caption.png`, `ephemeral.png` via `HeadlessShotPlatform`, with `fonts-dejavu-core` + `libfontconfig1`; `tier2_ffmpeg_available=false` in minimal image) passed on both distros. Visible desktop displays and physical Linux audio hardware remain unverified under `#14`.

### Real vision clip & RTX 4090 stills (`#9`)

- **Synthetic multi-shot `clip.mp4` (`ffmpeg`):** `640x240`, `25 fps`, `80` frames (`3,200 ms`, `sha256: 59090b77…`) with panning `Bank` (`o1`, `o2` occluded 20 frames `800..1600 ms`), `Exit` (`o3`, `cut_link="text"`), hard scene cut (`2400 ms`), and post-cut `Bank` (`o4`).
- **RTX 4090 stills (`translator image --backend index:q4`):** `crop_o1_bank.png` (`15,010 ms`, `"Bank"`), `crop_o3_exit.png` (`10,971 ms`, `"Ausgang"`), and `frame0.png` (`11,871 ms`, `"Bank Bank Ausgang"`).
- **Occurrence tracking & seek isolation:** `translator replay link` (`80` frames, `2` shots, `4` occurrences, `7` blocks, `ambiguous_cut_refused=1`) + `translator replay --occurrence o1 --text "Commercial Bank" --backend index:q4` updated `o1-1`/`o1-2` to **`"Geschäftsbank"`** while leaving identical `o2` and post-cut `o4` untouched as `"Bank"`. Seeks (`200->1000->1800->2600->1800->1000->200 ms`) confirmed `0` stale occluded overlays at `1000 ms`, `0` old-shot overlays at `2600 ms`, and unchanged clip/PNG SHA-256 digests.

### Real speech pipeline (`#10`)

- **Synthetic multi-turn English WAV (`Piper en_US-lessac-medium`):** `14,438 ms` WAV (`sha256: 2107933f…`, generated in `1,772 ms`) with Speaker A + `0.84x` Speaker B, `Thursday->Tuesday`, `Elena->Alina`, `$450->$540`, `220 ms` overlap, and silence.
- **VAD, progressive ASR & commit policy:** Silero VAD (`167 ms`, 3 spans) + Parakeet TDT `28` progressive passes (`14,696 ms`) fed `translator live-captions` (`297 ms`):
  - `--sweep` (`n=1..4`): `superseded_played=0` across all `n`; at `n=2`, `23` words committed with `770 ms` median / `1,888 ms` max commit delay, `37` late disagreements, `0.7826` rev/word (`18` pending erased), and `0` committed erasure (`n=3`: `1,160 ms` median, `20` late disagreements).
  - `--syntax-compare --to de`: reduced mid-clause commits **`15 -> 0`** (`770 -> 1,160 ms` median, `9` cues).
- **Translation & German synthesis:** RTX 4090 `hy-mt3:7b` (`9,259 ms`, `6/6` cues translated; honest warnings: `NUMBER_MISMATCH` + `POLARITY_SHIFT` on `utt:3` `"no,$540."`, `LINE_LENGTH_EXCEEDED` cue 1, `READING_SPEED_EXCEEDED` cue 2) + Piper `de_DE-thorsten-medium` (`397 ms`, **`12,448 ms` WAV** `sha256: 37e8515b…`, **`0` stale superseded words spoken**). Live microphones, physical speakers, and spontaneous speech remain open under `#10`.

### Windows Notepad UIA & shortcut strip (`#4`)

- `scripts/test-selection.ps1` passed **`18/18`** (later expanded to `23/23` in Wave H/I below).
- Against real Windows 11 Notepad (`RichEditD2DPT`, `notepad-uia-sample.txt - Notepad`), positive selection read returned `accepted=true` (`42` chars, `sha256: 6a5aa9ea…`, `source="Notepad"`, `source_file_unchanged=true`), negative `no-selection` (caret) and `window-gone` (closed handle) controls behaved cleanly, and Notepad closed cleanly afterward.
- `scripts/test-shortcut-strip.ps1` passed **`12/12`** (later expanded to `15` cases in Wave H below). Multi-host browser/Word UIA, replacement back into targets, and non-Windows selection shortcuts remain open under `#4`.

## Wave H/I & Polish Qualification (`1d1747a7` & `532321fe`)

Executed across Wave H (`5d515ecd`, `6008553d`, `9f010d54`, `b56f5a57`), `1d1747a7`, Wave I live hardware/container runs, and Polish (`532321fe`):

### RTX 4090 `--langpack` Repair & GBNF `past_context` Isolation (`#5`, `#2`, `6008553d`, `532321fe`)

- **Direct `--langpack` batch parity (`hy-mt3:7b`, `--from qaa --to en`, 6 unseen 4-stem `Koro-Synth` sentences / 24 stems):**
  - Zero-shot batch (`22,248 ms` wall, `21,558 ms` receipt): `9.56 chrF++`, `0/24` (`0.0%`) stems, `0/6` verify, `mean_gloss_cov=0.0`, `0` warnings.
  - Direct `--langpack` batch (`20,432 ms` wall, `19,556 ms` receipt) with Wave H bounded 1-attempt strictly monotonic `verify_against_langpack` repair, MTOB `Past-K` suppression, and target word-order highlight (`specialist.rs`): **`69.24 chrF++`, `23/24` (`95.8%`) stems, `4/6` verify, `mean_gloss_cov=0.9167`**, `0` warnings — byte-for-byte identical to 6-spawn per-sentence (`43,578 ms` wall). Honest misses: 3-char `"oar"` missed `langpack.rs` `>= 4` prefix check (`target_contains_equivalent`), and `h5` dropped `-ti` `NEG`.
- **GBNF short-cell bleed (`product-deck.pptx`, `en -> de`, `index:q4`, fresh `--db`):**
  - Wave I (`1d1747a7`): `UT_LLAMA_GBNF=0` (`16,075 ms` wall, `7` warnings, `suspicious=3`, `3` `NUMBER_MISMATCH`, `tbl0_c2` = `"Null-Netzwerk-Ausgang"`) vs. `UT_LLAMA_GBNF=1` with `next_source` filtering only (`16,584 ms` wall, `4` warnings, `suspicious=1`, `1` `NUMBER_MISMATCH` on `tbl0_c2` `"Netzwerk-Ausgang 7"` via `past_context` `'7'`).
  - **Polish `532321fe` (`UT_LLAMA_GBNF=1`, `with_filtered_lookahead` stripping digit-bearing `next_source` AND `past_context` pairs on `<=80`-char zero-digit non-sentence cells while preserving prose sentences/digit-bearing cells):** **`tbl0_c2` (`"Zero network egress"`) = `"Null-Netzwerk-Ausgang"`, `0` `NUMBER_MISMATCH`, `suspicious: 0`, `translated: 10/10`, `elapsed_ms: 8,768` (`8,836 ms` wall), `3` remaining non-numeric structural warnings (`IMAGE_TEXT_UNHANDLED`, `MASTER_LAYOUT_SKIPPED`, `OVERFLOW_RISK`)**.

### Speech Session Guard, Bidirectional Audio & Japanese Comedy (`#10`, `#13`, `9f010d54`, `b56f5a57`)

- **`translator audio session-bench --json` (`SpeechSessionGuard` + `EchoSuppressionConfig`):** `all_passed=true`, `suppressed_echo_count=3`, `barge_in_count=1`, `barge_in_interrupted_cleanly=true`, `stop_guarantees_passed=true` (`0` post-stop spoken across `cancel`, `device_loss`, and `close`), `en->de` & `de->en` `stale_tokens_committed=0`, `late_disagreements=0`, `committed_erasure=0`.
- **Live bidirectional `en <-> de` pipeline (`Silero VAD v6.3` + `Parakeet TDT 0.6B v3` + `live-captions` + RTX 4090 `hy-mt3:7b` + `Piper`):**
  - `en->de`: `--syntax-compare` cut mid-clause commits **`2 -> 0`** (`3,445 ms` median, `8,523 ms` MT, `3,564 ms` DE WAV).
  - `de->en`: with `0.45x` German self-echo (`[300, 3864] ms`), recorded **`suppressed_echo_count=1`** (`7,382 ms` MT, `3,495 ms` EN WAV); `0` stale, superseded, or echo words spoken across both directions. Physical microphones/speakers and spontaneous speech stay open under `#10`.
- **RTX 4090 Japanese comedy pilot (`#13`):**
  - `ComedyBrief`/`ComedyFormatKind` (`OneLiner`/`SoloBit`/`TwoPersonExchange`) + `guard_comedy_script` (`phd_waves_e2e` `9/9`) and `DesktopComedyBrief` + `voice::start_with_availability` (`apps/desktop` `107 passed, 0 failed, 1 ignored`).
  - Spawned `gemma-4-26B-A4B-it-UD-Q4_K_M.gguf` drafted all 3 formats (`920 ms` / `1,015 ms` / `1,004 ms`); `comedy check --json` validated `cafe_lights.utset` (`6` beats, `27.6s`, `0` warnings; `ut-desktop --open-set` PNG `220,079 B`) and caught injected traps (`READING_TRAP`, `REQUIRED_PHRASE_MISSING`, `CALLBACK_MISSING`, `MISSING_PRE_PUNCHLINE_PAUSE`).
  - `comedy diff` showed `5/6` reusable beats (`unchanged=4`, `retimed=1`, `reworded=1`) + `CALLBACK_BROKEN` on setup removal; `local_voice.py --lang ja` exited `1` safely on missing Japanese neural voice (script SHA-256 unchanged, `bundle_dir_created=false`), while real Piper `en_US-lessac-medium` `--bundle`/`--reuse`/`--diff` achieved `exact_pcm_reused=3`, `changed_or_new_pcm=1`. Installed Japanese neural voices, blind listener ratings, and live two-room performances stay open under `#13`.

### Linux Xvfb X11, Office PS 5.1+7.6, Selection Guards & AppContainer Fix (`#4`, `#14`, `b56f5a57`, `1d1747a7`, `532321fe`)

- **Linux X11 (`xvfb-run`, `DISPLAY=:99`) inside `--network none` containers (`#14`, `532321fe`):** Wave I caught missing `libxkbcommon-x11-0` under Xvfb X11 (`Library libxkbcommon-x11.so could not be loaded`). Adding `libxkbcommon-x11-0` beside `libxkbcommon0` in `scripts/linux-preview.sh` (`532321fe`) passed `--network none` `Ubuntu 24.04` (`glibc 2.39`) and `Debian 13` (`glibc 2.41`) `xvfb-run` X11 tests: `0` compilers, `0` missing shared libs, mapped `1240x760` (`43,620 B` X11 PNG, `706,800` non-black px, `4,492` colors) + `--render-screenshot` (`73,346 B`) + `__worker --backend fake --sandbox-canary` (`seccomp_net_denied=true`, `landlock_fs_confined=true`). Physical desktop displays, audio hardware, and screen readers remain open under `#14`.
- **Office COM PS `5.1`+`7.6` (`9f010d54`) & Windows Preview (`532321fe`):** `scripts/test-office.ps1` `Invoke-ComMethod` COM fix passed `exit 0` in **both** PowerShell `5.1` (`5.1.26100.10248`) and PowerShell `7.6` (`7.6.11`) (`Word 16.0` `9` paras `Quartalsplan 2026`, `reviewed-word.pdf` `54,690 B`; `PowerPoint 16.0` `151.2 -> 21.6 pt <= 24.75 pt`). `scripts/test-windows-preview.ps1` updated `$nordic = 'Vi har en god dag i dag.'` (`source_choices=["Swedish","Danish","Norwegian"]`, `--choose-source sv` sticks), passing `package-windows.ps1` + `test-windows-preview.ps1` (`exit 0`, `532321fe`).
- **Desktop Selection Guards & Notepad (`#4`, `b56f5a57`):** `SelectionBackend`, `InsertPlan`/`InsertGuardError`/`verify_before_insert`/`execute_guarded_insert` verified cleanly; `scripts/test-selection.ps1` passed **`23/23`** (`fixture_unchanged=True`, `clipboard_unchanged=True`); live Windows 11 Notepad (`RichEditD2DPT`, `38` chars) verified `--read-selection-from` and safe `--verify-insert-from` refusal (`allowed=false`, `error="focus-changed"`, `mutated_target=false`, `clipboard_touched=false`); `scripts/test-shortcut-strip.ps1` expanded `12 -> 15` cases (`2/15` ran while Windows 11 screen was locked via `LogonUI.exe`, `13/15` foreground-keystroke cases safely refused). Browser/Word UIA, live target replacement, unlocked shortcut-strip sweep, and macOS/Linux shortcuts remain open under `#4`.
- **Windows `AppContainer` cancel fix (`1d1747a7`):** Fixed anonymous pipe-inheritance + direct `TerminateProcess` cancellation in [`crates/ut-model-ipc/src/supervisor.rs`](../crates/ut-model-ipc/src/supervisor.rs) (`hardening_e2e` **`15/15`** across 5 consecutive runs at default threads; pre-polish `1d1747a7` workspace + desktop combined **`489 passed, 0 failed, 3 ignored`**).

## Wave K `v1.0.0` Live Qualification & Issue `#44` (`cd78bb2`)

Executed December 26, 2026 on `main` (`9ffa8ad` for Wave K `#238`, followed by `cd78bb2` for Issue `#44`) with zero temporary directories, processes, or containers retained afterward (`D:\tmp-ut-v1` and `D:\tmp-ut-44` deleted, `git status --short` clean):

### Release Binaries, Windows Zip & Linux `glibc 2.39` Containers (`#6`, `#14`)

- **Builds (`cargo +stable` `rustc 1.101.0`):** `ut-cli` + `ut-ffi` (`1m 11s`) and `apps/desktop` (`4m 26s`) built `--locked --release`; `translator.exe --version` printed `universal-translator 1.0.0`.
- **Windows `v1.0.0` Zip & Clean-Profile Installer:** `scripts/package-windows.ps1 -Tag v1.0.0` produced `universal-translator-v1.0.0-windows-x86_64.zip` (`49,989,624` B, `sha256: f84fd48f93c0187e63430edff81d689275c7cea3e71ed4d4e920582b9eebd1d9`); `scripts/test-windows-release.ps1` (`test-windows-preview.ps1` shim) exited `0` (`1.0.0`, `19` checks, `quarterly-plan.docx` `7`, `product-deck.pptx` `10`, locked-save pass); `scripts/install-windows.ps1` installed `1.0.0` cleanly with shortcut pointing to `...\v1.0.0\bin\ut-desktop.exe --installed`.
- **Linux `x86_64` `glibc 2.39` Tarball & `--network none` Containers:** Built `--locked` in `ubuntu:24.04` `rustc 1.101.0` (`54,696,449` B, `sha256: c7fd8854f30afeeb83a13188380887be997decc6b9fcb55ae3bd913b01afbc2c`), passing `scripts/check-glibc.sh 2.39` (`glibc 2.39, libstdc++ none, CXXABI none` on `translator`, `ut-desktop`, and `libut_ffi.so`). (Honest note: `scripts/linux-release.sh build` targets Linux hosts via `rustc --print sysroot` and LF line endings on `scripts/release-references.txt`, so the Windows host built via Docker container stripping `\r`.) `scripts/linux-release.sh verify` (`linux-preview.sh` shim) passed (`exit=0`) on both `Ubuntu 24.04` (`glibc 2.39`) and `Debian 13` (`glibc 2.41`), and extended `--network none` container checks confirmed `zero_compilers=true`, `ldd_missing=0`, `libut_ffi.so` `ctypes` (`ut_version_json`/`ut_doctor_json` `network_egress="denied"`), `doctor --json` + `__worker --backend fake --sandbox-canary` (`linux_seccomp_net_denied=true`, `linux_landlock_fs_confined=true`, `fs_write_denied=true`), `--render-screenshot` (`102K`), and `xvfb-run -n 99` (`DISPLAY=:99`) X11 window `0x200003 "Universal Translator" 1240x760+0+0` (`706,800` non-black px, `2,370` Ubuntu / `2,368` Debian colors). Interactive physical displays, real Linux audio hardware, and screen readers remain open under `#14`.

### Multimodal Discovery `Solari` (`qas`) & `Koro-Synth` (`qaa`) on RTX 4090 (`#3`, `#5`, `#10`)

- **Pure-Rust `translator discover bench --seeds 4` (`Solari` `qas`):** `all_passed=true`, **`visual_cluster_purity=1.0`**, **`visual_word_boundary_f1=1.0`**, **`audio_unit_purity=0.7240`**, **`audio_lexicon_purity=0.7835`**, **`text_mdl_affix_f1=1.0`**, **`cross_modal_alignment_precision=1.0`**, **`negative_control_wrong_links=0`**, **`heldout_verified_passed=10/10`**, and all 6 exported artifacts verified (`2,903` B `solari-corpus.txt`, `21,991` B `solari-pack.json`, `291,308` B `solari-sample.wav` `9,102ms`, `106,600` B `solari-sample.png` `847x892`, `solari-heldout.txt`, `solari-reference-en.txt`). Direct CLI inspection on those artifacts gave `discover text` (`409` tokens, `118` vocab, `agglutinative_candidate`, `pa-`/`-re,-ra,-ti,-no,-ka,-ke,-ne`), `discover audio` (`16000` Hz, `14` clusters, `0.7689` silhouette), and `discover visual` (`22` clusters, `50` words).
- **Live RTX 4090 `hy-mt3:7b` (`Solari` `qas -> en`):** `detect --conformal` reported `is_ood=true, energy=-3.5595, prediction_set=[]`. Zero-shot (`99,965ms`) scored `11.37 chrF++` (`0/10` verify, `0.000` gloss_cov), while induced `--langpack` (`180,436ms`) reached **`41.62 chrF++`** (**`+30.25`**), **`9/10` verify**, **`1.0000` gloss_cov**, `0` warnings (`[8]` `pameliti` dropped `"not"`).
- **Wave M1 `langpack.rs` 3-char stems & `Koro-Synth` (`qaa -> en`) RTX 4090 (`hy-mt3:7b`):** `detect --conformal` reported `is_ood=true, energy=-3.6894, prediction_set=[]`. Direct `langpack verify` confirmed 3-char `pira => oar` -> `"oars"` passes (`1.0`). On 6 reconstructed vowel-harmonic 4-stem sentences (`koro2.pack.json`, 7 lexicon entries / 4 IGT examples): zero-shot (`115,725ms`) scored `14.96 chrF++` (`0/24` stems, `0/6` verify) while `--langpack` (`181,847ms`) scored **`28.33 chrF++`**, **`24/24 (100%)` stems**, **`4/6` verify**, **`1.0000` gloss_cov**, `0` warnings. Honest note: `koro2` yielded lower `chrF++` than Wave I's larger pack (`69.24 chrF++`, `23/24` stems, `4/6` verify) because the smaller reconstructed pack yielded bare SOV glosses + `"carry-NEG."` / `"carry."` caught on `h5`/`h6`, while `koro1` `h5` hit `"boat harbor oar does not carry."` (`verify=True`, `49.31 chrF++`; GPU shared with external PID `32436`).

### Japanese Two-Voice Comedy (`#13`), Selection (`#4`), First Contact (`#3`) & Speech (`#10`)

- **Two-voice Japanese comedy rehearsal (`pyopenjtalk-plus 0.4.1.post11`, `48000` Hz):** 6-beat A/B take (`ja-take1`) rendered `15.48s` (`247,680` frames at 16 kHz, `A: 0.0st/1.0x`, `B: -3.0st/1.06x`) with frame-exact WAV slice/SHA-256 parity; identical text `"スイッチ押す係です。"` rendered distinct A (`1,880ms`, `a8e8f517064a90df`) != B (`1,785ms`, `0f814cf6374a6308`) hashes. `--compare-takes` (`1.0` vs `1.15`) measured synthesized `15,480 -> 13,755ms` (`-1,725ms`, pause ratio `0.1421 -> 0.1599`; estimated `14,467 -> 12,868ms`). Editing 1 beat with `--reuse` + `--diff` yielded **`exact_pcm_reused=5, changed_or_new_pcm=1`** (`unchanged=5, reworded=1, delta_ms=-490`), `--practice A`/`B` passed (`PRACTICE_A_B_EXACT_MATCH: True`), missing-voice `-I -B` exited `2` (`Install pyopenjtalk-plus...`, zero bundle created, script SHA-256 untouched), and `comedy check` passed clean scripts (`brief_guard.passed=true`) while catching missing protected facts, register mismatches, boundary violations, and pun fallback markers. Installed independent Japanese neural voices, blind listener comparisons, and live two-room performances remain open under `#13`.
- **Windows guarded selection honest locked-session finding (`#4`):** Desktop session 1 had `FG_HWND=0` (locked screen): `scripts/test-selection.ps1` passed **`25/25`** non-foreground cases (`1..25`), stopping honestly at `L419` (`Could not focus duplicate-occurrence fixture`) for foreground live-replace cases `26..29`; `scripts/test-shortcut-strip.ps1` ran **`2/15`** (`13/15` foreground-keystroke cases safely refused due to `FG_HWND=0`); and Windows 11 Notepad (`RichEditD2DPT`, `HWND=6229832`) passed empty `no-selection`, selected read (`accepted=true`, `chars=35`), and safe `--verify-insert-from` + `--replace-selection-from` refusal (`focus-changed`, `mutated_target=false`, `clipboard_touched=false`, `doc_unchanged=True`, closed cleanly with `0` lingering Notepad processes). Browser/Word UIA, unlocked live target replacement, unlocked strip sweep, and macOS/Linux shortcuts remain open under `#4`.
- **`first-contact robust-bench --seeds 16` (`#3`) & `audio session-bench` (`#10`):** `robust-bench` passed `all_passed=true`, `wrong_confident_actions=0`, **`669/688`** active EIG vs **`631/688`** fixed (`+38`; `two_faults 116/128`, `declined_reply 128/128`, `synonyms 233/240`, `free_word_order 192/192`); `audio session-bench` passed `all_passed=true`, `suppressed_echo_count=3`, `barge_in_count=1` (`clean=true`), `stop_guarantees_passed=true` (`0/0/0` post-stop spoken), `stale=0, late=0, erasure=0`. Live human exchanges (`#3`) and physical mic/speaker capture + spontaneous speech (`#10`) remain open.

### Issue `#44` Deletion Preview & Guard Walkthrough (`cd78bb2`)

- **Workspace, Desktop & SQLite rollback verification (`+stable` `rustc 1.101.0`):** `fmt --check` and `clippy --all-targets -- -D warnings` passed (`0` warnings) across workspace and desktop; `ut-core` `66/66`, `ut-store` `12/12` (including temporary `BEFORE DELETE` SQLite trigger `ABORT` proving atomic rollback with zero rows removed across any table), `ut-cli` `8/8` + `86` E2E tests (`agent_harness` `5`, `audio_and_formats` `2`, `first_contact_cli` `3`, `format_checks` `1`, `hardening_e2e` `15`, `local_runtime` `6`, `mcp_e2e` `3` including `mcp_tools_list_exposes_zero_purge_or_delete_tools`, `phd_waves_e2e` `11`, `roadmap_waves_e2e` `11`, `user_journeys` `29` including `purge_preview_recovers_jobs_separately_and_enforces_all_negative_controls`), and `apps/desktop` `113 passed, 1 ignored` + `ephemeral_and_recovery_e2e` `2/2` (`build_purge_preview_dialog` + `execute_guarded_purge` `purge_tests` included).
- **Live two-job synthetic walkthrough (`LIVE_WALKTHROUGH_OK`):** Created two disposable synthetic projects/jobs in an isolated directory (`D:\tmp-ut-44`, deleted afterward), verified failed-job recovery (`jobs resume`) retained both jobs and original file hashes, confirmed bare `jobs purge <id>` refused (exit `2`) without altering the DB, confirmed wrong DB path refused (exit `4`) creating zero files, verified `--preview` -> changed-selection / stale token refused (exit `4`), confirmed valid `--confirm-token <scope_fingerprint>` purged only the target project while retaining the second project and original documents byte-identical, and confirmed post-purge token replay refused (exit `4`).

## Waves P–Q & Official `v1.0.0` Qualification

Executed December 26, 2026 across Waves P–Q on `main`:

### Targeted `+stable` Waves P–Q Baseline

- **Core & Desktop checks (`rustc 1.101.0`, `CARGO_TARGET_DIR=D:\cargo-targets`):**
  - `cargo +stable fmt --all -- --check` and `cargo +stable fmt --manifest-path apps/desktop/Cargo.toml --all -- --check`: exit `0`.
  - `cargo +stable clippy --locked --workspace --all-targets -- -D warnings` and `cargo +stable clippy --locked --manifest-path apps/desktop/Cargo.toml --all-targets -- -D warnings`: exit `0` (`0` warnings).
  - Wave P: `ut-audio` `24 passed; 0 failed; 0 ignored`, `ut-engine` `113 passed; 0 failed; 0 ignored`, `ut-first-contact` `51 passed; 0 failed; 0 ignored`, `ut-cli --bin translator` `8 passed; 0 failed; 0 ignored`, `ut-cli --test phd_waves_e2e` `12 passed; 0 failed; 0 ignored`, `apps/desktop` `118 passed; 0 failed; 1 ignored` (`discover::tests::*` + `a11y::*`), `ephemeral_and_recovery_e2e` `2 passed; 0 failed; 0 ignored`.
  - Wave Q: `hy_prompt` `Draft-Scaffold:` hoisting + `IGT-Parse:` suppression (`crates/ut-worker/src/specialist.rs`, `ut-worker` `31 passed; 0 failed; 2 ignored`) and monotonic `try_verified_scaffold_fallback` (`crates/ut-engine/src/lib.rs`, `ut-engine` `114 passed; 0 failed; 0 ignored`); `cargo +stable build --release --locked -p ut-cli -p ut-ffi` (`translator.exe --version` -> `universal-translator 1.0.0`) and `cargo +stable build --release --locked --manifest-path apps/desktop/Cargo.toml`, followed by the full `+stable` `v1.0.0` release gate (`--workspace`, `apps/desktop`, and `llvm-cov >= 80%`).

### Real-Image Vision (`docs/eval/bank.png`) & Cross-Speaker Tonal CMVN Audio

- **`docs/eval/bank.png` (`crates/ut-first-contact/src/visual_script.rs`):** $O(W \cdot H)$ integral-image Sauvola (`DarkOnLight`/`LightOnDark`) + Otsu auto-selection, dark-frame / thin closed panel-frame exclusion, `-12..+12 deg` projection-profile deskew + bilinear rotation (`estimated_skew_deg`, `binarization_mode`), and `16x16` + 2x2x4 Sobel HOG + Euler clustering decoded `bank.png` (which previously abstained) offline with `abstained=false`, `binarization_mode=sauvola_dark_on_light`, `estimated_skew_deg=0.0`, `reading_direction=left_to_right`, `script_class=abjad`, `line_count=1`, `word_count=10`, `glyph_count=37`, `unique_cluster_count=13`, `H1=3.3573`, `H2|1=1.3690`, `zipf_slope=0.8604` (`glyph_transcript`: `G00-G01-G02 G03-G04-G02-G05 G01-G02-G06-G07 G08-G09 G09-G10-G02-G02-G11 G00-G01-G02...`). Desktop `Unknown language` (`apps/desktop/ui/app.slint`, `apps/desktop/src/discover.rs`) exposes offline read-only **Inspect image** (`inspect_visual_file_summary`) and **Inspect audio** (`inspect_audio_file_summary`).
- **Live speech & negative control (`crates/ut-audio/src/acoustic_units.rs`):** Regularized per-utterance CMVN + `N=2` delta/delta-delta MFCCs + VTL-invariant `log(F2/F1)`/`log(F3/F2)` ratios, `:H/:M/:L/:R/:F` pitch-contour synthesis & speaker-median tone discovery (`tone_inventory_size`, `is_tonal_candidate`), `< 0.45` overlap word deduplication, and pure-sinusoid/beep spectral-richness negative control:
  - `fixtures/interview-sample.wav` (pure sine): `is_speech_like=false`, `abstained=true`, `duration_ms=1720`, `voiced_ratio=0.9790`, `cluster_count=0` (previously false-positive `4` fake words).
  - English Piper (`en_US-lessac-medium.onnx`, 3x `"The quick brown fox jumps over the lazy dog."`, 250ms gaps): `is_speech_like=true`, `abstained=false`, `duration_ms=7675`, `voiced_ratio=0.7430`, `cluster_count=24`, `motif_cluster_count=4`, `discovered_words=5`, `mean_silhouette=0.8167`.
  - Japanese `pyopenjtalk-plus 0.4.1.post11` (3x `"今日はとても良い天気ですね。"`, 250ms gaps): `is_speech_like=true`, `abstained=false`, `duration_ms=7565`, `voiced_ratio=0.9070`, `cluster_count=22`, `motif_cluster_count=5`, `discovered_words=5`, `mean_silhouette=0.8483`.
  - `Solari` (`qas`, `translator discover bench --seeds 4`): `all_passed=true`, `visual_cluster_purity=1.0`, `visual_word_boundary_f1=1.0`, `audio_unit_purity=0.9114` (vs. Wave K `0.7240`, **`+0.1874`**), `audio_lexicon_purity=0.9040` (vs. Wave K `0.7835`, **`+0.1205`**), `text_mdl_affix_f1=1.0`, `cross_modal_alignment_precision=1.0`, `negative_control_wrong_links=0`, `induced_pack_valid=true`, `heldout_verified_passed=10/10`.

### `Vaelor` (`qav`) + `Old Vaeloric` (`qao`) Stress Bench, Cognates & Compositional `langpack draft`

- **4-seed `Vaelor` (`qav`) + `Old Vaeloric` (`qao`) (`translator discover stress-bench --seeds 4`):** `+6 deg` tilted unevenly-lit noisy RTL glyph sheets, 3 lexical tones (`:H/:L/:R`) + 13 dB SNR cross-speaker speech, shuffled Old Vaeloric cognates + held-out split, VSO MDL morphology + induced pack + SVO scaffold + held-out verification, 4 adversarial controls (`0` wrong links, dark-framed two-panel card decoded), and 8 exported artifacts:
  - `all_passed=true`, `visual_abs_skew_deg_min=6.0`, `visual_rtl_all_detected=true`, `visual_cluster_purity=1.0`, `visual_word_boundary_f1=1.0`, `audio_tonal_all_detected=true`, `audio_min_tone_inventory_size=4`, `audio_unit_purity=0.9356`, `audio_lexicon_purity=0.8989`, `cognate_all_shifts_recovered=true`, `cognate_accuracy=1.0`, `cognate_heldout_accuracy=1.0`, `text_mdl_affix_f1=0.9231`, `heldout_scaffold_svo_ok=10/10`, `heldout_verified_passed=10/10`, `negative_control_wrong_links=0`.
  - Direct artifact CLI checks: `vaelor-sample.png` (`abstained=false`, `reading_direction=right_to_left`, `estimated_skew_deg=6.0`, `binarization_mode=sauvola_dark_on_light`, `script_class=abjad`, `line_count=14`, `word_count=37`, `glyph_count=185`, `unique_cluster_count=12`); `vaelor-sample.wav` (`is_speech_like=true`, `abstained=false`, `duration_ms=3980`, `voiced_ratio=0.6729`, `cluster_count=22`, `motif_cluster_count=3`, `tone_inventory_size=4`, `is_tonal_candidate=true`, `mean_silhouette=0.2712`, `spans=31`, `discovered_words=3`).
- **Historical cognate & sound-law solver (`crates/ut-first-contact/src/cognate.rs`, `translator decipher cognates`):** Articulatory IPA/ASCII feature vectors + weighted Needleman-Wunsch + EM over mass-balanced `(N+1)x(M+1)` null-sink Sinkhorn transport + positional (`Initial`/`Medial`/`Final`/`Any`) positive PMI sound-law inference + 20-trial C/V-template permutation-null calibration + 3-stage abstention gate (`0` false cognates on unrelated/shuffled controls). On `vaelor-unknown-words.txt` vs. `old-vaeloric-known.json`: `abstained=false`, recovered `4` sound laws (`t->r`, `p->v`, `k->x`, `a->o` medial), `24/24` (`1.000`) cognate accuracy (`precision_estimate=0.8738`, `null_p95_similarity=0.7505`), exported `24`-entry pack.
- **`$0` zero-LLM `langpack draft` vs. live RTX 4090 `hy-mt3:7b` (`crates/ut-engine/src/langpack.rs` `build_compositional_scaffold`):**
  - Zero-LLM `langpack draft --to en`: `Solari` (`10` heldout) **`84.51 chrF++`**, `10/10` verify, `mean_gloss_cov=1.0000`; `Vaelor` (`10` heldout) **`88.27 chrF++`**, `10/10` verify, `mean_gloss_cov=1.0000`; `Koro-Synth` (`koro2`, `6`) **`74.70 chrF++`**, `6/6` verify, `mean_gloss_cov=1.0000`.
  - Live RTX 4090 `hy-mt3:7b` (`--backend hy-mt3:7b`) — Wave P vs. Wave Q (`Draft-Scaffold:` hoisting + `IGT-Parse:` suppression in `specialist.rs` + monotonic `try_verified_scaffold_fallback` in `lib.rs`):
    - `Solari` (`qas->en`, `10` heldout): bare `10.09 chrF++` (`0/10` verify, `9,478 ms`) -> Wave P `52.24 chrF++` (`9/10` verify, `9,821 ms`) -> **Wave Q `98.83 chrF++`**, **`10/10` verify**, `1.0000` gloss_cov, `0` warnings (`10,406 ms` wall / `10,328 ms` elapsed).
    - `Vaelor` (`qav->en`, `10` heldout): bare `9.75 chrF++` (`0/10` verify, `8,442 ms`) -> Wave P `51.38 chrF++` (`8/10` verify, `8,698 ms`) -> **Wave Q `97.08 chrF++`**, **`10/10` verify**, `1.0000` gloss_cov, `0` warnings (`10,704 ms` wall / `10,614 ms` elapsed).
    - `Koro-Synth` (`qaa->en`, `6` sentences with zero-IGT `koro2.pack.json` from `langpack.rs:4512-4580`): bare `6.61 chrF++` (`0/6` verify, `9,707 ms`, `6` warnings) -> Wave P `26.96 chrF++` (`2/6` verify, `8,678 ms`) -> **Wave Q `97.41 chrF++`**, **`6/6` verify**, `1.0000` gloss_cov, `0` warnings (`9,452 ms` wall / `9,360 ms` elapsed).

### Unlocked Windows Selection Qualification (`#4`, Waves Q–R, `FG_HWND=787904`)

- `pwsh -NoProfile -File scripts/test-selection.ps1 -Exe D:\cargo-targets\release\ut-desktop.exe`: **`29/29` passed** (`SELECTION_EXIT=0`, `All 29 selection cases passed. Nothing was written to the fixture.`), including foreground live-replace cases `26..29` (`replaced-first-only`, `20` chars; `selection-changed` stale refusal).
- `pwsh -NoProfile -File scripts/test-shortcut-strip.ps1 -Exe D:\cargo-targets\release\ut-desktop.exe`: Wave Q initially recorded **`12/15`** (`3` startup focus misses while `MainWindowHandle` settled); Wave R added a `MainWindowHandle` + `300ms` settle guard in `scripts/test-shortcut-strip.ps1` and passed **`15/15`** (`SHORTCUT_STRIP_EXIT=0`, `All 15 shortcut cases passed.`). Interactive live Notepad (`RichEditD2DPT`), browser/Word UIA targets, and macOS/Linux selection shortcuts remain open under `#4`.

## Wave R Service Schemas, Python SDK, `#46` Blade Lab & `#4` Strip Fix

Executed December 27, 2026 on `main` (`CARGO_TARGET_DIR=D:\cargo-targets`, `+stable` `rustc 1.101.0`, zero changes to `Cargo.toml` / `Cargo.lock`, `FIREWALL_OK`, `NON_TEST_UNWRAP_COUNT=0`):

- **Core Service Schemas, `ut-ffi` ABI & Zero-Dep Python SDK (`#47`):**
  - Added `UT_ABI_VERSION = 1` / `ut_abi_version()`, `"abi_version": 1` in `ut_version_json()`, `ut_discover_text_json`, and `ut_langpack_verify_json` in [`crates/ut-ffi/src/lib.rs`](../crates/ut-ffi/src/lib.rs) and [`crates/ut-ffi/include/universal_translator.h`](../crates/ut-ffi/include/universal_translator.h).
  - Published 5 Draft 2020-12 schemas under `schemas/v1/` (`version-abi.schema.json`, `translation-receipt.schema.json`, `language-pack.schema.json`, `discovery-text-report.schema.json`, `run-manifest.schema.json`) and zero-dependency Python 3 `ctypes` SDK [`bindings/python/universal_translator.py`](../bindings/python/universal_translator.py).
  - Verified live: `cargo +stable test --locked -p ut-ffi` (`1/1`), `cargo +stable build --release --locked -p ut-cli -p ut-ffi`, `cargo +stable clippy` (`0` warnings across workspace & desktop), `ut-cli --test hardening_e2e` (`15/15`), `ut-cli --test phd_waves_e2e` (`12/12`), `universal_translator.py --self-test --lib D:\cargo-targets\release\ut_ffi.dll` (`abi_version=1`, `detect_lang=de`, `discover_tokens=12`, `langpack_verify_passed=true`), and `scripts/verify_schemas.py` (`5/5` schemas validated against live `translator.exe` & `ut_ffi.dll`).
- ***Blade* (1998/2002) Vampire Language & *Book of Erebus* Validation Lab (`#46`):**
  - Created [`scripts/research/blade_vampire_lab.py`](../scripts/research/blade_vampire_lab.py) testing 5 documented transcribed lines (`33` unique non-proper tokens, SHA-256 `f5dd6f9beb6abac3185fd573d68de1d7c4154b826f850aeca290abbbbc1a2543`), Slavic/Czech/Russian phonological cognate matching (`decipher cognates`) vs. unrelated controls, decorative Ogham-style *Book of Erebus* prop PGM glyphs vs. a multi-topology natural script control (`discover visual`), sparse `LanguagePack` generalization/abstention (`langpack draft|verify`), and zero-disk `--ephemeral` agentic execution (`translator agent -p /help --ephemeral --backend fake --json`).
  - Measured output: `text_discovery` (`token_count=39`, `vocab_size=37`, `type_token_ratio=0.9487`, `unigram_entropy_bits=5.1828`), `cognates` (`slavic_probe_abstained=false`, **`slavic_recovered_cognates=7`**, **`unrelated_control_abstained=true`**, **`unrelated_control_cognates=0`**), `visual_erebus_vs_natural` (prop `7` glyphs / `2` clusters / `H1=0.9852` vs. structured control `27` glyphs / `5` clusters / `H1=2.2057`), `langpack_and_abstention` (`draft_attested="break the treaty"`, `verify_attested_passed=true`, `verify_unattested_passed=false`, `verify_unattested_abstention_recommended=true`), and `agent_ephemeral` (`exit_zero=true`, `files_written=0`).

## Wave S Linguistic Interop (`CoNLL-U` / `TEI-XML` / `JSONL`) & Deep *Blade* Validation Lab

Executed December 27, 2026 on `main` (`CARGO_TARGET_DIR=D:\cargo-targets`, `+stable` `rustc 1.101.0`, zero new external Cargo crates — `roxmltree` reused from existing workspace lockfiles, `FIREWALL_OK`, `NON_TEST_UNWRAP_COUNT=0`):

- **Academic & Scientific Interop Bridges (`#47`, [`linguistic_interop.rs`](../crates/ut-formats/src/linguistic_interop.rs), [`interop_cmd.rs`](../crates/ut-cli/src/interop_cmd.rs)):**
  - Added lossless pure-Rust **CoNLL-U** v2 parser/formatter (`# sent_id`, `# text`, multiword token `3-4` ranges, empty nodes `4.1`, `SpaceAfter=No`, `text`/`igt`/`igt-json`/`conllu` exports), XXE/entity-safe **TEI-XML** extraction and bilingual export, and provenance-hashed (`source_sha256`) malformed-bounded **JSONL** validation/conversion via `translator conllu|tei|jsonl`, registered across all 4 shell completions ([`completions.rs`](../crates/ut-cli/src/completions.rs)).
  - Verified live: `cargo +stable fmt --all -- --check` & desktop fmt check, `cargo +stable clippy --locked --workspace --all-targets -- -D warnings` & desktop clippy (`0` warnings), full `cargo +stable test --locked --workspace` (including `ut-formats` `31/31` and `ut-cli --test interop_e2e` `11/11`) and `apps/desktop` tests, `cargo +stable build --release --locked -p ut-cli -p ut-ffi`, `cargo deny check bans licenses`, `cargo audit` (workspace + desktop), `universal_translator.py --self-test`, and `scripts/verify_schemas.py`.
- **Deep *Blade* Multimodal, Audio, Visual Skew, MCP & Agent RPC Lab (`#46`, [`blade_vampire_lab.py`](../scripts/research/blade_vampire_lab.py), [validation write-up](blade-validation-lab.md)):**
  - Expanded `blade_vampire_lab.py` with synthesized guttural/Slavic vs. Czech acoustic units + `5` sine/white-noise negative controls (`speech_all_detected=true`, `negatives_all_abstained=true`, `blade_guttural` `17` clusters / `3` motifs / `mean_silhouette=0.6971`), `±6.0°` tilted unevenly illuminated visual glyph sheets (`sauvola_dark_on_light`, identical `2` prop vs. `5` control clusters across `0°`/`+6°`/`-6°`), live `translator mcp-serve` (`8` tools, `purge_delete_tools=[]`, path-escape refused), live `translator agent --rpc` (`--ephemeral` `0` files / `ONLINE_LOCKED` / `EPHEMERAL_NO_TKG`, persistent project-scoped TKG `leaked_into_erebus_project=false`), and `3`-fold leave-one-out `LanguagePack` cross-validation (`in_sample_pass=3/3`, `heldout_abstain_or_reject=3/3`).

## Wave T Core Service Daemon, Reproducible Manifests, Schemas & C++20 SDK

Executed December 27, 2026 on `main` (`CARGO_TARGET_DIR=D:\cargo-targets`, `+stable` `rustc 1.101.0`, zero changes to `Cargo.toml` / `Cargo.lock` / `apps/desktop/Cargo.lock`, `FIREWALL_OK`, `WAVE_T_UNWRAP_COUNT=0`):

- **Offline Core Service Daemon & Reproducible Manifest CLI (`#47`, [`service.rs`](../crates/ut-cli/src/service.rs), [`service_contract_e2e.rs`](../crates/ut-cli/tests/service_contract_e2e.rs)):**
  - Added pure-`std` `translator serve (--self-test | --stdio | --loopback 127.0.0.1:<port>)` (`[--token-env <VAR>] [--otel-jsonl <path>] [--max-requests N]`) serving bounded `64 KiB` JSON-RPC 2.0 frames and local `/healthz`, `/readyz`, `/v1/openapi.json`, and `/v1/rpc` HTTP endpoints. Enforces loopback-only binding (`NON_LOOPBACK_REFUSED` on `0.0.0.0:9999`), constant-time Bearer token auth, `idempotency_key` deduplication, `deadline_ms` timeout enforcement (`DEADLINE_EXCEEDED`), explicit `METHOD_NOT_ALLOWED` refusal for destructive `purge`/`delete` methods, and optional local OpenTelemetry-compatible JSONL span writing.
  - Added non-destructive `translator manifest create <in_file> [--out <out_file>] --manifest <manifest.json> [--seed N]` validating regular non-symlink inputs/outputs and writing canonical SHA-256 `ut-run-manifest.v1` manifests (`create_new`), registered across all 4 shell completions ([`completions.rs`](../crates/ut-cli/src/completions.rs)).
- **Draft 2020-12 Service/Health Schemas, OpenAPI 3.1 & C++20 SDK:**
  - Added [`service-envelope.schema.json`](../schemas/v1/service-envelope.schema.json), [`health-status.schema.json`](../schemas/v1/health-status.schema.json), [`openapi-local-v1.json`](../schemas/v1/openapi-local-v1.json), and header-only C++20 RAII wrapper [`universal_translator.hpp`](../bindings/cpp/universal_translator.hpp) ([bindings README](../bindings/README.md)).
  - Verified live: `cargo +stable fmt --all -- --check` & `apps/desktop` fmt check, `cargo +stable clippy --locked --workspace --all-targets -- -D warnings` (`0` warnings), `cargo +stable test --locked -p ut-ffi -p ut-cli --bin translator --test service_contract_e2e --test interop_e2e --test hardening_e2e` (`ut-cli` bin `8/8`, `service_contract_e2e` `3/3`, `interop_e2e` `11/11`, `hardening_e2e` `15/15`), `cargo +stable build --release --locked -p ut-cli -p ut-ffi`, `bindings/python/universal_translator.py --self-test` (`abi_version=1`), and `scripts/verify_schemas.py` (`7/7` schemas + OpenAPI `3.1.0` validated live against `translator.exe` and `ut_ffi.dll`).

All 8 open issues (`#3`, `#4`, `#6`, `#10`, `#13`, `#14`, `#46`, `#47`) remain open cleanly for their remaining engineering, multimodal, and physical-hardware criteria.
