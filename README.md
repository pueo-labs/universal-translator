# Universal Translator `v1.4.0`

Translate a passage, review a document in place, rehearse a conversation or explore an unfamiliar writing system. Work locally from the desktop, CLI or an embedded app.

[Releases](https://github.com/pueo-labs/universal-translator/releases) · [Quick Start](#quick-start) · [Agent Harness](docs/agent-harness.md) · [User Guide](docs/guide.md) · [CLI Reference](docs/guide.md#cli-usage) · [Roadmap](ROADMAP.md) · [Security](docs/evaluation-and-security.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/quick-text-dark.png">
  <img src="docs/screenshots/quick-text.png" alt="Universal Translator on Windows. A sidebar lists the modes. A message about a train leaving at 09:30 from platform 4 is on the left and its German translation is on the right.">
</picture>

*English to German on Windows using Qwen2.5 14B via local Ollama on CPU (~1 minute). For GPU timings and repeated trials, see [real translation and timings](docs/local-validation.md).*

---

## New in 1.4

- [Benchmark First Contact across rotated held-out splits](docs/question-selection.md) with `translator first-contact heldout-bench` covering permuted ontology orderings, complete disjoint K-fold cross-validation across all 24 pairs, variable opaque inventory shapes, grounded correction isolation with save/reopen parity, and six planted negative controls.
- [Catch contradictory Japanese minute readings](docs/short-film-localization.md) in `translator comedy check` and short-film checks when explicit `{display|reading}` annotations conflict with Japanese minute-counter sandhi (`ippun`/`sanpun`/`roppun`/`juppun`).
- [Validate short-film localization offline](docs/short-film-localization.md) with an optional embedded `.utset` storyboard, frozen development and held-out English-to-Japanese text/shot contrast splits (`translator eval short-film`), reveal-timing and deadpan-contrast checks, and non-destructive single-beat repair (`translator comedy repair`).
- [Verify run manifests](docs/local-service.md) and [replay conversation corrections](docs/interpret.md) offline with `translator manifest verify` and `translator live-captions --playback`.

## What can I do?

| Start with | Try this | Guide |
| --- | --- | --- |
| A sentence | Compare local models, review warnings and edit the translation. On Windows, preview a selection with Ctrl+Alt+T. Replacement requires a separate action. | [Quick Text](docs/guide.md) · [Selection](docs/shortcut-strip.md) |
| A document | Translate Office files, Markdown, HTML, localization files or captions. Review individual segments, resume interrupted jobs and export a new copy. Extract selectable PDF spans into a bilingual overlay. | [Document round-trip](docs/document-roundtrip.md) |
| A conversation | Prepare temporary names and terms. Correct a turn, repeat its translation with a local voice and save the transcript only if you choose. | [Interpret](docs/interpret.md) |
| A joke or story | Draft a Japanese set, edit readings and pauses, rehearse each role and prepare a blinded listening comparison. | [Comedy and rehearsal](docs/comedy.md) · [Sample set](docs/examples/office-lights.utset) |
| A recording or image | Transcribe speech with the optional local helper, edit timed captions, or compare spoken and printed passages. | [Audio and subtitles](docs/audio-and-subtitles.md) · [Paired media](docs/paired-media.md) |
| Unfamiliar symbols or speech | Inspect repeated glyphs and acoustic patterns. Keep a partner's observations, hypotheses and agreements separate. Export CLDF or ELAN evidence. | [First Contact](docs/first-contact.md) · [Language lab](docs/language-lab.md) |
| A batch or automation | Use the CLI, local agent, MCP tools or an offline JSON-RPC service. Integrate the same Rust engine through the C ABI. | [Agent harness](docs/agent-harness.md) · [Local service](docs/local-service.md) · [SDKs](bindings/README.md) |

## Desktop tour

| View | What you can do |
| --- | --- |
| **Home Companion (`Alt+0`)** | Default agentic launch workspace featuring the six-state `CompanionOrb`, Paranoid `--ephemeral` zero-logging lock, three-tier online gating, scoped bitemporal SQLite TKG & session-tree drawers, and direct launchers.<br><picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/home-companion-dark.png"><img src="docs/screenshots/home-companion.png" alt="Universal Translator v1.0.0 Home companion view showing the six-state CompanionOrb, Paranoid Zero-Log badge, Memory and Tree drawer, Privacy controls, and quick mode buttons." width="520"></picture> |
| **Unknown Language (`Alt+7`)** | Added offline read-only **Inspect image** and **Inspect audio** tools backed by real-image Sauvola/Otsu + deskew segmentation (`visual_script.rs`) and tonal CMVN acoustic unit discovery (`acoustic_units.rs`).<br><img src="docs/screenshots/unknown-language-discover.png" alt="Universal Translator v1.0.0 Unknown language view showing Explore text, Word patterns, First Contact, and read-only Inspect image and Inspect audio controls." width="520"> |
| **History & Scoped Purge (`Alt+5`)** | Strictly separates safe per-job recovery (`Resume` / `Retry Save`) from irreversible target-bound database deletion (`Preview & delete project`), while keeping source files intact.<br><img src="docs/screenshots/history-recovery-purge.png" alt="Universal Translator v1.0.0 History view showing Refresh jobs, Preview and delete project button, and separation notice between job recovery and previewed deletion." width="520"> |

---

## Quick Start

### Desktop App

1. Download the `v1.4.0` archive for your OS from [Releases](https://github.com/pueo-labs/universal-translator/releases) and verify its digest against `SHA256SUMS.txt`.
2. Extract the full archive and launch `bin/ut-desktop` (or `bin/ut-desktop.exe`; Windows users can [add a Start shortcut](docs/windows.md)).
3. Choose an installed local model (such as local Ollama or an imported GGUF pack) below the editor, or open **Settings → Find models** (**Models → Look for models**) ([model & voice setup](docs/local-models.md)). With no model installed, **Try sample** or **Comedy → Open set** lets you explore offline.

### CLI from Source

Requires Rust, Cargo, and a C toolchain (`--locked` uses pinned crates with zero HTTP/TLS dependencies in the 14-crate core workspace):

```sh
cargo build --release --locked -p ut-cli
./target/release/translator doctor --json
./target/release/translator fixtures generate ./demo && ./target/release/translator inspect ./demo/quarterly-plan.docx --json
```

---

### Integrate with another app

Run `translator serve --self-test --json` to exercise the service without an installed model. Use `--stdio` for a child process or `--ipc` for a local socket or Windows pipe. HTTP requires an explicit loopback bind. See the [service guide](docs/local-service.md) for examples, limits and run manifests. The [release notes](docs/release-notes.md) list changes in v1.4.0.

## Measured quality and limits

- **Translation quality.** In [720 translations across 15 languages](docs/local-comparison.md), model rankings often depended on the passage. Our [paired checks](docs/check-cases.md) caught 168 of 168 harmful changes in development and 147 of 168 on the held-back split. All 21 remaining misses involved swapped times. Correct translations triggered zero warnings and harmless rewordings triggered three. Review consequential details before relying on a translation.
- **Discovery.** A cluster shows recurring structure. Establishing meaning takes independent evidence. The [Blade lab](docs/blade-validation-lab.md) separates synthetic controls from privately supplied material. The [question-selection study](docs/question-selection.md) measures generated exchanges.
- **Privacy.** Core translation runs locally. Loading a public link is an explicit network action. Check [model setup](docs/local-models.md) and [security and evaluation](docs/evaluation-and-security.md) for worker isolation and limits. The demo backend shows sample output only.

## What's next

The [roadmap](ROADMAP.md) tracks all eight open issues and the [delivery tests](docs/delivery-waves.md) describe how to qualify each one. Japanese rehearsal and first launch on Linux come first. Live accessibility, microphones, partner exchanges, selection hosts, independent research material and service reliability each need their own evidence.

## Documentation

| Area | Document |
| --- | --- |
| **Direction & Planning** | [Product Vision](VISION.md) · [Roadmap](ROADMAP.md) · [10× Roadmap Research](docs/10x-roadmap-research.md) · [Open Delivery Waves & Acceptance Tests](docs/delivery-waves.md) |
| **Guides & Workflows** | [Agentic Harness, TKG & Companion Orb](docs/agent-harness.md) · [User & CLI Guide](docs/guide.md) · [Local Models & Voice Setup](docs/local-models.md) · [Comedy & Japanese Rehearsal](docs/comedy.md) · [Windows Install](docs/windows.md) |
| **Architecture & Hardening** | [Architecture & Rust Stack](docs/architecture-and-stack.md) · [PhD Waves A–Q Architecture](docs/phd-architecture.md) · [Evaluation & Security Threat Model](docs/evaluation-and-security.md) · [Terminology, Memory & QA](docs/terminology-memory-and-qa.md) |
| **Benchmarks & Methods** | [RTX 4090, Office 16 & FFI Benchmarks](docs/benchmarks-rtx4090.md) · [CPU & GPU Trials](docs/model-trials.md) · [Field & Translation Methods](docs/field-and-translation-methods.md) · [Unknown Scripts](docs/reading-unknown-scripts.md) |
| **Integrations & License** | [Native OS C-ABI Bindings](bindings/README.md) · [Portable Agent Skill](skills/universal-translator/SKILL.md) · [Release Notes](docs/release-notes.md) · [Apache 2.0 License](LICENSE) |
