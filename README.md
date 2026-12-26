# Universal Translator

**Local-first translation, document round-trip, speech rehearsal, and language study — zero cloud dependencies.**

[Download Preview 25](https://github.com/pueo-labs/universal-translator/releases/tag/v0.1.0-preview.25) · [Quick Start](#quick-start) · [Agent Harness](docs/agent-harness.md) · [User Guide](docs/guide.md) · [CLI Reference](docs/guide.md#cli-usage) · [Roadmap](ROADMAP.md) · [Security](docs/evaluation-and-security.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/quick-text-dark.png">
  <img src="docs/screenshots/quick-text.png" alt="Universal Translator on Windows. A sidebar lists the modes. A message about a train leaving at 09:30 from platform 4 is on the left and its German translation is on the right.">
</picture>

*English to German on Windows using Qwen2.5 14B via local Ollama on CPU (~1 minute). For GPU timings and repeated trials, see [real translation and timings](docs/local-validation.md).*

---

## Features at a Glance

| Workflow | What it does | Details |
| --- | --- | --- |
| **Agentic Home, TKG & TUI** | Launch a Pi-inspired Rust agentic main screen (`Home`, `Alt+0`) with optional companion name, state-reactive `CompanionOrb`, scoped bitemporal SQLite memory injected into `translator_notes` with honest `context_receipt` accounting, Paranoid zero-logging (`--ephemeral`), three-tier Offline/Ask/Allowlist gating with CaMeL document-taint enforcement, split-pane `translator tui` / `translator agent --rpc`, and resumable MCP `2026-07-28` stdio jobs (`translator mcp-serve`). | [Agent Harness](docs/agent-harness.md) |
| **Text & Links** | Translate text locally (including multi-line context across Quick Text lines) or paste a public HTTPS link (`Load page` fetches explicitly with no redirects or scripts). | [User Guide](docs/guide.md) |
| **Documents & Review** | Translate `.docx`, `.pptx`, `.xlsx`, Markdown, HTML, `.po`, `.xcstrings`, `.ftl`, `.mf2`, `.arb`, Android `strings.xml`, and captions with deterministic QA checks (including semantic/temporal frames via `frame analyze`), optional `--langpack <pack.json>` MTOB language-pack prompts (`langpack_v1` resume persistence + bounded 1-attempt strictly monotonic `verify_against_langpack` repair), optional per-segment GBNF + logprob entropy (`UT_LLAMA_GBNF=1`, `UT_LLAMA_LOGPROBS=1`, plus `with_filtered_lookahead` short-cell `next_source`/`past_context` digit-bleed isolation), 1-attempt monotonic self-repair, bounded `--concurrency`, strict printf/ICU placeholder masking, Markdown structural parity, and untouched XML/media preservation, plus coordinate-anchored local PDF spans (`/ToUnicode` Type0 CMaps, Form XObjects, wrapped-line de-hyphenation) into zero-script warning-annotated bilingual HTML overlays (`translator pdf extract\|overlay\|ocr-track`, `/pdf <path>`). Flag layout risks and revise individual segments without re-running the job. | [Document Round-Trip](docs/document-roundtrip.md) · [PhD Waves A–I](docs/phd-architecture.md) |
| **Comedy & Rehearsal** | Turn a situation or existing joke into angles, dialogue, a one-minute bit, or a five-part set; run offline `comedy check` (36 Japanese homograph traps, `MISSING_PRE_PUNCHLINE_PAUSE`, `CUMULATIVE_BREATH_OVERLOAD`, `ComedyBrief` / `guard_comedy_script` audience & protected-fact checks) and `comedy diff` (pause ratios, `pace_summary`, callback, and audio-reuse checks); rehearse either dialogue role with Japanese pronunciation overrides and export timed WAV + WebVTT. | [Comedy & Japanese Rehearsal](docs/comedy.md) · [Sample Set](docs/examples/office-lights.utset) |
| **Interpret & Shortcut** | Two-way turn-by-turn translation (`Interpret`) plus Windows **Ctrl+Alt+T** selection strip (verified on Windows 11 Notepad `RichEditD2DPT`, including guarded `InsertPlan`/`verify_before_insert` dry-run refusal checks; password fields and elevated windows refused). | [Interpret](docs/interpret.md) · [Shortcut Strip](docs/shortcut-strip.md) |
| **Pictures & Speech** | Translate signs with a [vision model](docs/screenshots/direct-image.png), update every block of one recurring sign via `Update occurrence`, transcribe short WAVs via the optional [Python voice helper](docs/local-models.md), run `SpeechSessionGuard` echo/barge-in/stop checks (`audio session-bench`), retime/split/selectively undo caption wording suggestions, and practice lines with a local tutor. | [Captions & Practice](docs/preview-6.md) · [Audio & Subtitles](docs/audio-and-subtitles.md) |
| **Unknown Language** | Induce and revise word-form patterns from examples (`scripts/research/unknown_text_pilot.py`), run synthetic language labs, segment morphology via FST/MDL (`morphology segment`), ingest/retrieve/verify portable MTOB language packs (`langpack ingest-igt\|retrieve\|verify`, `translate --langpack`), explore grounded encounters with CCG/RSA/Optimal-Transport decipherment and Phase 2 glyph/tone evaluation (`first-contact ccg-bench\|rsa-demo\|decipher\|phase2-bench`), and extract pure-Rust acoustic prosody/DTW motifs (`audio prosody\|motifs`). | [Word Patterns](docs/word-patterns.md) · [Language Lab](docs/language-lab.md) · [First Contact](docs/first-contact.md) · [PhD Waves A–I](docs/phd-architecture.md) |
| **Batch Comparison** | Watch an inbox folder, translate directory batches on one reused warm worker (`FlushState` isolated between files), compare two independent local models with optional return translations, and review paired media (`png` / `wav`) side by side. | [Local Comparison](docs/local-comparison.md) · [Paired Media](docs/paired-media.md) |

---

## Quick Start

### Desktop App

1. Download the archive for your OS and verify its digest against `SHA256SUMS.txt`.
2. Extract the full archive and launch `bin/ut-desktop` (or `bin/ut-desktop.exe`; Windows users can [add a Start shortcut](docs/windows.md)).
3. Choose an installed local model (such as local Ollama or an imported GGUF pack) below the editor, or open **Settings → Find models** ([model & voice setup](docs/local-models.md)). With no model installed, **Try sample** or **Comedy → Open set** lets you explore offline.

### CLI from Source

Requires Rust, Cargo, and a C toolchain (`--locked` uses pinned crates with zero HTTP/TLS dependencies in the 14-crate core workspace):

```sh
cargo build --release --locked -p ut-cli
./target/release/translator doctor --json
./target/release/translator fixtures generate ./demo && ./target/release/translator inspect ./demo/quarterly-plan.docx --json
```

---

## Measured Quality & Limits

- **720 translations across 15 languages:** Local model routes were close on most pairs, while reference-overlap metrics rewarded contradictions in 5 of 6 story cases ([comparison results](docs/local-comparison.md#what-did-the-two-models-actually-do) · [translation practice](docs/translation-practice.md)).
- **Checks vs. swapped facts:** Unified clause-pair bindings, Japanese kanji/katakana phonetic entity matching, Spanish exceptive restriction handling, and eight-language modality checks catch `168/168` development cases and **`147/168`** blindly held-back cases (up from `144` in Wave 10, `141` in Wave 5, `123` in Preview 19, and `66` originally, closing `role` `21/21` and `entity` `21/21`), keeping `0` false alarms on correct translations and `3` harmless rewording false alarms, with `21` held-back `time_swap` cases remaining open ([paired check cases](docs/check-cases.md) · [check replay](docs/translation-checks.md)).
- **Local runtime & OS worker isolation:** Offline workers pair proxy-env removal with `RLIMIT_CORE=0`, Linux `seccomp-bpf` socket denial + pure-`libc` Landlock LSM filesystem confinement (verified alongside `libxkbcommon-x11-0` `xvfb-run` `1240x760` X11 window mapping and `43,620 B` X11 PNG capture inside `--network none` `Ubuntu 24.04` & `Debian 13` containers via `sandbox-canary`), Unix `setpgid`, macOS App Sandbox worker entitlements ([entitlements-worker.plist](apps/desktop/entitlements-worker.plist) with zero network entitlements), Windows zero-capability `AppContainer` spawning with pipe-inheritance + direct `TerminateProcess` cancellation (`hardening_e2e` `15/15` across consecutive runs, with Job Object UI + `ActiveProcessLimit = 4` fallback), and Paranoid `--ephemeral` zero-byte disk isolation across desktop/TUI/CLI/RPC ([evaluation & security](docs/evaluation-and-security.md) · [preview checks](docs/preview-validation.md)).
- **Hardware, Office 16 COM, speech, comedy & vision:** Clean-profile Windows qualification (`restricted PATH`, SHA-256 verified binaries, `index-q4@1.0.0`, `FileStream` `retry-save` `126 ms`, `scripts/test-office.ps1` `Invoke-ComMethod` COM fix passing in both PowerShell `5.1` and `7.6`, `scripts/test-windows-preview.ps1` `$nordic` ambiguity check passing `exit 0`, `scripts/test-selection.ps1` `23/23`), RTX 4090 + CPU 16T specialist trials (`index:q4` default, `hy-mt3:7b` fast text peer, `pack:` `17.27 s` vs `157.7 s` CLI, `0/3` `.po` prompt-injection compliance, `bank.png` + multi-shot `clip.mp4` + `replay link --occurrence o1` with `0` stale overlays), `SpeechSessionGuard` (`audio session-bench`: `suppressed_echo_count=3`, `barge_in_count=1`, `0` post-stop spoken) + live bidirectional `en <-> de` speech pipeline (`en->de` `--syntax-compare` `2 -> 0` mid-clause commits; `de->en` `0.45x` German self-echo `suppressed_echo_count=1`; `0` stale/superseded/echo words spoken), RTX 4090 `gemma-4-26B-A4B-it-UD-Q4_K_M.gguf` Japanese comedy pilot (`cafe_lights.utset` `6` beats / `27.6s` / `220,079 B` PNG, `comedy check` trap probes, `comedy diff` `5/6` reusable beats + `CALLBACK_BROKEN`, safe missing Japanese voice refusal, Piper `en_US-lessac-medium` `exact_pcm_reused=3`), Wave A2/H/I/Polish GBNF + `with_filtered_lookahead` (`product-deck.pptx` `index:q4` `532321fe`: `tbl0_c2` = `"Null-Netzwerk-Ausgang"`, `0` `NUMBER_MISMATCH`, `suspicious: 0`, `10/10` in `8,768 ms` / `8,836 ms` wall, `3` non-numeric structural warnings vs. pre-polish `4` warnings / `1` `'7'` bleed), Wave H/I MTOB `--langpack` (`hy-mt3:7b`, `--from qaa --to en`: bounded 1-attempt `verify_against_langpack` repair + `Past-K` suppression raised direct `--langpack` batch to **`69.24 chrF++`, `23/24` (`95.8%`) stems, `4/6` verify, `mean_gloss_cov=0.9167`**, matching 6-spawn per-sentence byte-for-byte), and [`unknown_text_pilot.py`](scripts/research/unknown_text_pilot.py) (`0` wrong on absent/random/rotated controls vs `naive=4`) ([RTX 4090 benchmarks](docs/benchmarks-rtx4090.md) · [model trials](docs/model-trials.md) · [PhD Waves A–I](docs/phd-architecture.md) · [preview checks](docs/preview-validation.md)). Three model setups agreed on a train's time and platform but split on a swimming duck; in Finnish noun trials, supplying a real genitive resolved 512/512 plurals while guessing it gave zero gain ([field experiments](docs/field-experiments.md) · [active questioning](docs/question-selection.md) · [count contrast](docs/count-contrast.md)).
- **Language detection & accessibility:** Conformal open-set detector profiles (`--conformal`, `--alpha`, `--code-switches`, `is_bare_url_uri_or_path` abstention) reach `594/704` (`0` wrong labels, `104/104` `gl`/`af`/`is` controls withheld) on 18-language dev passages, `1,705/2,100` (`5` wrong labels, `0.24%` error vs. Wave 17 `1,514/18/568`) on blind held-out sentences (`300..399`), `878/2,100` (`19` errors vs. `605/37/1,458`) on `--prefix 18`, and **`144/144` guard OK, `0` wrong confident, `69/75 = 92.0%`** on [`identification_strata.py`](scripts/research/identification_strata.py) plus exact UTF-8/BOM/CRLF/span preservation on `--from` reopen ([source identification](docs/source-identification.md) · [PhD Waves A–I](docs/phd-architecture.md)); desktop accessibility trees pass `19` automated headless tests and `27/27` Windows UIA view/scale checks (`1.0`/`1.5`/`2.0`), while live screen-reader listening and IME tests remain open ([keyboard & screen reader](docs/keyboard-and-screen-reader.md)).

---

## Documentation

| Area | Document |
| --- | --- |
| **Direction & Planning** | [Product Vision](VISION.md) · [Roadmap](ROADMAP.md) · [10× Roadmap Research](docs/10x-roadmap-research.md) · [Open Delivery Waves & Acceptance Tests](docs/delivery-waves.md) |
| **Guides & Workflows** | [Agentic Harness, TKG & Companion Orb](docs/agent-harness.md) · [User & CLI Guide](docs/guide.md) · [Local Models & Voice Setup](docs/local-models.md) · [Comedy & Japanese Rehearsal](docs/comedy.md) · [Windows Install](docs/windows.md) |
| **Architecture & Hardening** | [Architecture & Rust Stack](docs/architecture-and-stack.md) · [PhD Waves A–I Architecture](docs/phd-architecture.md) · [Evaluation & Security Threat Model](docs/evaluation-and-security.md) · [Terminology, Memory & QA](docs/terminology-memory-and-qa.md) |
| **Benchmarks & Methods** | [RTX 4090, Office 16 & FFI Benchmarks](docs/benchmarks-rtx4090.md) · [CPU & GPU Trials](docs/model-trials.md) · [Field & Translation Methods](docs/field-and-translation-methods.md) · [Unknown Scripts](docs/reading-unknown-scripts.md) |
| **Integrations & License** | [Native OS C-ABI Bindings](bindings/README.md) · [Portable Agent Skill](skills/universal-translator/SKILL.md) · [Release Notes](docs/release-notes.md) · [Apache 2.0 License](LICENSE) |
