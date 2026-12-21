# Roadmap

**Updated December 21, 2026.** [Preview 20](docs/release-notes.md) introduces a Pi-inspired Rust agentic harness across the desktop main screen (`Home`, `Alt+0`), CLI/JSON-RPC (`translator agent`), and split-pane Rust TUI (`translator tui`), backed by a scoped bitemporal SQLite Temporal Knowledge Graph (`tkg.rs`), customizable companion name and six-state animated `CompanionOrb`, Privacy-First and Paranoid zero-logging (`--ephemeral`) controls, CaMeL-enforced three-tier Online Settings, and scoped comedy preparation pipelines (building on Preview 19's cross-lingual bindings, Bayesian First Contact, and Pareto caption sweep). The [delivery tests](docs/delivery-waves.md) track what works and what remains open. [Previous plans](docs/roadmap-history.md) preserve earlier estimates.

## What comes first

1. **Write and rehearse comedy in another language** ([#13](https://github.com/pueo-labs/universal-translator/issues/13)). Start with Japanese. Turn ordinary context or an existing joke into a line, a short exchange and a complete timed set. Let the performer hear it in Japanese, change the reading or pause on one line, and repair a callback without losing the rest. The [Japanese pilot](docs/comedy.md) produced 40 spoken lines in 259.895 seconds and revised the ending while preserving 39 lines of audio. The first trial lost a key fact. Preview 16 adds draft comparison and silent turns for either dialogue role. Next test fact retention, distinct voices and timing with performers. Require blind listener comparisons, a live read and a second room before calling this ready.
2. **Then qualify the Linux preview and first run** ([#14](https://github.com/pueo-labs/universal-translator/issues/14)). Preview 16 limits x64 to glibc 2.39 and checks the same archive on both distributions without a display. Run it with a real display and audio devices on Ubuntu 24.04 and Debian 13 through clean launch, editing, recovery and a corrected spoken turn with #11, #6 and #10. Preview 15 retains its [published requirements](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/release-notes.md#linux-compatibility).

The [goal](VISION.md) is a local translator that can follow a passage from its source to a usable result. For unfamiliar material it should show what an interpretation rests on, where it fails and which example would help next.

## What changed our priorities

- **Measure a check before trusting it.** [Paired cases](docs/check-cases.md) give each passage a correct translation, a harmful change and a harmless rewording. In Preview 19, cross-lingual propositional bindings and eight-language modality rules raised blind detection on the held-back 168-case split from `66` to `123` (development `168 / 168`) while cutting harmless rewording false alarms from `24` to `3` (`0` on correct translations). Entity swaps, time swaps, and Dutch role swaps still pass (`45` missed). Judge the next check on those same sealed cases and never tune on them.

- **Spend extra compute where it changes a decision.** In [720 translations](docs/local-comparison.md) only Finnish had a paired interval excluding zero. The next comparison should measure which consequential mistakes a second route fixes and which it introduces. The [paired-media test](docs/paired-media.md) caught a shared mistake on a single passage. Next locate the relevant page region and audio interval, then test whether a correction improves the delivered file. Keep the source attached to every change.

- **A useful guess must be easy to correct.** On 2,100 held-out sentences the new detector assigned 30 wrong labels, down from 729. It withheld 981 answers. Spanish lost 21 correct labels. Test improvements on independent documents and retain the option to explore material outside the supported languages.

- **A fluent passage can be wrong.** Index dropped a departure time in Korean and turned a platform into a carriage in Portuguese. [Replay 45 cases](docs/translation-checks.md) and check associations as well as values. Two Index variants interpreted a swimming duck as a person lowering her head. Hy-MT3 recovered the bird. Joining the sentences reversed the result. [Replay the context cases](docs/field-experiments.md#translation-in-context). Compare decisions across passages and inspect the rendered file.
- **More useful evidence can beat more guesses.** On a separate set of 512 Finnish nouns, the learner matched 162 plurals from dictionary forms. A supplied genitive gave 512 matches. Predicting that extra form gave no improvement. Rotating the links between nouns and forms produced 512 errors. [Reproduce the controls](docs/field-experiments.md#finnish-noun-forms). The next problem is finding a trustworthy link without being given the answer.
- **Correction is part of the job.** [Field linguists and translators](docs/field-and-translation-methods.md) preserve context, test alternatives and revise at different levels. A spelling edit, an audience preference, a proposed reading and a partner agreement should each affect only the right work.

## Supporting delivery work

| Wave | Outcome to demonstrate | Issues |
| --- | --- | --- |
| 1. Start and recover | From a clean profile, inspect an input without a model, handle ambiguous language, choose an installed route and recover the same draft after interruption. Exercise the keyboard, screen reader and large text. | [#11](https://github.com/pueo-labs/universal-translator/issues/11), [#8](https://github.com/pueo-labs/universal-translator/issues/8), [#6](https://github.com/pueo-labs/universal-translator/issues/6) |
| 2. Correct the original passage | Change one sentence, slide shape or sign in context. Check the exported file in an editor or at the right video time. Report partial work, preserve unrelated content and retry a blocked save. | [#1](https://github.com/pueo-labs/universal-translator/issues/1), [#9](https://github.com/pueo-labs/universal-translator/issues/9) |
| 2a. Undo a caption suggestion | Remove one earlier wording change while preserving later timing and unrelated corrections. | [#12](https://github.com/pueo-labs/universal-translator/issues/12) |
| 3. Choose the route | Compare local models against the same hidden passages. Score meaning, effort to fix, time to useful output, memory, cancellation and project isolation on CPU and each available accelerator. | [#2](https://github.com/pueo-labs/universal-translator/issues/2), [#7](https://github.com/pueo-labs/universal-translator/issues/7) |
| 4. Handle a real correction in speech | Start with continuous recordings. Check changing dates, interruption, speaker turns and silence before live playback. Measure both what the listener heard and how long it took. | [#10](https://github.com/pueo-labs/universal-translator/issues/10), [#7](https://github.com/pueo-labs/universal-translator/issues/7) |
| 5. Translate a selection deliberately | Reuse the working composer from an explicit shortcut. Verify denial, sensitive controls, cancellation and focus changes on each supported OS. | [#4](https://github.com/pueo-labs/universal-translator/issues/4) |

## Discovery runs alongside delivery

Follow the [evidence and control experiments](docs/reading-unknown-scripts.md). A proposed reading should predict something about a different artifact. A familiar-looking character, a convincing story or two agreeing models cannot establish the reading.

The [question-selection comparison](docs/question-selection.md) used a fixed inventory and split. Repeat with different hidden pairs and unfamiliar concepts before drawing conclusions about the advantage of active questioning.

1. **Find the evidence** ([#5](https://github.com/pueo-labs/universal-translator/issues/5)). Repeat the [masked Finnish pilot](docs/delivery-waves.md#unknown-text-and-word-forms) on unrelated word families. Use a [generated language](docs/language-lab.md) and a known transcription. Hide boundaries and labels, add distractors, retrieve competing parallels and hold out entire families. Preserve region citations and disputed analyses through [batch resume](docs/guide.md) and retraction. Score alignment, grammatical form and interpretation separately.
2. **Choose what to ask** ([#3](https://github.com/pueo-labs/universal-translator/issues/3)). Extend the [six-rule experiment](docs/count-contrast.md) from labeled replies to glyphs and tones. Include a meaning outside the candidate list. Compare against a fixed order under the same budget. Test a new combination, a declined response, a correction and a partner switch. Never turn silence into agreement.
3. **Transfer to independent sources** ([#5](https://github.com/pueo-labs/universal-translator/issues/5), [#3](https://github.com/pueo-labs/universal-translator/issues/3)). Use rights-cleared, known readings before [historical targets](docs/decipherment.md). Separate archive claims, observations from a living partner and approved translation memory. Measure false confidence when anchors are absent or wrong. Preserve failed [hypotheses and replays](docs/research-families.md).

## How progress is judged

Run generated tests offline, then compare local weights where available. Keep untested devices, permissions and languages explicit and continue independent work. External research integrations currently exchange files. Any future metered call requires explicit approval. Never rely on a hidden paid fallback. A successful build does not establish translation quality.

[Model comparisons](docs/model-trials.md) · [Security and evaluation](docs/evaluation-and-security.md) · [Longer-term plans](docs/delivery-waves.md#longer-roadmap) · [Research background](docs/research-to-roadmap-2026-12-16.md)
