# Which question should come next?

First Contact learns an unfamiliar system from paired observations. Here the solver sees a two-token signal and a demonstration, such as someone giving a key. Can it interpret another pair and produce the signal for a request no one demonstrated? Try **Discover**, **First Contact**, **Synthetic test** or run the CLI below.

## What changed

Preview 13 ranked all questions first. When its top question belonged to the held-out test set, it fell back to the first unused training pair. That pair could convey little new information. Preview 14 excludes reserved pairs **before** ranking. The score favors uncertain meanings, new vocabulary and contrasts that might distinguish word orders. It is a heuristic. The legacy JSON field `expected_information_gain` and policy name `active_boed_eig` are retained for compatibility. The number is a priority, without units of bits or nats.

There was a second confound. Random sampling can repeat a question. A new comparison samples without replacement until the training pool runs out. The four strategies now have the same number of turns. Read means interpreting a signal. Write means producing a signal for an action and object.

| Strategy | How it uses examples |
| --- | --- |
| Look up seen pairs | Memorize complete pairs and decline unseen combinations. |
| Random questions | Draw training examples with replacement. Infer the meanings of the parts and their order. |
| Random without repeats | Draw from the remaining training pairs until all 18 have been used, then refill the pool. Use the same inference method. |
| Choose informative questions | Rank only unused training pairs. After all 18 have been used, cycle through training pairs. |

## Test the budget

The following are deterministic Windows trials of the Preview 14 candidate with 128 generated languages at each budget. Each language has four actions, six objects, two possible word orders and a permuted vocabulary. Six of 24 pairs are held out. Each cell counts **read / write** successes out of 768 in each direction. A withheld answer counts as a miss. Lookup had zero correct on these novel pairs.

| Examples | Random questions | Random without repeats | Informative questions |
| ---: | ---: | ---: | ---: |
| 1 | 0 / 0 | 0 / 0 | 0 / 0 |
| 2 | 0 / 0 | 0 / 0 | 0 / 0 |
| 3 | 0 / 79 | 0 / 85 | 0 / 128 |
| 4 | 0 / 203 | 0 / 255 | 0 / 256 |
| 5 | 10 / 315 | 5 / 357 | 640 / 640 |
| 6 | 50 / 390 | 133 / 453 | 768 / 768 |
| 7 | 130 / 449 | 300 / 534 | 768 / 768 |
| 8 | 238 / 504 | 482 / 607 | 768 / 768 |
| 9 | 330 / 539 | 575 / 653 | 768 / 768 |
| 10 | 423 / 584 | 677 / 699 | 768 / 768 |
| 11 | 476 / 607 | 706 / 725 | 768 / 768 |
| 12 | 544 / 638 | 740 / 743 | 768 / 768 |

At five examples the earlier active strategy read **0** and wrote **384** correctly. The revised strategy got 640 in both directions. At six, both versions got all 768. No policy made a confident error in this run. Lookup gave no answers at all. A low error rate is meaningless without the count of unanswered questions.

**What this cannot show.** The same six pairs are held out for every seed. The action and object inventory is known, the signal is always segmented into two tokens and the demonstrations are clean. Different seeds mostly rename tokens and change order. The six test pairs share evidence. There are far fewer independent sources of uncertainty than the number of predictions suggests. Do not infer a six-example threshold for a real language.

The correction check is a separate experiment after scoring. It now runs for every method and seed. Earlier versions only tested the active method on the first seed, and injected an already rejected record. The revised test starts a new session, supplies six fixed demonstrations, introduces a wrong accepted observation, replaces it and checks both the supersession link and the corrected reading. These demonstrations never enter the budget trial.

## Repeat locally

No model or network is required. Use PowerShell from the extracted Windows archive. On Unix substitute `./bin/translator`.

```powershell
foreach ($turns in 1..12) {
    $card = ./bin/translator.exe first-contact benchmark --seeds 128 --budget $turns --json | ConvertFrom-Json
    if ($LASTEXITCODE -or $card.interaction_budget -ne $turns) { throw 'Benchmark failed' }
    foreach ($method in $card.policies) {
        [pscustomobject]@{
            Examples = $turns
            Method = $method.policy
            Read = [math]::Round(768 * $method.inbound_heldout_accuracy)
            Write = [math]::Round(768 * $method.outbound_heldout_accuracy)
            Corrected = $method.correction_recovery_ok
        }
    }
}
```

For the next test, vary the six reserved pairs and the order of the vocabulary list. Hide one concept, introduce synonymy and a mistaken demonstration, and measure the effect of a correction on unrelated predictions. Compare [how field linguists choose contrasts](reading-unknown-scripts.md#choosing-the-next-observation), [the generated text and image tests](language-lab.md) and [the limits of First Contact](first-contact.md).

## Rotated held-out splits, K-fold, and negative controls

The fixed-split benchmark above keeps its legacy JSON output unchanged for compatibility. To remove the fixed-split and fixed-inventory confounds, run `first-contact heldout-bench`, which deterministically permutes the action/object inventory order per seed, samples teachable six-pair held-out splits, runs complete disjoint K-fold cross-validation across all 24 pairs, tests variable opaque inventory shapes (`3x5`, `4x6`, `5x7`), measures grounded correction isolation on affected vs. unrelated held-out predictions, and verifies six planted negative controls.

```sh
translator first-contact heldout-bench --seeds 256 --budget 6 --folds 4 --json
translator first-contact heldout-bench --seeds 256 --budget 8 --folds 4 --json
```

Deterministic offline results on 256 rotated seeds (`256` distinct six-pair splits, `255` distinct ontology orderings, `0` confident errors across all policies):

| Budget | Lookup (read / write) | Random (read / write) | Random without repeats (read / write) | Informative questions (read / write) | Active all-12 sessions |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 6 | 0 / 0 | 129 / 582 | 200 / 766 | 1,490 / 1,490 | 236 / 256 |
| 8 | 0 / 0 | 386 / 812 | 829 / 1,046 | 1,536 / 1,536 | 256 / 256 |

- **Complete 4-fold cross-validation** (32 languages, all 24 unique pairs covered with zero train/test overlap): at budget 6, active questioning reached `99.2%` read / `99.2%` write vs. `18.8%` / `62.0%` for random without repeats (`0` wrong confident answers); at budget 8, active reached `100.0%` / `100.0%` vs. `68.6%` / `82.6%`.
- **Variable opaque inventories** (`act_00..`, `obj_00..` with permuted orders and rotated splits): `3x5` (budget 6) `100.0% / 100.0%` vs. `30.2% / 58.3%`; `4x6` (budget 6) `96.5% / 96.5%` vs. `23.6% / 48.6%`; `5x7` (budget 9) `100.0% / 100.0%` vs. `35.9% / 66.7%` (`0` wrong confident answers).
- **Grounded correction isolation** (32 rotated seeds): substituting another object's token in a demonstration produced `17` pre-correction wrong answers; superseding that single event restored `158/158` affected held-out predictions, preserved `226/226` unrelated held-out predictions without collateral drift (`0` post-correction errors), selectively retired only the superseded event's commitment, and matched identically after JSON save and reopen.
- **Planted negative controls**: completely withholding one object (`0/128` confident guesses) or one action (`0/96` confident guesses) produced 100% abstention; an un-superseded planted corruption triggered measurable errors under `ExactBoedAdapter` (`5`) while `RobustSession` (`max_faults=1`) emitted `0` wrong confident answers; contradictory shuffled signals emitted `0/12` wrong confident answers; `validate_split` rejected train/test leakage, duplicates, unteachable splits, and unknown concepts; and partner A observations never leaked into an ungrounded partner B session.

These remain synthetic offline trials with known token boundaries and a closed demonstration world. Establishing a real shared exchange still requires consenting human partner trials under [issue #3](https://github.com/pueo-labs/universal-translator/issues/3).
