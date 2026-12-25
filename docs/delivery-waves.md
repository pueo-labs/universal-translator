# Delivery waves and qualification

Updated December 25, 2026 for [Preview 25](release-notes.md) and [PhD Waves A–E](phd-architecture.md). The [roadmap](../ROADMAP.md) sets priorities. The linked issues retain the full acceptance criteria.

## Sequence after Preview 15

A person should be able to find the original passage, correct it and see exactly which outputs changed. A passage might be a slide shape, a paragraph, an interval of speech or a region of a scan. Keep the original, the proposed interpretation and the user's decision distinct. [Field methods and professional revision](field-and-translation-methods.md) explain the distinction.

[Preview 9 checkpoint recovery](preview-validation.md#preview-9-checkpoint-recovery) covers a long path failure and an interrupted 512-file study for #5 and #11. File recovery and linguistic accuracy need separate checks.

Start with [Japanese comedy and rehearsal](#japanese-comedy-and-rehearsal). Follow with [Linux preview and first run](#linux-preview-and-first-run). Reuse the same corrections to compare document delivery, visual regions and model choices.

## Tests shared across waves

1. **Recovery and trust.** Interrupt the [comparison runner](local-comparison.md) between stages. Change a source, corrupt a result and place an invalid file beside a good one. Confirm that work resumes without accepting a stale result. Keep hash validation separate from release signing and verification of publisher identity.
2. **Editing.** Run the [fiction controls](translation-practice.md) in a document. Preserve the moment a secret becomes known, names used by different speakers and the approved wording in unrelated passages. Reopen the exported document and locate each change.
3. **Checks.** Run the [paired cases](check-cases.md) before and after any change to a check. Use the development split to guide the change and the sealed split to judge it. Report missed changes and false alarms together.
4. **Route selection.** On fresh documents compare one model, two models and a return pass on the same inputs. Record serious errors repaired and added, abstentions, minutes, memory and power where measured. Test both candidate orders. Ask whether a small cropped image resolves a disputed reading before processing a whole page again.
5. **Speech.** Keep the audio interval for a conflicting name or time. Compare speech recognition with captions and correct one turn. Measure whether stale words were spoken after a correction. Include silence, overlap and a misleading caption.
6. **Selection.** A deliberate invocation should pass only the selected text to the current project. Deny protected input and test cancellation, a focus change and a locked project before enabling repeated use.

In parallel, vary the [reserved question set](question-selection.md) while keeping the teaching budget fixed. Then [hold out a complete object](reading-unknown-scripts.md) from discovery. Test proposed readings against shuffled associations and unrelated writing. Preserve competing transcriptions even if the most fluent translation favors one. Keep the generated solutions outside the solver's inputs.

The [paired-media example](paired-media.md) now checks an entire short passage against a PNG and a timed transcript. For #9 and #10, next vary only the picture or only the audio. Verify which conflicts appear, which decisions change, and whether an unrelated edit survives.

## How to run the work

Start with a new profile and synthetic inputs. Run the shared Rust tests on every change. Keep working on the next independent row if a platform, model, editor or permission is unavailable. Record the missing combination as unverified. Run model-free negative controls in every case. Never substitute a demo for a requested model, obtain weights on startup, collect a recording or publish a release to clear a check.

### Japanese comedy and rehearsal

[Issue #13](https://github.com/pueo-labs/universal-translator/issues/13) · First priority. [Research, scripts and listening test](comedy.md).

Take an ordinary incident and an existing joke through a one-liner, a timed solo set and a two-person exchange. Compare different rooms, check a revised callback after restart and export only approved speech. Test pronunciation and timing independently. Require judgments from intended listeners before expanding to another language.

Preview 17 adds offline `translator comedy check` and desktop **Check script** validation (parsing `[pause]`, `A:`/`B:` roles, and `{display|reading}` annotations, flagging reading traps, stage notes, duplicate lines, missing required phrases even across reading annotations, broken setup/callback links, and target budget overruns), cross-part duplicate rejection in five-part sets, single-attempt retry for short Comedy formats, unsaved Comedy edit prompts on close/`New set`, and `--check-script` plus symlink/partial-bundle hardening in `scripts/local_voice.py`. Preview 18 adds `translator comedy diff` (beat-by-beat diff, estimated duration delta, `(role, reading)` audio-cache reuse vs. rerender counts, and callback-break checks across `.txt`/`.utset` drafts) plus pure-stdlib `scripts/local_voice.py --diff <before_dir> <after_dir>` comparison of exported `cues.json` bundles (including exact `pcm_sha256` reuse counts, without requiring `numpy`). Preview 20 adds `/comedy brief <audience> :: <premise>` (`prepare_comedy_pipeline` in [harness.rs](../crates/ut-engine/src/harness.rs)) combining isolated `comedy:<audience>` TKG recall with gated opt-in cultural/slang style notes (pacing and cultural context only, never copying routines). Preview 21 expands the offline homograph reading-trap table to 16 common Japanese traps and adds `mora_count` / `moras_per_second_x10` plus `BREATHLESS_BEAT` checks in [comedy.rs](../crates/ut-engine/src/comedy.rs). Wave 8 on `main` expands the reading-trap table to 36 traps, adds `MISSING_PRE_PUNCHLINE_PAUSE` and `CUMULATIVE_BREATH_OVERLOAD` Ma pacing checks, and adds `before_pause_ratio_pct`, `after_pause_ratio_pct`, and `pace_summary` to `ComedyDiffReport`.

### Linux preview and first run

[Issue #14](https://github.com/pueo-labs/universal-translator/issues/14) · Next after #13. [Preview 15 compatibility](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/release-notes.md#linux-compatibility).

Build x64 in a pinned [Ubuntu 24.04](https://packages.ubuntu.com/noble/amd64/libc6) environment with matching native libraries. The [x64 packaging check](../scripts/linux-preview.sh) requires Docker or Podman on the builder. The release workflow now sets a 2.39 ceiling for both Linux architectures. Run the [symbol check](../scripts/check-glibc.sh) on both binaries and the shared library. Verify the identical unpacked archive on clean Ubuntu 24.04 and [Debian 13](https://packages.debian.org/trixie/libc6). Capture missing libraries, CLI diagnostics, FFI load and visible desktop results. Repeat [first launch](#first-launch-and-recovery), [desktop workflow](#desktop-workflow) and [speech repair](#speech-and-repair) without developer tools or system libc changes.

Wave 16 verified the published `v0.1.0-preview.25` tarball offline (`--network none`) inside clean `Ubuntu 24.04.5 LTS` (`glibc 2.39`) and `Debian GNU/Linux 13` (`glibc 2.41`) Docker containers with zero compilers (`gcc`/`g++`/`clang`/`rustc`/`cargo` absent), passing `scripts/check-glibc.sh 2.39` (with `2.35` exiting `1`), `ldd` (`0` missing libs), Python `ctypes.CDLL` against `lib/libut_ffi.so`, `translator doctor --json`, software-rendered `ut-desktop --render-screenshot` (`1710x1140` PNG once `fonts-dejavu-core` + `fontconfig` are present; bare stripped containers without system fonts panic in `i-slint-renderer-software`), and `replay` VTT export ([preview-validation.md](preview-validation.md#wave-16-real-office-16-com-1-and-preview-25-linux-containers-14)). Visible display windows, real audio devices, and screen readers remain open.

### Selective caption undo

Issue #12 (closed) · Ordinary undo already exists.

Apply a suggested phrase, retime the same cue and edit a different cue. Preview and cancel, then remove only the suggestion. Compare exported WebVTT against independently specified text, IDs, order and times. Reject a planted timing rollback even when the file parses.

Preview 17 adds `CaptionEditLedger` (`crates/ut-engine/src/captions.rs`) with per-cue text vs. timing revision tracking, non-mutating `preview_selective_undo`, and compact local `SelectiveUndoReceipt` outcomes (`Applied`, `AlreadyApplied`, `Conflict`, `Unsupported`). Preview 18 wires `CaptionEditLedger` into the desktop Captions view ([captions.rs](../apps/desktop/src/captions.rs)): editors can apply an alternate reading (`Use suggestion`), adjust `start_ms`/`end_ms` independently (`Timing`), preview selective undo (`Undo suggestion`) with explicit **Cancel** vs. **Confirm undo**, and see compact `SelectiveUndoReceipt` outcomes with conflict refusal on manual text overwrites or cue splits, covered by headless Slint accessibility and interaction tests.

### First launch and recovery

[Issue #11](https://github.com/pueo-labs/universal-translator/issues/11) · [Preview 9 qualification](https://github.com/pueo-labs/universal-translator/issues/11) covered four archive hashes, a new Windows profile, a CPU job and recovery. The host had developer runtimes.

Use a disposable OS installation with no developer PATH or models. Inspect a deck, exercise a missing pack, select a pre-staged CPU runtime and produce an editable copy. Interrupt the job, block the destination, retry and reopen in an editor. Record the archive hash, OS, display, dependencies, network condition and what survived restart per platform. Check [Linux runtime requirements](release-notes.md#linux-compatibility) before launch.

A [Windows Sandbox configuration](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-sample-configuration) can disable networking and map an input folder read-only. Keep results in the disposable environment for the test. Separate this clean-profile test from physical audio, GPU and OS accessibility checks.

After Preview 14, 22 unnamed fields gained names and shortcuts work in a new window before any click. Nineteen tests read the accessibility tree on every commit, and a Windows script found no unnamed control in nine views at three display scales. No screen reader has been listened to yet. See [keyboard and screen-reader checks](keyboard-and-screen-reader.md).

### Language identification

[Issue #8](https://github.com/pueo-labs/universal-translator/issues/8) · [Source identification](source-identification.md) gained ten profiles and inline choices. On 500 sentences from five unprofiled languages, wrong labels fell from 206 to 15. Spanish lost 21 correct labels. A second comparison on separate documents reproduced the Spanish loss. Preview 11 checks Index prompt availability for the selected pair before starting a worker. After Preview 14, a check on whole passages showed that more text made unprofiled languages worse. Ten more profiles and a penalty for letters a language never writes cut wrong labels on 704 passages from 127 to 0, and from 30 to 15 on 2,100 sentences scored once at the end.

Test Spanish recovery and Danish versus Norwegian on new documents while retaining the unprofiled controls. Hold out whole language varieties. Stratify by length, script and source. Include names, codes, transliteration, damaged OCR, code-switching and unrelated systems written with the same signs. Publish wrong confident labels, coverage and abstentions by group. Reopen the original bytes and span locations through GUI and CLI after a correction.

Wave 17 (`lang_detect.rs` `es`/`da`/`no`/`gl` updates, guided exclusively by `0..99` and dev passages) raised 18-language `identification_passages.py` full-passage matches from `508/0/196` to **`556/0/148`** (`da`: `1 -> 31/40`, `no`: `12 -> 30/40`, `es`: `37 -> 38/40`, `sv`: `40/40`, `gl`/`af`/`is`: `0/104` wrong labels) and first sentences from `400/16/288` to `411/14/279` (`gl` wrong labels `2 -> 1`). Across the 2,100-sentence slices, `dev 0..99` rose from `1,487/16/597` to `1,532/15/553` and blind `held 300..399` rose from `1,482/15/603` to `1,514/18/568` (`--prefix 18`: `593/36/1,471` -> `605/37/1,458`), leaving `#8` open for the `+3` held-out wrong-label trade-off and rendered GUI/OCR/transliteration checks ([source-identification.md](source-identification.md#wave-17-spanish-and-danishnorwegian-refinement)).

Wave C (`conformal_id.rs`, `identify.rs`, `18c8d57`) adds opt-in `detect --conformal --alpha <f64> --code-switches` output and sister-aware switch gating, improving pinned UD r2.18 accuracy across every split while eliminating intermediate passage over-withholding: `0..99` **`1,722/3/375`** (`0.14%` error), blind held-out `300..399` **`1,705/5/390`** (`0.24%` error vs. Wave 17 `1,514/18/568`), `--prefix 18` **`878/19/1,203`** (vs. Wave 17 `605/37/1,458`), and `identification_passages.py` first-sentence **`474/1/229`** + full passage **`594/0/110`** (`0` wrong labels overall, `104/104` `gl`/`af`/`is` controls withheld; [source-identification.md](source-identification.md#wave-c-conformal-open-set-id-code-switching--passage-calibration), [phd-architecture.md](phd-architecture.md)). Isolated PT-overlapping Galician sentences, GUI reopen, and OCR stratification remain open under `#8`.

[Unicode script properties](https://www.unicode.org/reports/tr24/) describe writing systems. [GlotLID](https://aclanthology.org/2023.findings-emnlp.410/) motivates checking false positives in low-resource settings. A supported script alone cannot authorize a language choice.

### Desktop workflow

[Issue #6](https://github.com/pueo-labs/universal-translator/issues/6) · [The composer and review views](guide.md) support System, Light and Dark themes, language names, attachments and saved passage locations. When automatic detection is unsure, users can choose a source in place or open Discover. The [context cases](eval/context-en-de.json) give concrete examples where reviewing adjacent text matters.

Start with an unsent question, move a selected passage into Review or Media, correct it and return. Preserve the draft and focus, distinguish a session edit from a saved project term, and let the user inspect nearby sentences. Test keyboard, screen reader, IME, long language names and 150% and 200% scaling. Include a worker failure and the last usable result.

Use [WCAG focus visibility](https://www.w3.org/TR/WCAG22/#focus-not-obscured-minimum) and [text resizing](https://www.w3.org/TR/WCAG22/#resize-text) as desktop test prompts. [Game translator workflows](https://aclanthology.org/2025.ctt-1.3/) motivate comparing optional suggestions with starting from a blank draft.

Preview 20 introduces the **Home** (`Alt+0`) agentic companion workspace ([agent.rs](../apps/desktop/src/agent.rs), [orb.slint](../apps/desktop/ui/orb.slint)) as the default launch screen, pairing chat, six-state `CompanionOrb`, scoped bitemporal SQLite TKG & session tree drawers ([tkg.rs](../crates/ut-store/src/tkg.rs), [harness.rs](../crates/ut-engine/src/harness.rs)), Privacy/Paranoid `--ephemeral` lock, CaMeL-gated three-tier Online Settings, and direct handoffs to all focused views, matched on CLI/JSON-RPC (`translator agent`) and zero-`mio` split-pane TUI (`translator tui`). Interactive human usability, screen-reader listening, and IME trials remain open.

### Editable Office files

Issue #1 (closed) · [Office 16 reopen tests](preview-validation.md) and [passage review](guide.md#review-a-document) cover local translation, warnings, revision history and retry. Protected fields or text in images can still leave a partial result. The Preview 9 correction and retry ran in Word and PowerPoint 16 and LibreOffice 6.4.7.2. LibreOffice needed Math to show the formula in both the source and the result. The Arabic passage was protected.

Wave 16 verified `index:q4` on RTX 4090 and real **Microsoft Office 16.0** (Word build `16.0.20625`, PowerPoint/Excel build `20625`) across all 5 synthetic fixtures (`quarterly-plan.docx`, `torture-bookmarks.docx`, `product-deck.pptx`, `sales-q1.xlsx`, `summary-multisheet.xlsx`), a synthetic deck with static `slideMaster1.xml` text translated via `--translate-master-text` and reopened/edited/saved in PowerPoint `16.0`, Excel `16.0` `CalculateFull()` formula evaluation (`B2=100`, `B3=100`, `C3=OK`, `Summary!B1=250`), Review inline-tag enforcement, byte-identical untouched ZIP parts and source SHA-256 digests, Win32 exclusive destination lock + `jobs retry-save --collision next-available`, and `scripts/test-office.ps1` (`bounds.json` `64.8 -> 21.6 pt` within `24.75 pt`, `reviewed-word.pdf`, `roundtrip.docx`/`.pptx`, [preview-validation.md](preview-validation.md#wave-16-real-office-16-com-1-and-preview-25-linux-containers-14)).

Use one deck and one document with a late correction to a name, a hyperlink, mixed fonts, translated right-to-left text and a narrow box with a final negation. Correct one passage, interrupt during a file, retry into a locked destination, reopen in the editor and save an edit. Compare source hashes, unchanged parts, displayed text, links and screen-reader order. Record Office and LibreOffice separately.

After Preview 14, a deck no longer reports only a count of skipped master and layout parts. Each line of fixed text on a slide master or layout is named with its part, because it shows on every slide that uses it and would otherwise stay in the source language unnoticed. Placeholder prompts such as "Click to add title" are still never translated. `--translate-master-text` includes the fixed lines in the job and in review. A test corrects a master line, exports, corrects a slide line on top and exports again. Each export differs from the previous one in exactly one line and the earlier correction stays. This test uses a generated deck and a test translator. PowerPoint has not reopened a deck with translated master text yet.

[PowerPoint text bounds](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.textrange.boundheight) measure a box. Render before and after with fixed fonts to catch invisible text. [Bilingual revision](https://www.atanet.org/resources/revision-and-its-kin/) also has to catch a readable sentence with the wrong meaning.

### Text in pictures and clips

[Issue #9](https://github.com/pueo-labs/universal-translator/issues/9) · [Local image tests](model-trials.md#direct-text-and-image-tests) and [Media](guide.md) cover a still, editable regions, timed annotation replay and gaps. Automatic tracking through cuts and occlusion remains unverified.

Use two instances of the same word in different places. Pan, obscure one, cut to an unrelated scene and seek backward. Edit only one occurrence. Check source image hash, box, time, identity switches, gaps, original reveal and exported text separately. Require stale overlays to disappear. Keep camera and screen capture out of the file test.

After Preview 14, `translator replay link --frames <frames.json> --file <clip> --out <track.json>` turns per-frame text boxes from any reader into a track. It does not decode video or read text itself. Within a shot it links a box to the previous frame when the text matches and the boxes overlap by at least 0.35, and it refuses to choose when two signs with the same word are equally plausible. A covered sign that returns in place keeps its identity and shows no overlay while hidden. Position never carries across a cut. After a cut a sign is recognized again only when exactly one sign had that text before and exactly one has it after. `--occurrence <id> --text <correction>` corrects every block of one sign and leaves another sign with the same word alone.

Generated scenes test two panning signs with the same word, a 20-frame occlusion, a cut, shuffled box order and a backward seek through every frame. Each query returns exactly the visible signs. Preview 18 brings occurrence-wide correction parity to the desktop Media view ([media.rs](../apps/desktop/src/media.rs)) with **Update occurrence (N)**, applying an edited wording across every block sharing the selected sign's `occurrence` ID while leaving distinct signs with identical text untouched. Wave 15 also qualified real `translator image docs/eval/bank.png --backend index:q4` on RTX 4090 (`12,900.2 ms`, untouched source digest, `"Das Flussufer ist steil. Die Bank schließt mittags."`) and `replay link` / `--occurrence o1` isolation (`4` occurrences, `2` shots, `1` ambiguous cut refused); real camera footage and external OCR reader runs remain open.

[Video text detection](https://openaccess.thecvf.com/content/WACV2024/papers/Zhang_Sequential_Transformer_for_End-to-End_Video_Text_Detection_WACV_2024_paper.pdf) highlights motion blur and occlusion. [WebVTT](https://www.w3.org/TR/webvtt1/) supplies timing. Correct words alone cannot establish the right location.

### Model choice

Issue #2 (closed) · [Q4, Q6 and Hy trials](model-trials.md) cover local jobs. [The new English to German cases](field-experiments.md#translation-in-context) exposed opposite failures. Both Index variants missed the bird with a later clue. Hy-MT3 lost the bird when the sentences were joined. All 33 runs returned no warnings. These cases are development material. In 60 further translations on Preview 9, all three routes softened one prohibition into a possibility. Keep the current default and check whether revisions preserve the intended permission.

Wave 15 qualified `index:q4`, `index:q6`, and `hy-mt3:7b` head-to-head on RTX 4090 (`measure-specialists.py`, `14`-case `eval run`, and `5` contract/permission/schedule/payment/register probes: keeping `index:q4` as default over `q6` with lower startup/VRAM and `hy-mt3:7b` as the fast text-only peer; [model-trials.md](model-trials.md#specialist-head-to-head-and-visionreplay-trials-rtx-4090-wave-15)) and hardened multilingual schedule-event bindings in `bindings.rs` (`twins-dev` `168/168`, blind `twins-sealed` `144/168`).

The [45-route check](translation-checks.md) caught a lost time but missed a platform translated as a carriage. Hold out new passages with two times, an object change, a late correction and a reversal of permission. Compare missing values, wrong associations and false alarms separately.

Blind the route names and compare fresh passages with early, late, missing and misleading clues. Change only the actor, date, negation or register in paired examples. Score the intended referent, consistency across segments, warning precision, revision time and peak memory separately. Include CPU, then each available accelerator. Retain the existing route unless the tradeoff improves a real job.

Preview 19 adds cross-lingual propositional bindings ([bindings.rs](../crates/ut-core/src/bindings.rs)) and eight-language deontic/epistemic modality checks ([qa.rs](../crates/ut-core/src/qa.rs)). On the synthetic [paired cases](check-cases.md), deterministic detection rose from `63` to `168 / 168` (`0` false alarms) on development and from `66` to `123 / 168` blindly on the held-back split (never opened or tuned on), while reducing harmless rewording false alarms from `24` to `3`. Wave 5 and Wave 10 on `main` unify clause-pair bindings, general temporal anchor/contrast checks, localized clock and month-day ranges, diacritic/exonym/kanji entity links, and Spanish negation checks, raising blind sealed detection further to **`144 / 168`** (`role 21/21`, `entity 18/21`, `0` good false alarms, `3` harmless false alarms, `24` remaining missed). Wave A2 ([gbnf.rs](../crates/ut-worker/src/gbnf.rs), `UT_LLAMA_GBNF=1`, `UT_LLAMA_LOGPROBS=1`) adds dynamic per-segment GBNF constraints and token-entropy capture: on RTX 4090 `product-deck.pptx` (`index:q4`), wall time dropped `11,134 -> 9,659 ms` (`-13.2%`) and warnings fell `7 -> 4` (eliminating multi-paragraph spillover on `shape:3`/`tbl0_c0`/`c1`/`c3`, while `tbl0_c2` echoed `'7'` from `next_source`), with unchanged 14-case `eval run` quality (`0.9286` / `1.0000`, [phd-architecture.md](phd-architecture.md)).

[Expert error annotation](https://aclanthology.org/2021.tacl-1.87/) and [a document coherence experiment](https://aclanthology.org/2026.emnlp-main.540/) suggest asking raters about the specific relationship that might fail. A whole-document score can miss it.

### Warm local translation

Issue #7 (closed) · The original per-request worker observation is historical. A reusable session worker, flush, expiry and cancellation now exist. In [five short runs per phase](model-trials.md#reuse-and-document-jobs), Index Q4 medians were 8,143 ms on first use, 132 ms on reuse and 9,129 ms after a restart on one RTX 4090 setup.

Wave 14 qualified `scripts/benchmark-device.py` across `index:q4` CUDA0 (5 trials: first `p50=11,400`, reuse `p50=142`, restart `p50=9,927 ms`, VRAM `1,993 -> 7,499 -> 1,977 MiB`), `index:q4` CPU 16T (3 trials: `14,025 / 2,995 / 13,511 ms`), `hy-mt3:7b` CUDA0 (3 trials: `7,995 / 127 / 8,348 ms`), and project/glossary isolation (`rail-p1` `"Bahnsteig 4"` vs `other-p2` `"Gleis 4"`, `reused_ice=0, reused_tm=0`, [benchmarks-rtx4090.md](benchmarks-rtx4090.md)).

Benchmark the same held-out tasks on CPU and available GPUs. Include queueing under a document batch, model verification and loading, first usable output, final QA, cancellation and idle memory after eviction. Vary project, glossary, pair and pack independently. Fail the test on a stale answer. Report sample counts and cold, warm and restarted distributions separately.

[llama-bench](https://github.com/ggml-org/llama.cpp/blob/master/tools/llama-bench/README.md) separates prompt processing and generation. Those operations cover only part of the wait someone experiences.

### Speech and repair

[Issue #10](https://github.com/pueo-labs/universal-translator/issues/10) · [Caption correction](preview-5.md), [splitting and practice](preview-6.md) and [voice trials](model-trials.md) cover recordings and generated speech. The new Thursday to Tuesday [repair case](eval/context-en-de.json) passed in text. Spontaneous conversation and physical audio devices remain separate tests.

After Preview 14, a [commit policy for live captions](live-captions.md) shows a word only after two consecutive recognition passes agree on it and on everything before it. Committed text never changes, each cue carries a revision number, and a ledger drops a superseded revision that was never played and speaks one correction for one that was. In a scripted example the policy kept an early misreading of "bag" as "bank" off the screen at a cost of about one second of delay. It runs on recorded passes only. No recognizer is connected and no speech has been measured through it.

Replay continuous speech with two speakers, an interruption, a changed day, a name, an amount and silence. Compare end-of-turn and provisional output. Record time to readable text and final commit, revisions per word, wrong facts, false speech and audible corrections. Verify stop on cancel, device loss and close. Exercise both directions, playback interruption and echo before live use.

Preview 19 adds `translator live-captions <passes.json> --sweep` (`sweep_passes` / `sweep_file` in [live_captions.rs](../crates/ut-engine/src/live_captions.rs)) computing `n = 1..=4` median/p95/max commit delay, `late_disagreements`, Normalized Erasure, deterministic `Playback` counts, and three-objective Pareto optimality, covered by a synthetic two-speaker turn-segmented repair test (`multi_speaker_turn_segmented_repair_across_agreement_sweep`). Live microphones, speakers, and continuous audio remain separate unverified tests.

Preview 22 adds `translator live-captions <passes.json> --syntax-compare [--to <lang>] [--n 1..4]` (`compare_syntax_trigger` / `compare_syntax_trigger_file` in [live_captions.rs](../crates/ut-engine/src/live_captions.rs)) measuring uniform `LocalAgreement-n` vs. syntax-boundary gated emission for SOV target languages (`ja`, `de`, `ko`, `nl`) to report mid-clause commit reductions quantitatively on recorded passes; live microphones and continuous audio remain open.

[Unsegmented speech research](https://aclanthology.org/2025.tacl-1.14/) and [latency evaluation](https://aclanthology.org/2025.findings-naacl.393/) explain the limits of supplied boundaries. [Interpreting and repair](field-and-translation-methods.md#interpreting-a-correction) adds a listener check for the final intended date.

### Unknown text and word forms

[Issue #5](https://github.com/pueo-labs/universal-translator/issues/5) · [The Finnish study](field-experiments.md#finnish-noun-forms) used the released CLI. On a separate 512-noun sample the dictionary form yielded 162 matches, seven differences and 343 abstentions. Providing a labeled genitive yielded 512 matches. Guessing it produced the original counts. Rotating the noun links produced 512 wrong answers. A separate local prototype tested masked links with distractors and 128 missing answers. Requiring a repeated spelling change and a clear two-way match gave 251 correct links, zero wrong and 261 withheld. This measures alignment only.

Replicate the masked-link pilot outside the original noun pool. Withhold entire stem and document families. Include repeated words with different roles, uncertain boundaries, missing signs, compound changes and an incorrect alignment. Compare retrieval with random, absent and rotated evidence. Keep region citations through import, retraction, batch interruption and resume. Score alignment, form prediction and meaning separately.

[Principal parts](https://morphologicaltypology.as.uky.edu/glossary) motivate choosing the most informative observed form. [Linear B and Maya](field-and-translation-methods.md#two-lessons-from-scripts-that-people-can-read) illustrate why a proposed sign value needs independent evidence. A labeled inflection table cannot test decipherment.

Preview 21 adds executable code-augmented grammar rules (`ExecutableRule`, `compile_executable_rules`, `verify_rules`, and `propose_falsification_stems` in [patterns.rs](../crates/ut-engine/src/patterns.rs)) so induced affix patterns execute deterministically, detect counterexamples cleanly, and surface novel falsification stems.

PhD Waves B, D, and E add weighted FST/MDL morphology (`morphology segment`, [morphology_fst.rs](../crates/ut-engine/src/morphology_fst.rs)), portable MTOB `LanguagePack` IGT ingestion/retrieval/verification (`langpack ingest-igt|retrieve|verify`, [langpack.rs](../crates/ut-engine/src/langpack.rs)), distributional/OT decipherment with shuffled-anchor controls (`first-contact decipher --shuffle-control`, [decipher.rs](../crates/ut-first-contact/src/decipher.rs)), and pure-Rust YIN prosody & DTW motif discovery (`audio prosody|motifs`, [prosody.rs](../crates/ut-audio/src/prosody.rs), [motif_dtw.rs](../crates/ut-audio/src/motif_dtw.rs)). In a live RTX 4090 MTOB trial (`hy-mt3:7b`, `--from qaa --to en`, 6 unseen `Koro-Synth` sentences), accuracy improved from zero-shot `16.20 chrF` (`0/24` stems, `0/6` verify) -> `.po` `#.` `23.10 chrF` (`7/24`, clipped at 200 chars in `specialist.rs:44–46`) -> `--preset` shared `74.54 chrF` (`19/24`, `3/6`) -> `--preset` per-sentence `75.86 chrF` (`22/24` = `91.7%`, `5/6` verify with `h5` caught via `inflection_mismatch`). Direct `--langpack` support on `translator translate`, non-BCP-47 subtags (`validate_lang_code`), and `index:q4` `--from qaa` rejection remain explicit gaps ([phd-architecture.md](phd-architecture.md)).

### Grounded exchange

[Issue #3](https://github.com/pueo-labs/universal-translator/issues/3) · [First Contact](first-contact.md) stores observations, proposals, agreement, correction and retraction by partner. In the [labeled cup experiment](count-contrast.md), adaptive questions resolved 18 of 18 predictions against 14 for the best fixed set. Each hidden rule belonged to the inventory. No independent human exchange has been established. A separate clean glyph and tone pilot hid a rule for two or three. The unrestricted plural prediction failed on four. One extra example at four exposed the conflict in both media.

Run the [cup experiment](field-and-translation-methods.md#how-a-field-linguist-learns-what-a-form-means) with controlled glyphs and tones. Hide marker boundaries, vary noise and include an unknown seventh rule. Compare the next informative demonstration with a fixed order at equal cost. Test an unseen scene, a refusal, a contradictory reply, a restart and a change of partner. Score wrong confident actions as well as success and abstention.

Preview 19 adds open-world Bayesian experimental design (`analyze_bayesian`, `translator first-contact contrast --bayesian`) modeling an explicit `H_other` hypothesis (`prior = 0.15`, symmetric slip `0.08`) with Expected Information Gain probe selection and boundary/compound falsification. Across 3,000 generated sessions (`9,000` test questions, seeds `9001..9601`), it made `0` wrong predictions and detected `600 / 600` outside-list sessions without specifying `k`; human exchanges, glyphs, and tones remain open.

PhD Waves D, A1, and E add multi-argument CCG induction with `EquivalenceClass` isomorphism abstention (`first-contact ccg-bench`: `64/64` grammars derive `S`, `SVO/SOV/VSO/VOS` posterior `1.0`), immutable-lexicon RSA contrastive repair (`first-contact rsa-demo`: `lexicon_mutated=false`, turn 2 `repair_detected=true`), and `SemanticFrame` / temporal-order / typological underspecification alerts (`frame analyze`, [phd-architecture.md](phd-architecture.md)); live human exchanges remain open.

[Storyboards](https://www.totemfieldstoryboards.org/) elicit descriptions without providing a sentence to copy. A skipped demonstration supplies no negative label. Keep partner confirmation separate from model guesses and archival readings.

### Deliberate selection

[Issue #4](https://github.com/pueo-labs/universal-translator/issues/4) · The [ordinary desktop](guide.md) offers paste, edit, copy and export. On Windows, Ctrl+Alt+T now translates a selection into a [small window on top](shortcut-strip.md), checked with test text boxes only. macOS and Linux have no shortcut yet. Real applications, focus changes and the recovery path in #6 and #11 remain open.

After Preview 14, the Windows desktop has a read-only first step. With an empty composer, **Use selection from last window** reads the selected text from the window that was in front before the app and places it in the composer. It refuses a password field, a field that does not state whether it is one, an elevated window, an empty or split selection and anything over 20,000 characters. It never writes to the other application and never touches the clipboard. A script ran 18 cases against its own test windows with the expected results. The button has not been pressed against Notepad, Word or a browser, and replacing a selection is not built. See [selection](selection.md).

Prototype one explicit invocation with a disposable editor. Reject secure controls before reading content. Handle empty or multiple ranges, access denial and unsupported hosts. Cancel after a selection change, window switch or process exit. Demonstrate preview and explicit insertion separately, with no passive clipboard collection and no stale writes.

Windows [selection ranges](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nf-uiautomationclient-iuiautomationtextpattern-getselection) can contain just a caret. [Edit control properties](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-supporteditcontroltype) include a password flag. These platform signals need negative tests and a manual paste fallback.

### Verifier-guided repair and discourse coherence

Issue #15 (closed) · [10× Roadmap Research](10x-roadmap-research.md).

Extend general cross-lingual propositional bindings ([bindings.rs](../crates/ut-core/src/bindings.rs)) to cover directional clock/weekday reschedules, proper-noun substitution/omission with multilingual exonym abstention, and Dutch active/passive directed transfer roles without inspecting or tuning on `docs/eval/twins-sealed.json`. Pair deterministic QA/binding counter-evidence with bounded (`<= 2` attempts) `verifier_guided_repair` that strictly rejects any regression, plus cross-segment `DiscourseTracker` checks wired into `project:<id>` SQLite TKG memory and `/discourse`.

Preview 21 ships directional clock/weekday range checks, Latin↔Latin mid-sentence entity preservation with multilingual exonym abstention, Dutch V2 fronting in [bindings.rs](../crates/ut-core/src/bindings.rs), `verifier_guided_repair` + `DiscourseTracker` in [repair.rs](../crates/ut-engine/src/repair.rs), and `/discourse` in [harness.rs](../crates/ut-engine/src/harness.rs).

Preview 23 wires `verifier_guided_repair` directly into `HarnessRuntime` (`/repair` and guarded auto-repair in natural turns via `QuickSession::translate_candidate`) and runs `DiscourseTracker` across stored document segments in `translate_file` ([lib.rs](../crates/ut-engine/src/lib.rs)) with scoped `project:<id>` TKG `preferred_*` terms and privacy-redacted receipt warnings. Wave 10 adds general temporal anchor/contrast checks, expanded Portuguese/Japanese exonym coverage, multi-paragraph DocMT controls, and raises blind `twins-sealed.json` detection to **`144 / 168`** (`entity 18/21`, `0` correct FA, `3` harmless FA; `twins-dev.json` `168 / 168`); remaining `time_swap` / real-model ablations stay tracked under `#2` and `#21`.

### Layout-preserving local PDF

Issue #16 (closed) · [10× Roadmap Research](10x-roadmap-research.md).

Advance PDF handling beyond structural inspection inside `crates/ut-formats` to extract selectable text spans with page, reading-order, and bounding-box coordinates under strict byte/object limits. Protect math and structured identifiers, explicitly mark scanned/image-only pages for visual/OCR review rather than faking editable PDF round-trips, and export bilingual side-by-side HTML/overlay bundles preserving untouched original PDF bytes.

Preview 22 ships `extract_pdf_ir` and `render_bilingual_overlay_html` in [pdf.rs](../crates/ut-formats/src/pdf.rs), `/pdf <path>` in [harness.rs](../crates/ut-engine/src/harness.rs), and `translator pdf extract|overlay` with bounded 32 MiB/25k-object/FlateDecode limits, multi-column ordering, math/code protection, explicit `requires_ocr` page flags, HTML-escaped zero-script output, and non-destructive same-path refusal; local VLM/OCR decoding for scanned image-only PDFs remains open under visual/OCR model integration (`#9`).

Preview 23 adds `/ToUnicode` CMap font decoding (`beginbfchar` and `beginbfrange` for Type0/CIDFonts) and `export_pdf_ocr_track_manifest` / `translator pdf ocr-track` emitting non-destructive `PdfOcrTrackManifest` queues for scanned pages. Waves 6, 8, and 11 add heading/next-source/past-context on `pdf overlay` with bounded `--concurrency`, recursive `/Subtype /Form` XObject extraction (depth/cycle bounded), same-column wrapped prose line merging + soft ASCII de-hyphenation, `render_bilingual_overlay_html_with_warnings` (page `<nav>` anchors, per-span warning pills, `@media print` CSS), and full multi-column + equation + tabular row + Form XObject + scanned-page E2E verification (`pdf_table_multicolumn_equation_and_scanned_control_e2e` in [roadmap_waves_e2e.rs](../crates/ut-cli/tests/roadmap_waves_e2e.rs)).

### Agentic harness and OS worker sandboxing

[Issue #17](https://github.com/pueo-labs/universal-translator/issues/17) · [10× Roadmap Research](10x-roadmap-research.md).

Qualify the desktop **Home** (`Alt+0`) companion workspace, `CompanionOrb` animations/`reduced-motion`, bitemporal TKG isolation, `translator tui`/`--rpc`, Paranoid `--ephemeral` disk-zeroing guarantees, CaMeL `document_tainted` approval cards, and per-OS kernel worker sandboxing tests (`seccomp-bpf` + Landlock on Linux, App Sandbox entitlements on macOS, AppContainer on Windows) with negative network canary assertions in `ut-worker`.

Preview 22 adds `WorkerSandboxAudit` and `worker_sandbox_audit()` in [lib.rs](../crates/ut-worker/src/lib.rs) reporting explicit process/proxy isolation alongside honest kernel-enforcement status (`seccomp-bpf`/Landlock/`AppContainer` still false/open) plus `ephemeral_mode_writes_zero_files_to_disk` E2E proof in `agent_harness_e2e`; OS kernel sandboxing enforcement and negative network canary tests remain open.

Preview 23 moves worker hardening to [sandbox.rs](../crates/ut-model-ipc/src/sandbox.rs), enforcing `RLIMIT_CORE = 0` on Unix workers, a Linux `x86_64`/`aarch64` `seccomp-bpf` `EPERM` filter on `socket(AF_INET|AF_INET6)` for offline worker specs (`fake*`, `llama-cli:*`, preserving `127.0.0.1` loopback HTTP backends), Windows Job Object clipboard/UI restrictions (`JobObjectBasicUIRestrictions`), `doctor` `worker_sandbox` JSON reporting, and `translator __worker --sandbox-canary` E2E checks. Waves 7, 12, and 17 add pure-`libc` Linux Landlock LSM filesystem confinement (`LLVM_PROFILE_FILE`-aware, read-only system/model paths and R/W `/dev/null` only), Windows Job `JOB_OBJECT_LIMIT_ACTIVE_PROCESS` (`ActiveProcessLimit = 4`), pure-Win32 zero-capability Windows `AppContainer` spawning for offline workers with `TokenIsAppContainer` reporting and Job Object fallback (`windows_appcontainer_confinement_and_fallback_work_offline` proving `windows_appcontainer_active=true`, synchronous WFP `outbound_tcp_denied=true`, and `%USERPROFILE%` `profile_write_denied=true` in [hardening_e2e.rs](../crates/ut-cli/tests/hardening_e2e.rs)), [entitlements-worker.plist](../apps/desktop/entitlements-worker.plist) (enforcing `com.apple.security.app-sandbox` with zero network entitlements), and live `agent --rpc` CaMeL `document_tainted` lookup blocking after `/pdf` ([agent_harness_e2e.rs](../crates/ut-cli/tests/agent_harness_e2e.rs)); signed macOS `codesign` runtime and interactive desktop GUI verification remain open.

### Checks on every format

Issue #19 (closed) · Extend deterministic QA (`check_segment_qa`), strict placeholder masking, and Past-K acceptance gating to every format the CLI and desktop write.

Shared evaluation (`evaluate_wire_segment` / `checked_wire_segment` in [lib.rs](../crates/ut-engine/src/lib.rs)) and checked format adapters ([localization.rs](../crates/ut-formats/src/localization.rs), [markdown.rs](../crates/ut-formats/src/markdown.rs), [html.rs](../crates/ut-formats/src/html.rs)) cover all 11 README formats plus Android `strings.xml`, `.ut-transcript.json`, audio-to-subtitles, and `translator pdf overlay` (via `QuickSession::translate_spans_checked` in [quick.rs](../crates/ut-engine/src/quick.rs)), pairing with universal 1-attempt strictly monotonic verifier-guided repair (`fake:repair-on-retry` proved in [format_checks_e2e.rs](../crates/ut-cli/tests/format_checks_e2e.rs)) and Wave 11 receipt coverage separation + zero-blocking-warning benign clean translation controls across all 14 formats + PDF overlay. Real human false-alarm calibration on open localization corpora remains open under `#2`.

### Warm and concurrent document jobs

Issue #20 (closed) · Eliminate repeated model loads for imported GGUF packs and multi-file batches without persistent background daemons.

`resolve_worker_config` ([lib.rs](../crates/ut-engine/src/lib.rs)) routes `pack:` through `llama-server-gguf:` when `llama-server` is available (`UT_LLAMA_SERVER` or `PATH`, overridable via `UT_PACK_FORCE_CLI=1`), verifies the GGUF SHA-256 at both job start and end, passes `--offline --no-cache-prompt --parallel <1..=8>`, and supports bounded `TranslateMany` worker IPC (`WorkerRequest::TranslateMany`, `WorkerSupervisor::translate_many`, `--concurrency <1..=8>`, `UT_LLAMA_PARALLEL`, plus OOXML/TXT/subtitle worker prewarm and `fake:slow:60` deterministic ordering/speedup tests in [hardening_e2e.rs](../crates/ut-cli/tests/hardening_e2e.rs)). `run_batch` reuses one `SharedBatchWorker` across compatible files (`BatchReport.worker_spawns`) with mandatory `flush_state()` isolation between files, verified on `fake:stateful-canary`. Wave 14 qualified `detect_pinned_specialist` on RTX 4090 + CPU 16T (`pack:index-q4@1.0.0` `17.27 s`, `9.1x` over CLI, `0` warnings; 4-file batch `worker_spawns=1`; CUDA0 `c1`/`c4` and CPU `2.27x` `c4` speedup, [benchmarks-rtx4090.md](benchmarks-rtx4090.md)).

### Context for the specialist models

Issue #21 (closed) · Pass bounded file context, translator notes, and confirmed TKG facts to all routes including pinned specialists, with honest receipts.

`TranslationRequest` ([prompt.rs](../crates/ut-core/src/prompt.rs)) carries `section_heading`, `next_source`, and `translator_notes` alongside `past_context` and `fuzzy_examples`, fenced inside `<ctx_nonce>` for generic routes and sanitized under a bounded 1,200-char budget (`sanitize_specialist_context`) into Index soft constraints ([index.rs](../crates/ut-core/src/index.rs)) and Hy-MT3 `[Background Information]` blocks ([specialist.rs](../crates/ut-worker/src/specialist.rs)). `.po` `msgctxt`/`#.`, `.xcstrings` `comment`, `.arb` `@key.description`, Android XML comments, Markdown/HTML headings, multi-line Quick Text lines ([quick.rs](../crates/ut-engine/src/quick.rs)), and confirmed scoped TKG facts in `HarnessRuntime::handle_natural_turn` ([harness.rs](../crates/ut-engine/src/harness.rs)) now reach workers with truthful `tkg_edges_used` and `context_receipt` counters. Wave 12 adds provisional `ObservedTermLedger` tracking (`status: "observed"`, never auto-promoted to confirmed TKG facts) and `score_context_dependency` in [repair.rs](../crates/ut-engine/src/repair.rs), and Wave 14 qualified 11 `context-en-de.json` cases, `.po` injection (`0/3` compliance across `index:q4`/`q6`/`hy-mt3:7b`), agent TKG (`tkg_facts_injected=1`), and the honest `late_cue.txt` negative result ([model-trials.md](model-trials.md)).

### Agent jobs over MCP

Issue #22 (closed) · Let confined stdio MCP clients pause long file jobs on a budget, resume from checkpoints, cancel cleanly, and distinguish synthetic demo output.

`translator mcp-serve` ([mcp.rs](../crates/ut-cli/src/mcp.rs)) implements MCP `2026-07-28` `server/discover` beside `2024-11-05` `initialize`, deterministic sorted `tool_definitions()` with `outputSchema` and `structuredContent` (and `<= 20,000`-byte bounded text summaries), top-level `backend` / `execution_mode` + `SYNTHETIC_BACKEND` warnings whenever `deterministic_fake` runs, `time_budget_ms` pausing via a joined timer thread (`status: "budget_paused"`), `ut_resume_job` (re-validating the stored job backend against `--backend`), and `ut_cancel_job`, verified offline across 3 suites in [mcp_e2e.rs](../crates/ut-cli/tests/mcp_e2e.rs) including 50-paragraph DOCX multi-hop resume parity (`mcp_50_segment_docx_budgeted_resume_matches_single_call_and_schemas`). External Python SDK v2.4.1 / Kilo reach tests stay outside offline CI.

## Desktop map and settings

The sidebar lists these views. The button at the top left hides it. Preview 14 reached them through a Menu button.

| Entry | User action and state retained | Failure and recovery |
| --- | --- | --- |
| Home, Alt+0 | Chat-first companion workspace with six-state `CompanionOrb`, quick tool launchers, bitemporal TKG & session-tree drawers (`/remember`, `/tree`, `/fork`, `/compact`), and Privacy/Online settings. | Paranoid toggle disables TKG/session persistence and locks Online to `Offline`; CaMeL document taint forces explicit confirmation cards before web lookups. |
| Translate, Alt+4 | Paste or type, choose project, pair, register, preset, glossary and backend. Translate, edit, copy or export. Try sample inserts text. The backend determines demo or real output. | The last result stays visible on cancellation, changed input or failure. Choose the source if evidence is ambiguous. |
| Documents, Alt+1 | Inspect before spending inference time. Translate a copy. Pass the same revision ID and warning location into Review. | An image or other uneditable warning points back to the original. Inspect blocked content without running a worker. |
| Review, Alt+2 | Approve here affects one document. Save to project also writes project translation memory. Retry and polish use the recorded revision context. | Repair broken inline tags, retain the base for polish and export a separate reviewed copy. |
| Captions and media, Alt+3 | Open a clip for transcription or use Look and replay to inspect an annotation track with its matching source. | Keep inaudible spans visible. No mic or speaker permission is needed for file replay. |
| History, Alt+5 | Resume from checkpoints or retry the pending save. Open Review by job ID. | Restore the exact original if its digest changed. Retry Save uses the next free name and no inference. Purge needs explicit confirmation. |
| Models, Alt+6 | Import local weights, declare pairs, verify hashes and select a version. | A missing model, undeclared pair or bad digest ends that operation. Selecting a replacement is explicit. Removal covers all versions of that pack. |
| Unknown language, Alt+7 | Explore unfamiliar text, review evidence or start First Contact for a separate encounter. | No global vocabulary promotion. Keep restricted evidence in its own file. |
| Help, Alt+8 | Check navigation and shortcut hints. Choose the theme. | If a global shortcut is unavailable, use the focused text field. |
| Interpret, Alt+9 | Type or speak one turn on either side of a two-way conversation. Each turn shows both languages. | A failed or stopped turn adds nothing and keeps the typed text. Nothing is saved without Save. |

Device settings cover installed packs and runtimes. Project settings cover terminology and presets. Each job captures effective translation options, source digest and revision. Per-result changes have the smallest scope. Future settings work should expose these scopes before saving, with a reset action at each level. Preserve the original bytes on handoff, even when detection uses a shortened sample.

## Additional test design

- A recording with supplied boundaries omits a difficult part of the task. A [review of simultaneous translation research](https://aclanthology.org/2025.tacl-1.14/) describes how widespread that shortcut is. Retain supplied intervals for diagnosis and publish an independent full-recording score.
- [COMPASS](https://aclanthology.org/2026.findings-emnlp.2194/) found that speech systems close on translation quality can differ substantially on speaker preservation and naturalness. A text round trip alone cannot validate read-aloud or voice-to-voice quality.
- [WMT 2026](https://aclanthology.org/2026.wmt-main.48/) compares error spans side by side. For a model change, show reviewers the same document and context with randomized candidate order. Keep the specific disputed spans alongside speed and memory results.
- [Experiments with Xibe and Chintang](https://aclanthology.org/2026.findings-emnlp.281/) studied reliable grammatical guidance in languages with reference materials. They motivate testing the effect of each piece of evidence. They do not establish that a novel script can be deciphered without external evidence.

- [Unicode script properties](https://www.unicode.org/reports/tr24/) inform span detection. A writing system can serve multiple languages. Shared punctuation, short input and Han-only text require caution. Validate both abstention and false certainty before adding profiles.
- [Ollama generation metrics](https://docs.ollama.com/api/generate) distinguish model loading and generation. The app also pays worker startup, input preparation, IPC, flushing and QA. Measure until usable output. A warm process can still pay model loading costs.
- The [Index-Translate model card](https://huggingface.co/IndexTeam/Index-Translate-9B) and [reference implementation](https://github.com/bilibili/Index-Translate/blob/614c73cba3889a62defbab6c1a816bb00f7b17b2/inference/llm/translate.py) motivate separate tests for plain input, mandatory terms and register. Compare Q4_K_M and Q6_K with identical inputs, tokenizer, template, greedy settings, thinking disabled, context and runtime. Record publisher hash, license, tokens, actual memory, first validated segment and whole-job time. Test malformed twins, swapped tag bindings and valid localized numbers. Compare blind bilingual judgments separately from hard failures and false alarms. Preserve the incumbent without a demonstrated gain on a real job.
- [Windows OCR word boxes](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr.ocrword.boundingrect?view=winrt-26100) support spatial citations. [WebVTT](https://www.w3.org/TR/webvtt1/) supports timed cues. Keep spoken and visual text on separate tracks. [Research on caption revision](https://aclanthology.org/2020.iwslt-1.27/) motivates measuring stability alongside delay.
- [Research on learning from parallel examples](https://proceedings.iclr.cc/paper_files/paper/2025/hash/20f44da80080d76bbc35bca0027f14e6-Abstract-Conference.html) motivates ablation. Remove or contradict one anchor, recompute only supported claims and compare against unexamined material. Do not treat duplicate files as independent witnesses.

## Longer roadmap

The linked issues cover current delivery. PDF extraction, OS worker restrictions, mobile packaging and custom voices below have no dedicated open issue. The visual region, installation and speech tests above provide starting points. Assign separate acceptance tests when these enter active development.

1. **Wave 6** can proceed as independent local adapters. Start PDF reading with page and region citations for selectable text, then compare scanned pages against known transcriptions. Keep the current structural-only PDF notice until extraction passes. Test a licensed local VAD and recognizer on timing, words, names and silence before enabling a neural pack. Track model tests by exact version and direction.
2. **Wave 7** starts with least-privilege worker policies and denial tests on each OS. Pair unsigned archive checks with clean installs, editor round trips, keyboard and screen-reader checks. Exercise mobile bindings on real devices before advertising a shell. Signing and distribution are separate release operations.
3. **Wave 8** starts with explicit playback of confirmed text using a licensed stock voice. Test interruption, echo, stop and device loss. Treat custom voices, persistent audio and live capture as independent opt-ins. Keep text-only use available.

## Continuous checks

Check the roadmap against delivery sections locally. The second command also compares the exact open set and the link back from each GitHub issue. CI runs the first command offline.

```sh
python -I -B scripts/check-roadmap.py
gh issue list --state open --limit 1000 --json number,body | python -I -B scripts/check-roadmap.py --issues
```

CI also runs both [paired case](check-cases.md) splits against their recorded baselines with networking removed, and confirms that the evaluation run observed no network interface other than loopback.

Every fix needs a reproducible case, original-byte checks where applicable and a failure path. CI runs locked workspace tests and Clippy, builds the desktop separately, enforces at least 80% workspace line coverage on Windows, and checks dependencies, Markdown links and an isolated CLI run on Linux. Failed isolation is a failed check. Record host-specific results separately from the configured matrix. Do not infer translation quality, signatures or network enforcement from a successful build.
