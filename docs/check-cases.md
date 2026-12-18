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

## Limits

The sentences were written for this project and have not been reviewed by native speakers. They are short, use one sentence frame per kind and cover seven target languages from English. A check that passes here can still fail on longer text, other languages and real model output. Treat the counts as a regression gate and a way to compare two checkers on the same cases.

[Check a saved translation](translation-checks.md) · [Delivery tests](delivery-waves.md) · [Roadmap](../ROADMAP.md)
