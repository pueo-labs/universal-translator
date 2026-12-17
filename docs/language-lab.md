# Learning from examples, offline

Start with a question the computer can grade. If we teach eight utterances in a language it has never seen, can it interpret a ninth? When should it say it cannot tell? The small grammar below measures both. The companion checks use published words and sign transcriptions to test evidence handling separately.

See [Word patterns](word-patterns.md) for predictions on individual words, aligned source worksheets and the repeatable full suite.

## Run a new experiment

```sh
translator explore lab --seed 2049 --seeds 240 --out-dir lab-2049 --json
```

Use an empty directory and one to 1,000 seeds. The Rust CLI runs on CPU with no model, network or API bill. A seed fixes a language for this version. Change it for fresh tests. The first seed saves paired examples in `lessons.json`, unseen inputs in `questions.json`, a generated sheet in `page.png`, and separate predictions and answers. `scores.json` covers every seed. When testing another solver, give it only lessons and questions or the sheet and the first eight scene labels. Never supply the seed, answers, scores or generator. File separation helps audit this experiment but does not isolate an untrusted solver.

Each scene has an actor, action, object and quantity. The generator shuffles their order, assigns made-up syllables, then draws each form with a second, arbitrary symbol system. Each printed row contains four fixed cells. The reader samples pixels for a shape identity. It has no map from shapes to words. This tests a clean artificial alphabet with known boundaries. It does not measure handwriting, real glyph segmentation or OCR accuracy.

The learner knows the four roles and possible concepts. It considers 24 orders, assumes one form per meaning and chooses contrasts that test positions whose roles remain uncertain. A prediction requires all surviving grammars to read every form and agree. Eight examples vary one property at a time. The other 46 combinations never appear in lessons. Two extra questions contain damaged or unseen material. The conflicting-gloss check assigns two different labels to one example and measures abstention separately.

### Local Windows run, December 17, 2026

Seeds 2049 through 2288 covered all 24 orders. These counts apply to **each** of text and printed input. Both encode the same scenes, so doubling the counts would overstate the sample size.

| Labels requested | Correct held-out scenes | Withheld scenes | Wrong scenes | Withheld controls |
| ---: | ---: | ---: | ---: | ---: |
| 0, 1 or 2 | 0 | 11,040 | 0 | 480 |
| 4 | 960 | 10,080 | 0 | 480 |
| 8 | 11,040 | 0 | 0 | 480 |

In the text trial, taking the first four examples as presented recovered 762. Selecting them by unresolved position recovered 960, a gain of 198 with the same number of labels. Both left most questions unanswered. With contradictory glosses the solver withheld all 11,520 probes. The full eight lessons cover every word in this deliberately small grammar. Natural languages violate its assumptions.

## Check the public CLI against references

From the source or extracted archive, point the optional standard-library Python runner at your executable. Use a fresh output path. Omit `--out` for temporary files. Omit `--interrupt` for the quick test.

```sh
python scripts/test-language-pipeline.py --translator bin/translator --seeds 240 --out trial --interrupt
```

On Windows use `bin\translator.exe`. The runner checks individual meanings, citations, withheld items, cache reuse and invalidation, and compares evidence bytes before and after. Results are in `trial/report.json`. The interruption option stops only the runner's own child after a checkpoint. In the local Windows trial it reused one result and completed the other 511. A fresh run may stop at a different count.

### Classic Maya sign transcriptions

We manually split two short examples into signs from [Mesoweb, Figure 17 C2](https://www.mesoweb.com/palenque/resources/rulers/PalenqueRulers-02.pdf#page=15) and [M11](https://www.mesoweb.com/palenque/resources/rulers/PalenqueRulers-02.pdf#page=62). The first includes `K’UH(UL)` and `AJAW`. The query is `K’UH AJAW KAN`. An exact comparison proposes only *lord* for AJAW. With a separate, explicitly edited example omitting the parenthesized expansion, the comparison also proposes *divine* for K’UH. KAN stays unresolved. Both packets remain available. The edit comes from reading the source, not an inferred general rule. This checks the effect of a transcription choice on a related formula. It does not recover reading order, translate a full inscription or decipher a glyph from a photo.

### Navajo (Diné Bizaad)

Check three isolated nouns against [Ohio State, PDF page 34](https://etd.ohiolink.edu/acprod/odb_etd/ws/send_file/send?accession=osu1092425886&disposition=inline#page=34), the [Navajo picture dictionary](https://www.native-languages.org/navajo_animals.htm) and [How to Name Animals in the Navajo Language](https://elcat.colo.hawaii.edu/lang/6085/samples/4238). The test permutes a list of words. It is a glossary lookup test, not a new sentence.

| Form | Reference | Local Qwen3.6 27B, one bare word | With two cited entries | With three |
| --- | --- | --- | --- | --- |
| dibé | sheep | mountain | sheep | sheep |
| ayání | bison | living | bison | bison |
| gah | rabbit | gah | withheld | rabbit |

Model outputs come from a separate one-off local trial with `translator text dibé --from nv --to en --backend ollama:qwen3.6:27b --json`, repeated for each form. The Index Q4 adapter rejected `nv` before inference. Record this as unsupported. The bare prompts gave little context and the evidence route was supplied answers. Neither the result nor three words establish language proficiency. No model is called by the Python check.

## Resume a folder study

```sh
translator explore new field.json --file evidence.txt
translator explore anchor field.json --document 1 --line 1 --kind glossary --signal ra --meaning blue
translator explore batch field.json --input-dir questions --out-dir findings --recursive --limit 20 --json
translator explore batch field.json --input-dir questions --out-dir findings --recursive --resume --json
```

Use UTF-8 transcriptions, for example `ki ra` on the first evidence line and `ra mi ?` in a separate query. Readings cite one-based document and line numbers. Add more evidence only to the packet. Rerun with `--resume` after each correction. Use `explore undo` to retract an anchor. A change to the packet invalidates old results. Never add test answers to the evidence between runs that you report as independent.

- Use separate roots. Discovery skips linked entries. A run accepts up to 4,096 text files, 128 KiB and 16,384 tokens each, with a 64 MiB total input budget. Work limits bound new completed results. Discovery still checks files. An invalid document does not strand later documents.
- Read the latest completed invocation's `summary.json`. Check `status`, `failed` and `pending`. A partial batch prints its report and exits 4. A planned pause exits successfully. Rerun after a crash before trusting any older summary. A process lock prevents two writers in the same run.
- Each row points to its result. The key covers version, evidence and query content, ignoring a leading UTF-8 byte order mark. Damaged results are recomputed. Copies differing only in whitespace count once toward priorities. Whitespace matching cannot detect related source families. Separate these manually when scoring.
- `next_evidence` puts conflicting readings first, then ranks by distinct text count and frequency. It gives a file, line and token to check. Damaged tokens remain withheld. A repeated form is a reason to investigate, never a vote for a meaning. An export restriction blocks writing a study.
- Keep packets and run folders private. They contain the input text or derivatives. Checksums catch corruption, not malicious rewrites of a checkpoint and its checksum. Use trusted local directories. A fresh folder forces recomputation. No study writes translation memory.

### Ordinary document translation

```sh
translator batch documents --out-dir translated --from en --to de --backend index:q4 --recursive --resume --limit 10 --json
```

Use `--resume` on the first and subsequent invocations. Read `translated/.ut-resume/summary.json` and repeat until pending is zero. Inspect per-file warnings and partial receipts even on successful runs. Failed files yield exit 4 in resume mode or with `--strict`. Reuse requires the recorded local job, matching request settings, and the same source and output hashes. Missing state, edited files and changed options trigger new work. The default resume collision policy keeps a new copy. An interruption between saving the document and recording the checkpoint can also leave a second copy. The backend name does not pin a model file or the state of translation memory. Use a fresh output folder after replacing weights under the same name or when intentionally refreshing translations.

## Research choices and next experiments

| Pattern reviewed | Decision and next test |
| --- | --- |
| [SCAN](https://github.com/brendenlake/SCAN) and [COGS](https://github.com/najoungkim/COGS) | Hold back combinations, score roles independently of word order and change symbols between trials. Next hold out affix combinations and entire construction types. |
| [Machine Translation from One Book](https://github.com/lukemelas/mtob) and [Kanuri follow-up](https://arxiv.org/abs/2508.06665) | Keep reference examples separate from evaluation material. Next compare no resources, glossary, grammar and parallel examples on different topics with whole document families held out. |
| [Grammar-based synthetic data](https://arxiv.org/abs/2607.22376) and [contextual translation](https://arxiv.org/abs/2606.06428) | Synthetic gains vary by language and training setup. Compare equal budgets, evidence ablations and false readings before considering local training. |
| [LingRex](https://github.com/lingpy/lingrex) and the [Kho-Bwa experiment](https://github.com/lingpy/predict-khobwa) | Keep correspondence predictions separate from observed forms. Record predictions before revealing external evidence. |
| [Computational epigraphy survey](https://arxiv.org/abs/2406.06570) and [AlphaOracle](https://arxiv.org/abs/2607.17849) | Separate sign identification, context, restoration and meaning. Next hold out complete, rights-cleared deciphered tablets and nearby copies. Use undeciphered material for abstention and parallel finding. |
| [Nextflow resume](https://www.nextflow.io/docs/latest/cache-and-resume.html) | Check task identity and surviving artifacts before reuse. Test failure by actually stopping a process. |

These are design references. The CLI implements its own small learner, renderer, comparison and checkpoints. No third-party benchmark, model or workflow engine is required.
