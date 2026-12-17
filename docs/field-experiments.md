# Which evidence changes an answer?

December 17, 2026. These exploratory tests used the released Preview 8 Windows CLI. The [research script](../scripts/research/principal_parts.py) and [translation cases](eval/context-en-de.json) were added to the repository after that release. No API calls, training or new weights were needed. All counts below are observations for these inputs.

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

In the second sample the learner changed *pitkänpiimän* to *pitkänpiimät*. The table gives *pitkätpiimät*. The difference is inside the compound. [Double inflection in Finnish](https://uusikielemme.fi/finnish-grammar/finnish-cases/interesting-inflection/mustamakkara-uusi-seelanti-finnish-double-inflection) suggests a test. Compare whole families of compounds in which one or both parts change. Check other sources for accepted variants. A mismatch with a table is a reason to investigate.

The inputs came from [UniMorph Finnish, pinned revision](https://github.com/unimorph/fin/tree/fe0a2707244ed2ce2fe5d92a4a57c92271b32e1f), [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/). We retained unambiguous lowercase alphabetic pairs under the [original split rules](../scripts/research/heldout.py). The experiment uses the same source for all samples. Related compounds may share stems across splits. The tags, boundaries, identities and available forms are supplied. No semantic interpretation, independent speaker judgment or decipherment follows from these scores.

### Reproduce the experiment

Use Python 3.10 or later and a trusted local CLI. From a current checkout, change the executable path to the extracted preview's `bin/translator` if desired. Add `.exe` for Windows. The first command needs no data. For the second, place the original unmodified `fin.1` and `fin.2` from the pinned source in a directory called `unimorph`. The script checks both hashes and writes a JSON report to standard output. No corpus is packaged.

```sh
python -I -B scripts/research/principal_parts.py --translator target/release/translator --self-test
python -I -B scripts/research/principal_parts.py --translator target/release/translator --corpus unimorph
```

The generated check tests form choice, unseen words, missing data, training overlap, repeated queries and a deliberately wrong alignment. The real-data report records the executable digest, column scores and each block group's results. Repeated or colliding queries remain in the denominator as withheld. The learner receives no reference field. Reuse these samples for regression. For a new claim, freeze fresh families before fitting anything.

## Translation in context

We ran [eleven original cases](eval/context-en-de.json) one at a time using local Index Translate 9B Q4 on Windows with an RTX 4090 and llama.cpp b13171. Each passage was one request. The file contains observations and review questions. Several phrasings can pass. This small set includes follow-ups written after seeing a failure.

| What changed | What happened |
| --- | --- |
| *I saw her duck* in isolation | The model chose an action. Both interpretations are plausible. |
| A baseball flew toward her | It preserved the movement. |
| At a pond, the next sentence said *It was swimming next to a goose* | The translation still described a person ducking. The following pronoun had no clear referent. No warning appeared. |
| The same scene expressed as *I saw her duck swimming next to a goose* | The translation gave the bird the right role. |
| Formal and informal instructions for the same train message | The address changed appropriately between *Sie* and *du*. Mara, 09:30 and platform 4 survived both runs. |
| A speaker replaced Thursday with Tuesday and prohibited a Thursday booking | The corrected day and prohibition survived in text. Audio needs its own test. |

With the [local runtime configured](local-models.md), compare the original and the reformulation. Keep the input intact when proposing a rewrite to a user.

```sh
translator text "We were at the pond. I saw her duck. It was swimming next to a goose." --from en --to de --backend index:q4 --json
translator text "We were at the pond. I saw her duck swimming next to a goose." --from en --to de --backend index:q4 --json
```

The model had the later sentence in the same request. Merely increasing the window misses the point. Test whether changing a contextual clue changes the right passage, whether references remain coherent across a page or slide boundary, and whether unrelated content stays put. Compare fixed wording, a revised draft and a withheld decision. Have a separate evaluator identify the actor and referent before revealing the expected interpretation. [How linguists and translators work](field-and-translation-methods.md) explains the rationale.

[Roadmap](../ROADMAP.md) · [Qualification by issue](delivery-waves.md) · [Earlier model comparisons](model-trials.md)
