# Test a word pattern against new evidence

Open **Menu → Discover → Word patterns → Try Swahili plurals**. You can change every field and use the same study in the CLI. No model is needed.

1. Two pairs suggest replacing initial *m* with *wa*. The rule gets *mtu → watu* and *mkulima → wakulima* right. It predicts *wawalimu* where the reference says *walimu*. [See the first attempt](screenshots/word-patterns-first.png).
2. **Add a counterexample** puts *mwalimu → walimu* into the evidence. The single rule fails and the app withholds the three remaining answers. Training words are excluded from the score.
3. **Add another pair** supplies *mwanafunzi → wanafunzi*. Now two examples support each group. Multiple changes fit the words starting with *mw*, but they agree on *mwananchi → wananchi*. **Undo** returns to the earlier study.

![The native Windows app shows the four pairs, three predictions, excluded example and source lines](screenshots/word-patterns.png)

These are selected examples of [Swahili noun classes 1 and 2](https://www.settemilalingue.com/en/languages/sw/grammar/noun-class-1-2-m-wa-people). See also the [University of Kansas examples](https://kiswahili.ku.edu/sites/kiswahili/files/documents/lessons/Lesson_09.pdf#page=3) and [compound nouns](https://elon.io/grammar/swahili/nouns/compound-nouns). The split is a hypothesis about spelling. It cannot identify the class of an arbitrary noun or tell us what a word means. The answer pairs are visible for this walkthrough. Use fresh words to measure performance.

## Try your own pairs

Enter an original and changed form per line under **Examples**, separated by whitespace. Enter one form per line under **Words to predict**. Optional **Answer pairs** follow the same format as examples. Press **Predict**. Editing clears stale results. **Save copy** writes all three fields in plain UTF-8 JSON. Keep this file private if the examples are sensitive. Use text editor undo for typing and the study **Undo** for the last eight changes of study or example step.

```sh
translator explore patterns --example 0
translator explore patterns --example 1
translator explore patterns --example 2 --save revised.json
translator explore patterns --study revised.json --json
translator explore patterns --examples pairs.txt --queries test.txt --answers answers.txt --json
```

JSON results record evidence and query hashes, alternative rules, unique test forms, supporting lines and each decision. The learner fits only the examples and fixes its predictions before checking answers. The score includes only distinct, readable test inputs with a reference outside training. For independent scoring, leave answers out of the process entirely. The [cross-check](../scripts/research/claim_checks.py) does that.

The learner looks for changes of up to six grapheme clusters at one end of a word with a nonempty unchanged stem. It needs two distinct examples. If no shared change fits, it can split by the first or last one or two clusters, with two distinct pairs on each side. A prediction requires agreement across all surviving candidates. Exact copies cannot vote twice. Competing outputs for one input block predictions. A question mark, replacement character, open square or ellipsis marks damage. This will be too conservative for scripts that use those signs normally.

Each field accepts up to 256 entries, 256 KiB in total and 64 grapheme clusters or 512 bytes per form. Files are capped at 1 MiB. Matching preserves spelling, case and combining marks. Internal vowel changes, multiple simultaneous changes and discovery of word boundaries remain open.

## Compare entire documents

Keep a whole document family out of training. In **Discover → Explore text**, add a transcription, choose its document number and use **Worksheet**. Only use sources you can copy. The worksheet includes original text. Only intact forms receive entries. A repeated word has one entry per line.

```sh
translator explore new evidence.json --file notes.txt
translator explore worksheet evidence.json --document 1 --out sheet.json
# Edit kind and meaning on the lines you can justify.
translator explore import evidence.json --file sheet.json
translator explore batch evidence.json --input-dir withheld --out-dir results --json
```

Edit only `kind` and `meaning`. Leave unknown meanings blank. Use `parallel` for a matched token, `name` or `glossary` for a cited reading and `grammar` for a structural observation. Grammar notes cannot assign meanings. **Import** verifies the digest, source lines and signals before applying changes. Reimporting the same sheet skips active duplicates. Competing readings remain visible until retracted. Undo works on one citation at a time. A restricted packet refuses worksheet export.

The [document test](../scripts/research/documents.py) freezes three invented source documents and examines three different queries with 16 token occurrences. It verifies every source and query position. It rejects a modified worksheet, ignores a renamed copy with different spacing and leaves training unchanged during each batch. The design separates resources as in [MTOB](https://github.com/lukemelas/mtob) and the [follow-up resource study](https://proceedings.iclr.cc/paper_files/paper/2025/hash/20f44da80080d76bbc35bca0027f14e6-Abstract-Conference.html).

| Evidence supplied | Correct | Withheld | Wrong |
| --- | ---: | ---: | ---: |
| Transcriptions alone | 0 | 16 | 0 |
| Glossary and grammar notes | 5 | 11 | 0 |
| Matched parallel examples added | 9 | 7 | 0 |
| Misleading example also added | 7 | 9 | 0 |
| False example retracted | 9 | 7 | 0 |

The misleading example conflicts with an existing reading for a harbor. Both occurrences are withdrawn. Every unrelated result stays identical. An unfamiliar affix, a grammatical particle and damaged signs remain unresolved. This is exact token transfer. The separate word learner cannot silently give an unknown form a meaning.

## Repeat a complete local run

From the root of an extracted preview with Python installed, use a writable history location. A source checkout needs `--translator PATH` pointing to the built CLI. The suite uses only the standard library.

```sh
python -I -B scripts/research/repeat.py --count 24 --history language-runs
python -I -B scripts/research/repeat.py --seed 828080 --count 1000 --interrupt --history language-runs
```

The optional interrupt check terminates only a disposable child batch and verifies recovery. Each run creates a directory with logs, scores, binary hash, seeds, studies and a final `run.json`. Open `summary.html` in that directory to compare the tests, inspect evidence or see where a run stopped. The page needs no scripts or internet connection. A failed run records the phase. Rerun the printed seed and count to reproduce it. Open `patterns/sample-study.json` from the desktop. The fixed 48-seed comparison checks for a decline at four examples relative to the last successful run in this history. Random seeds exercise new cases.

On December 17, 2026, Windows and network-isolated Linux under WSL returned the same results for 1,000 trials starting at 828080. The native learner matched 128,000 independently generated forms and declined 2,000 damaged inputs. The [composition experiment](language-lab.md) recovered 4,000 of 46,000 new scenes with four selected labels versus 3,140 with the fixed selection. At eight labels it recovered 46,000 per medium and declined all 2,000 controls. Those are two encodings of the same questions. The fixed checks also cover Maya, Navajo and [Linear B](research-families.md#linear-b-transfer-check). See [research families](research-families.md) to test a proposal separately, including local model failures.
