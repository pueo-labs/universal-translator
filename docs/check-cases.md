# Does a check catch the change that matters?

A translation can keep every number and still say that Nora paid Mara when Mara paid Nora. A check can also raise an alarm on a correct sentence that was merely reordered. The paired cases measure both failures at once, without a model.

## Run them

```sh
translator eval checks --file docs/eval/twins-dev.json
translator eval checks --file docs/eval/twins-sealed.json --baseline docs/eval/twins-sealed-baseline.json
```

Each case holds an English source and three translations into one language.

| Translation | What it is | Expected |
| --- | --- | --- |
| Correct | A plain translation | No alarm |
| Harmful | One change of meaning, such as a swapped payer or a dropped time | An alarm |
| Harmless | The same meaning in different words or order | No alarm |

The command runs the same automatic checks the app applies to a translated passage. A warning or a blocking result counts as an alarm. The JSON report lists case IDs and counts. It omits the passages.

`--baseline` compares the run with a recorded outcome and fails on any difference, including an improvement. Record a new baseline on purpose with `--write-baseline` after reviewing what changed.

## Two splits

| File | Use |
| --- | --- |
| [Development](eval/twins-dev.json) | May guide a change to a check. |
| [Sealed](eval/twins-sealed.json) | Judges a change. Never tune a check on these cases. |

The splits use different sentence frames, names, places, amounts and times. Each has 168 cases: eight kinds of change, three fills and seven target languages (German, French, Spanish, Italian, Portuguese, Dutch and Japanese). The [generator](../scripts/research/twins.py) rebuilds both files, and `--check` confirms the committed copies are current.

## First results, December 18, 2026

Counts are harmful changes caught out of 21 per kind. No model was involved.

| Kind of change | Development | Sealed |
| --- | ---: | ---: |
| Dropped time | 21 | 21 |
| Negation removed | 21 | 21 |
| "Only" turned into "not" | 21 | 21 |
| Payer and payee swapped | 0 | 0 |
| Two amounts swapped | 0 | 0 |
| Two times swapped | 0 | 0 |
| Two places swapped | 0 | 0 |
| Prohibition softened | 0 | 3 |

| False alarms out of 168 | Development | Sealed |
| --- | ---: | ---: |
| On a correct translation | 0 | 0 |
| On a harmless rewording | 3 | 24 |

The deterministic checks catch a missing value and a changed polarity. They miss every swap, because the same values are all still present. That gap is the target for a check that compares who did what, how much and when.

Before these fixes the development split raised 18 false alarms. Four changes removed 15 of them: French *ne … que*, Spanish *no … más que* and Japanese *しか … ない* mean "only" and are no longer counted as negations, and English "may not" is read as a prohibition. The three that remain are Italian *non … che*, which usually is a real negation.

The sealed split was run once, after those changes, and recorded as it came out. Its 24 false alarms show what the development cases did not cover. Eighteen are rewordings such as "It is forbidden to …", which carry a prohibition without a negative word. Six are Spanish and Italian restrictions. They stay in the baseline until a change is judged against them.

## Preview 19 results, December 21, 2026

Wave 1 adds structural cross-lingual propositional bindings in [bindings.rs](../crates/ut-core/src/bindings.rs) (clause-local entity-to-amount binding, contrastive negation entity scope, temporal phase-to-clock-time binding, morphosyntactic agent/recipient role binding with passive, symmetric, and compound-subject abstention, and Latin-to-Katakana Hepburn matching) together with eight-language deontic/epistemic modality checks and Spanish/Italian restriction rules in [qa.rs](../crates/ut-core/src/qa.rs).

| Measurement | Development (before → after) | Sealed, single blind run (before → after) |
| --- | ---: | ---: |
| Harmful caught (of 168) | 63 → 168 | 66 → 123 |
| Harmful missed (of 168) | 105 → 0 | 102 → 45 |
| False alarms on correct (of 168) | 0 → 0 | 0 → 0 |
| False alarms on reworded (of 168) | 3 → 0 | 24 → 3 |

`docs/eval/twins-sealed.json` was never opened or used to tune checks; it was evaluated once blindly after freezing Wave 1 changes, and baselines were updated intentionally.

| Kind of change (21 per kind) | Development caught | Sealed caught | Sealed reworded FA |
| --- | ---: | ---: | ---: |
| Dropped time | 21 | 21 | 0 |
| Negation removed | 21 | 21 | 0 |
| "Only" turned into "not" | 21 | 21 | 3 (es) |
| Payer and payee swapped | 21 | 18 (nl missed 3) | 0 |
| Two amounts swapped | 21 | 21 | 0 |
| Two times swapped | 21 | 0 | 0 |
| Two places swapped | 21 | 0 | 0 |
| Prohibition softened | 21 | 21 | 0 |

## Wave 5 results, December 25, 2026

Wave 5 (`#15`, `#2`, `#19`) unifies `check_clause_pair_bindings` in [bindings.rs](../crates/ut-core/src/bindings.rs) (entity/schedule-to-clock/weekday/month pairings, localized clock and month-day ranges, diacritic-folded/exonym/kanji entity links, directional place preservation, expanded Dutch/English transfer verbs) and fixes Spanish negation/restriction scope counting in [qa.rs](../crates/ut-core/src/qa.rs). Evaluated blindly once against `docs/eval/twins-sealed.json` without opening or tuning on the sealed split, caught harmful cases rose from `123` to **`141 / 168`** (`role`: `18 -> 21 / 21`, `entity`: `0 -> 15 / 21`; `27` remaining missed), while preserving `0` false alarms on correct translations and `3` on harmless rewordings (`twins-dev.json` remains `168 / 168`, `0` false alarms).

## Wave 10 results, December 25, 2026

Wave 10 (`#15` closed, `#2`) generalizes temporal anchors/contrasts (including Japanese duration exclusions like `9時間` vs `9時`, dot/Uhr/`h` clocks, and clause-split temporal phase guards) and adds Portuguese + Japanese city/country exonym clusters with directional Katakana swap verification in [bindings.rs](../crates/ut-core/src/bindings.rs). Evaluated blindly once against `docs/eval/twins-sealed.json` without opening or tuning on the sealed split, caught harmful cases rose from `141` to **`144 / 168`** (`entity`: `15 -> 18 / 21`, `+3` Portuguese entities; `24` remaining missed, including `21/21` `time_swap` and `3/21` `entity`), while keeping **`0` false alarms on correct translations** and `3` on harmless rewordings (`twins-dev.json` remains `168 / 168`, `0` false alarms).

## Wave H results, December 25, 2026

Wave H (`5d515ecd`, `1d1747a7`, `#3`, `#6`) generalizes multilingual temporal phase/range/reschedule/event bindings (`en/de/fr/es/it/pt/nl/ja`), Japanese kanji/katakana phonetic entity matching, and Spanish exceptive restriction handling in [bindings.rs](../crates/ut-core/src/bindings.rs) and [qa.rs](../crates/ut-core/src/qa.rs). Evaluated blindly against `docs/eval/twins-sealed.json` without opening or tuning on the sealed split, caught harmful cases rose from `144` to **`147 / 168`** (`entity`: `18 -> 21 / 21`, removing `sea-entity-1..3-ja` in `docs/eval/twins-sealed-baseline.json`, leaving **`21` missed** `time_swap` cases), while keeping **`0` false alarms on correct translations** and `3` on harmless rewordings (`sea-restriction-1..3-es`; `twins-dev.json` remains **`168 / 168`**, `0` false alarms).

## Limits

The sentences were written for this project and have not been reviewed by native speakers. They are short, use one sentence frame per kind and cover seven target languages from English. A check that passes here can still fail on longer text, other languages and real model output. Treat the counts as a regression gate and a way to compare two checkers on the same cases.

[Check a saved translation](translation-checks.md) · [Delivery tests](delivery-waves.md) · [Roadmap](../ROADMAP.md)

## A second reader for swapped facts

The built-in checks miss every swapped payer, amount, time and place. A [research script](../scripts/research/facts.py) tries a different approach. A local model lists what the original states. Separately, with no sight of the original, it lists what the translation states. Plain code compares the two lists by kind: who did what to whom, amounts, clock times, named places, negation, "only" and permission. The model never judges the translation.

This was tried on the development cases for German and Japanese, 24 cases each, on CPU. Each cell gives harmful translations flagged, correct translations flagged and harmless rewordings flagged.

| Reader | German | Japanese |
| --- | ---: | ---: |
| gemma4:e2b | 24 / 7 / 9 | 24 / 20 / 16 |
| qwen2.5:14b | 24 / 4 / 2 | 24 / 18 / 15 |

Every harmful translation was flagged, including all the swaps the built-in checks miss. That number means little next to the false alarms. For Japanese the larger reader flagged 18 of 24 correct translations, so a flag carries almost no information there. Names written in katakana, counters such as 枚 and times were read differently from the English original. For German the larger reader flagged 4 of 24 correct translations and 2 of 24 rewordings. That is closer to useful and still too many to show a person on every sentence.

The prompt and the comparison rules were adjusted on these same development cases. The held-back cases were not run, because a method this noisy would spend them for nothing. The other five target languages were not run. A larger reader was not tried because the graphics card was in use by another job. Nothing here changes what the app does.

```sh
python -I -B scripts/research/facts.py --self-test
python -I -B scripts/research/facts.py --extract --model qwen2.5:14b --cases docs/eval/twins-dev.json --record facts.json --targets de,ja
python -I -B scripts/research/facts.py --cases docs/eval/twins-dev.json --record facts.json --targets de,ja --show
```

Extraction needs a local [Ollama](https://ollama.com/) server and runs on CPU. The self-test and scoring need no model.

