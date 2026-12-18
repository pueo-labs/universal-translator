# Check a saved translation without rerunning a model

An announcement sends people to platform 4 instead of 7. The train leaves at 09:30. Passengers must wait until 09:15 to board. A translation that loses one of the times needs a correction. Preserving the times is only one part of the job.

## Try one pair

Put one passage in each of two plain UTF-8 files. Use the actual source language, even if the translation was produced with automatic detection. Each file can be up to 64 KiB. A UTF-8 byte order mark is optional.

```sh
translator review check original.txt translation.txt --from en --to ko --json
```

The command reads the pair without using a model, creating a translation job or editing either file. It checks the entire passage as one segment. The JSON report contains a schema version, a `blocking` flag and a list of warning codes and severities. It omits the passages and warning details. The plain-text version can include details from the input.

A successful exit means the checks ran. In a batch, inspect the warnings even when `blocking` is false. Keep the original, draft and revision together. Check which action, person or object each value belongs to. Swapping two values can leave the same set of numbers. The [paired cases](check-cases.md) count how often that happens. This file check has no alignment, formatting, glossary or document context.

## What failed on a real model

The [45 test cases](eval/train-qa.json) include every non-English desktop choice, including regional and script variants. Each uses the same English announcement.

> The train leaves at 09:30 from platform 4, not platform 7. Please do not board before 09:15.

A local Windows build of the [Preview 11 candidate](https://github.com/pueo-labs/universal-translator/commit/5c30f782064b5235e86dfb180d493fcd661aa467) ran Index 9B Q4_K_M on an RTX 4090. We used explicit language tags and no glossary. For each output, a second CLI process translated it back into English with the same model. All 90 calls completed. The saved translations are examples of model behavior, **not reference translations**. The second pass shares the first model's blind spots.

- **Korean** lost the 09:30 departure. The boarding time was still there. The old checker raised a polarity warning but no number warning. It had ignored colon times separated by spaces. The same checker split those times into unrelated numbers in Chinese.
- **Portuguese** and **Portuguese (Brazil)** preserved both times and both platform numbers. Both rendered platform as *vagão*. The English returns said *carriage* or *car*. A number checker cannot catch that.
- **Czech** returned *station* in place of *platform*. This is another reason to inspect the exact object under discussion.

## Localized clocks and protected details

A separate local Windows replay compared Preview 12 with a Preview 13 build on 12 Korean outputs. The number checker flagged 10 of 12 before the change and zero after recognizing Korean clock forms. Removing, changing or duplicating the source time raised a warning in all 36 altered pairs. The original 45-language replay still catches the lost Korean departure. French `09h15` and `09:15` can describe the same time. Neither spelling says whether a passenger should board **at** that time or **before** it.

The checks also distinguish Korean dollar and euro expressions with grammatical endings. Mailbox names retain case while domain comparisons allow case changes, following [RFC 5321 section 2.3.11](https://www.rfc-editor.org/rfc/rfc5321#section-2.3.11). A changed destination in a URL with an uppercase scheme can now trigger a warning. These are conservative text comparisons. Verify unfamiliar formats against the original.

Ordinary plain text translations now report warnings against individual lines. A blocking error keeps the source segment and marks the result partial. The [comparison runner](local-comparison.md) can retry through a second local model while retaining both results.

## Repeat all 45 cases

From an unpacked archive, use Python 3 and the [included script](../scripts/research/train_qa.py). It uses temporary text files, standard library modules and the local CLI. From a source checkout add `--translator ./target/release/translator` or the path to your built executable.

```sh
python -I -B scripts/research/train_qa.py
```

| Check on saved outputs | Previous number warnings | Preview 12 number warnings |
| --- | ---: | ---: |
| Korean output missing 09:30 | 0 of 1 | 1 of 1 |
| Other outputs retaining all numeric values | 15 of 44 | 0 of 44 |
| Change the English departure to 09:31 and keep each output fixed | Not measured | 45 of 45 |

The last row includes 44 new disagreements and the preexisting Korean omission. These are regression cases used during development. They cannot estimate accuracy on new sentences.

The checker keeps colon times together, handles several decimal digit systems and reads dotted times after specific clock words. It also recognizes selected number endings and more negative expressions. A decimal point on its own does not imply a clock. Spelled-out values, time zones, AM or PM changes, local idioms, and the scope of a negation still need review. A marker in one clause can hide a missing negative in another.

## Try a correction

For a second Brazilian Portuguese attempt, save the following project glossary as `rail.csv`.

```csv
source,target,forbidden,dnt,domain
platform,plataforma,,false,rail
```

With [Index installed](local-models.md), run the same sentence again.

```sh
translator text "The train leaves at 09:30 from platform 4, not platform 7. Please do not board before 09:15." --from en --to pt-BR --backend index:q4 --glossary rail.csv --json
```

The local Preview 12 run returned *da plataforma 4, e não da plataforma 7*. A Czech glossary using *nástupiště* produced that term for both platforms. In Korean, adding *승강장* for platform also yielded both times. The original Korean draft already had that noun. A different prompt can change unrelated details, so recheck the whole passage after each revision. These attempts do not establish that glossaries recover omitted times in general.
