# Which evidence changes an answer?

December 17, 2026. These exploratory tests used the released Preview 8 Windows CLI. The [research script](../scripts/research/principal_parts.py) and [translation cases](eval/context-en-de.json) were added to the repository after that release. No paid APIs, model training or new weights were needed. All counts below are observations for these inputs.

## Finnish noun forms

The [earlier noun test](word-patterns.md#independent-noun-forms) gave the learner a dictionary form and asked for the nominative plural. On 512 Finnish nouns it matched 157 references, missed three and withheld 352. Could we get more useful evidence before changing the learner?

[Research on inflectional paradigms](https://malouf.sdsu.edu/pubs/AckermanBlevinsMalouf2009.pdf) asks how much one form of a word can tell us about another. A set of particularly predictive forms is called the [principal parts](https://morphologicaltypology.as.uky.edu/glossary). For example, *tapa* has genitive singular *tavan* and nominative plural *tavat*. The last two share a stem that the dictionary form conceals. See [Finnish consonant gradation](https://www.jkorpela.fi/finnish/Consonant_gradation.html) and [plural marking](https://jkorpela.fi/finnish/Plural_of_nouns.html).

We changed the **information available**. A supplied genitive requires a known word identity and a second, correctly labeled example for that word. Predicting the plural given this extra information is an easier task. We also changed the training pairs to demonstrate the relevant relationship. The extra form is available in a structured table. Finding and recognizing it in a recording or inscription is an open problem.

### Control the input

Each row totals 1,536 test nouns across three nonoverlapping samples. Each sample has eight blocks of 192 teaching pairs and 64 other nouns. The first sample doubles as development data and should never be counted as independent confirmation. [Inspect the recorded scores and executable hash](eval/fin-principal-parts.json).

| Evidence or strategy | Matched | Different | Withheld |
| --- | ---: | ---: | ---: |
| Dictionary form, adaptive learner | 479 | 17 | 1,040 |
| Always append the most common simple addition in the training pairs | 726 | 810 | 0 |
| Predict the genitive from the dictionary form, then predict the plural | 479 | 17 | 1,040 |
| Supply an observed genitive for half the nouns, in file order | 1,010 | 7 | 519 |
| Same allowance, unanswered nouns first | 1,247 | 17 | 272 |
| Supply each noun's observed genitive | 1,535 | 1 | 0 |
| Rotate the observed genitives by one noun in each block | 0 | 1,536 | 0 |

**Guessing the missing evidence produced no gain in the counts.** The rotation is even more instructive. Every result looked supported enough to return. Every one was paired with the wrong noun. The learner needs to know which occurrence the evidence belongs to.

The two limited policies both use 32 extra observations per block. They start with the ordinary answer and replace it when the second pass makes a prediction. Prioritizing unanswered items recovered 237 more matches but left ten more mistakes. The first policy sometimes revisited an existing error. For a high-consequence detail, consider checking existing answers as well as filling blanks. The comparison excludes the cost of building the teaching tables.

### Choose a form before testing

We first tried the genitive based on Finnish grammar. We subsequently compared all 13 singular columns meeting a minimum development coverage of 1,536 of 2,048 nouns. Within each block only the 192 teaching pairs go to the learner. A separate scorer ranks columns by matches, then fewer disagreements, then the SHA-256 digest of a fixed prefix and column label. The genitive, translative and allative each matched all 512 development references. The tie-break chose the genitive. This does not establish a unique best form.

| Starting offset in the frozen ordering | Role | Dictionary form, match / error / withheld | Observed genitive, match / error / withheld |
| ---: | --- | ---: | ---: |
| 0 | Original test, reused for selection | 157 / 3 / 352 | 512 / 0 / 0 |
| 8,192 | Additional diagnostic before selection | 160 / 7 / 345 | 511 / 1 / 0 |
| 16,384 | Separate confirmation after selection | 162 / 7 / 343 | 512 / 0 / 0 |

We repeated the entire noun experiment in a Linux network namespace under WSL using a local release build of the Preview 8 CLI. All 13 development scores, the selected form, confirmation and three sets of controls matched Windows. These are platform checks on the same data. They contribute no additional test nouns.

In the second sample the learner changed *pitkänpiimän* to *pitkänpiimät*. The table gives *pitkätpiimät*. The difference is inside the compound. [Double inflection in Finnish](https://uusikielemme.fi/finnish-grammar/finnish-cases/interesting-inflection/mustamakkara-uusi-seelanti-finnish-double-inflection) suggests a test. Compare whole families of compounds in which one or both parts change. Check other sources for accepted variants. A mismatch with a table is a reason to investigate.

The inputs came from [UniMorph Finnish, pinned revision](https://github.com/unimorph/fin/tree/fe0a2707244ed2ce2fe5d92a4a57c92271b32e1f), [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/). We retained unambiguous lowercase alphabetic pairs under the [original split rules](../scripts/research/heldout.py). The experiment uses the same source for all samples. Related compounds may share stems across splits. The tags, boundaries, identities and available forms are supplied. No semantic interpretation, independent speaker judgment or decipherment follows from these scores.

### Reproduce the experiment

Use a supported Python 3 installation and a trusted local CLI. The tests here used Python 3.15 on Windows and the existing Python 3.8 under WSL. From a current checkout, change the executable path to the extracted preview's `bin/translator` if desired. Add `.exe` for Windows. The first command needs no data. For the second, place the original unmodified `fin.1` and `fin.2` from the pinned source in a directory called `unimorph`. The script checks both hashes and writes a JSON report to standard output. No corpus is packaged.

```sh
python -I -B scripts/research/principal_parts.py --translator target/release/translator --self-test
python -I -B scripts/research/principal_parts.py --translator target/release/translator --corpus unimorph
```

The generated check tests form choice, unseen words, missing data, training overlap, repeated queries and a deliberately wrong alignment. The real-data report records the executable digest, column scores and each block group's results. Repeated or colliding queries remain in the denominator as withheld. The learner receives no reference field. Reuse these samples for regression. For a new claim, freeze fresh families before fitting anything.

## Translation in context

We ran [eleven original English to German cases](eval/context-en-de.json) on three local routes, each passage in a separate Preview 8 CLI request on Windows with an RTX 4090 and llama.cpp b13171. The file contains review questions, exact outputs and warning counts. Several phrasings can pass. This exploratory set includes follow-ups written after seeing an error in the first Index Q4 run. Treat it as a regression set. It is too small and selected to rank models.

### One scene, two different failures

The intended scene is a bird belonging to a woman. In isolation, *I saw her duck* could also describe seeing her lower her head. The pond alone leaves both possibilities open. The sentence about swimming provides the stronger clue.

| Input | Index 9B Q4 | Index 9B Q6 | Hy-MT3 7B Q4 |
| --- | --- | --- | --- |
| We were at the pond. I saw her duck. It was swimming next to a goose. | A person ducked. The next subject was *es*, with no clear referent. | A person ducked. *Sie schwamm* suggests the person swam. | *Ihr Entchen* gives the bird a clear role but adds a diminutive. |
| We were at the pond. I saw her duck swimming next to a goose. | *Ihre Ente* was swimming. | *Ihre Ente* was swimming. | *Wie sie … schwamm* drops the bird. |
| A baseball flew straight at her head. I saw her duck. | Preserved the movement. | Preserved the movement. | Preserved the movement. |

The joined version keeps the scene while changing punctuation, syntax and the distance to the clue. This experiment cannot isolate which change mattered. A second model can suggest a rival interpretation. Voting among these routes would double count closely related versions of Index. A reviewer can instead ask **what was swimming** and check the answer against the passage.

### Hold the facts constant

All three switched between *Sie* and *du* when the requested register changed. They retained Mara, 09:30 and platform 4. In the correction example they retained the initial Thursday, the change to Tuesday and the prohibition on booking a Thursday ticket. This is a check of the facts in text. It says nothing about how a microphone or a listener handles a spoken repair.

**None of the 33 runs returned a warning.** Existing checks cover specific risks. A clean result cannot certify meaning. Compare which character acted, which object a pronoun refers to and what action the reader should take. Test whether the correction survives document export and whether an unrelated passage remains unchanged. [Professional revision and field methods](field-and-translation-methods.md) explain why.

### Replay the passages

With the [local runtime configured](local-models.md), compare the original and the reformulation. Preserve the source when suggesting a rewrite.

```sh
translator text "We were at the pond. I saw her duck. It was swimming next to a goose." --from en --to de --backend index:q4 --json
translator text "We were at the pond. I saw her duck swimming next to a goose." --from en --to de --backend index:q4 --json
```

For the full set in PowerShell, use the locally installed routes you want to test. Each call starts a separate CLI process. The published answers stay outside the prompt. Compare the new output with the review questions before looking at the stored runs.

```powershell
$cases = (Get-Content -Raw -Encoding utf8 docs/eval/context-en-de.json | ConvertFrom-Json).cases
foreach ($route in 'index:q4', 'index:q6', 'hy-mt3:7b') {
    foreach ($item in $cases) {
        $raw = & translator text $item.source --from en --to de --formality $item.formality --backend $route --json
        if ($LASTEXITCODE -ne 0) { throw "Failed $route / $($item.id)" }
        $run = $raw | ConvertFrom-Json
        [pscustomobject]@{ Case = $item.id; Route = $route; Text = $run.translation; Warnings = $run.warnings.Count }
    }
}
```

[Roadmap](../ROADMAP.md) · [Qualification by issue](delivery-waves.md) · [Earlier model comparisons](model-trials.md)
