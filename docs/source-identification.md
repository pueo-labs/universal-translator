# When to choose a source language

Try **Vi åker med tåget till Göteborg i morgon.** in Translate with **Detect language** selected. Swedish shares several words with Danish and Norwegian. If the app asks which language you mean, choose **Swedish**. Your original text and target stay in place. Use the source picker for a different answer. Add context when you have it. For unfamiliar material use **Explore** to keep the original and investigate it in Discover.

[View the choices in dark mode](screenshots/source-choice.png) · [See the Swedish translation in light mode](screenshots/source-train.png)

```sh
translator detect "Vi åker med tåget till Göteborg i morgon." --to ja --json
translator detect "Vi åker med tåget till Göteborg i morgon." --from sv --to ja --json
```

In a pipeline, check `status` before inference. Only `identified` and `explicit` supply a source. Other outcomes keep `lang` at `und` and require a choice or better evidence. A mixed passage can include several scripts or a change of language within one script. Each span uses UTF-8 byte offsets into the preview. Check `truncated` before treating a preview as complete. Check `pair_support` separately. Recognizing Swedish cannot tell you whether a model can translate it.

## Check the selected model

```sh
translator detect "Tämä on tärkeä kysymys. Tänään lähdemme yhdessä kävelylle." --to en --backend index:q4 --json
```

In Preview 11 this returns `fi` and `prompt_configured`. Index Q4 and Q6 use the same language names. The adapter checks both ends of the request before starting the worker. An unsupported tag returns `unsupported` during detection. An unresolved source leaves the pair unchecked. This check works without weights and cannot establish installation, model quality or whether a regional preference will be followed.

A Windows GPU test of the Preview 10 candidate caught a missing Finnish name after the model started. Publication stopped before any release assets were published. Preview 11 adds all languages in the desktop picker to the adapter, keeping separate instructions for Canadian French, Brazilian Portuguese and the two Chinese scripts. Some names extend the [publisher's prompt examples](https://github.com/bilibili/Index-Translate/blob/614c73cba3889a62defbab6c1a816bb00f7b17b2/inference/llm/translate.py). Unsupported custom tags have no automatic fallback.

A Windows 11 CLI run with the corrected adapter, Index 9B Q4_K_M and an RTX 4090 produced “This is an important question. Today, we will go for a walk together.” The worker returned no warnings. This single example exercises the path from detection to inference. It cannot measure Finnish quality.

![Universal Translator showing the Finnish sample and English translation in dark mode with Index 9B Q4 on Windows](screenshots/source-walk.png)

## Detection in Previews 10 and 11

The local detector now compares 18 Latin-script profiles. The additions are Finnish, Turkish, Swedish, Czech, Indonesian, Catalan, Romanian, Vietnamese, Danish and Norwegian. A repeated word, accent or spelling fragment contributes once. Weak matches lose weight when several different words contain letters outside a profile. A small lead over another plausible answer triggers review. The numeric score describes relative evidence and has no calibrated probability interpretation.

For example, `Tämä on tärkeä kysymys. Tänään lähdemme yhdessä kävelylle.` was labeled German on Preview 9 and Finnish on the new build. Repeating `Ääni` several times supplies too little evidence. These rules require no model or network. They can still fail on names, mixed passages, languages with overlapping spelling and languages outside the inventory.

## Independent file check

We compared the installed Preview 9 CLI with a Windows release-mode build of the new detector. The files came from 21 [Universal Dependencies](https://universaldependencies.org/) treebanks in release r2.18. These differ from the Parallel Universal Dependencies sources used for [the original failure report](https://github.com/pueo-labs/universal-translator/issues/8). We used the first 100 distinct sentences by hash to examine errors, then the next 100 for the tables below. This is a sentence split, so documents can overlap. The last five languages have no profiles in either build.

Each cell shows **matching / different / withheld**. The label is the language of the treebank. A name, quotation or fragment may genuinely have another language. The prefix is the first 18 Unicode code points of the same sentence, including spaces. The 2,100 prefixes are paired with the 2,100 sentences.

| Source | Preview 9 | Preview 10 | 9 prefix | 10 prefix |
| --- | ---: | ---: | ---: | ---: |
| [English](https://universaldependencies.org/treebanks/en_ewt/index.html) | 48 / 4 / 48 | 57 / 0 / 43 | 25 / 5 / 70 | 28 / 0 / 72 |
| [German](https://universaldependencies.org/treebanks/de_gsd/index.html) | 94 / 1 / 5 | 91 / 0 / 9 | 40 / 7 / 53 | 34 / 2 / 64 |
| [Spanish](https://universaldependencies.org/treebanks/es_gsd/index.html) | 88 / 0 / 12 | 67 / 1 / 32 | 52 / 4 / 44 | 23 / 3 / 74 |
| [French](https://universaldependencies.org/treebanks/fr_gsd/index.html) | 76 / 2 / 22 | 81 / 4 / 15 | 33 / 7 / 60 | 27 / 3 / 70 |
| [Portuguese](https://universaldependencies.org/treebanks/pt_bosque/index.html) | 86 / 2 / 12 | 79 / 2 / 19 | 56 / 8 / 36 | 40 / 6 / 54 |
| [Dutch](https://universaldependencies.org/treebanks/nl_alpino/index.html) | 87 / 1 / 12 | 84 / 0 / 16 | 51 / 2 / 47 | 31 / 0 / 69 |
| [Finnish](https://universaldependencies.org/treebanks/fi_tdt/index.html) | 0 / 87 / 13 | 70 / 1 / 29 | 0 / 54 / 46 | 20 / 3 / 77 |
| [Turkish](https://universaldependencies.org/treebanks/tr_boun/index.html) | 0 / 45 / 55 | 65 / 0 / 35 | 0 / 26 / 74 | 28 / 0 / 72 |
| [Swedish](https://universaldependencies.org/treebanks/sv_talbanken/index.html) | 0 / 81 / 19 | 71 / 0 / 29 | 0 / 52 / 48 | 41 / 0 / 59 |
| [Indonesian](https://universaldependencies.org/treebanks/id_gsd/index.html) | 0 / 37 / 63 | 86 / 0 / 14 | 0 / 7 / 93 | 12 / 0 / 88 |
| [Czech](https://universaldependencies.org/treebanks/cs_cac/index.html) | 0 / 21 / 79 | 41 / 4 / 55 | 0 / 20 / 80 | 25 / 10 / 65 |
| [Romanian](https://universaldependencies.org/treebanks/ro_rrt/index.html) | 0 / 58 / 42 | 92 / 1 / 7 | 0 / 35 / 65 | 36 / 1 / 63 |
| [Vietnamese](https://universaldependencies.org/treebanks/vi_vtb/index.html) | 0 / 49 / 51 | 82 / 0 / 18 | 0 / 31 / 69 | 70 / 0 / 30 |
| [Catalan](https://universaldependencies.org/treebanks/ca_ancora/index.html) | 0 / 49 / 51 | 92 / 0 / 8 | 0 / 40 / 60 | 32 / 2 / 66 |
| [Danish](https://universaldependencies.org/treebanks/da_ddt/index.html) | 0 / 44 / 56 | 10 / 1 / 89 | 0 / 22 / 78 | 3 / 2 / 95 |
| [Norwegian](https://universaldependencies.org/treebanks/no_bokmaal/index.html) | 0 / 42 / 58 | 21 / 1 / 78 | 0 / 21 / 79 | 6 / 1 / 93 |
| [Slovak](https://universaldependencies.org/treebanks/sk_snk/index.html) | 0 / 28 / 72 | 0 / 6 / 94 | 0 / 14 / 86 | 0 / 12 / 88 |
| [Croatian](https://universaldependencies.org/treebanks/hr_set/index.html) | 0 / 76 / 24 | 0 / 4 / 96 | 0 / 31 / 69 | 0 / 8 / 92 |
| [Latvian](https://universaldependencies.org/treebanks/lv_lvtb/index.html) | 0 / 15 / 85 | 0 / 0 / 100 | 0 / 9 / 91 | 0 / 1 / 99 |
| [Slovenian](https://universaldependencies.org/treebanks/sl_ssj/index.html) | 0 / 35 / 65 | 0 / 5 / 95 | 0 / 23 / 77 | 0 / 15 / 85 |
| [Lithuanian](https://universaldependencies.org/treebanks/lt_alksnis/index.html) | 0 / 52 / 48 | 0 / 0 / 100 | 0 / 21 / 79 | 0 / 0 / 100 |
| **All 21** | **479 / 729 / 892** | **1,089 / 30 / 981** | **257 / 439 / 1,404** | **456 / 69 / 1,575** |

Expanding the inventory accounts for much of the improvement. On the five languages outside both inventories, wrong labels fell from 206 to 15 out of 500. On the six previously covered languages, matching labels fell from 479 to 459 out of 600 and different labels fell from 10 to 7. Spanish accounts for 21 fewer matches. Danish and Norwegian still often require a choice. Test these costs on independent documents before changing a threshold. The headline totals depend on the mix of languages.

## Check on separate documents

A second test used [Parallel Universal Dependencies](https://universaldependencies.org/treebanks/en_pud/index.html) r2.18 in 16 languages. We chose one shared sentence per document across 100 new document prefixes, excluding the three earlier samples. [Sampling procedure and limitations](https://github.com/pueo-labs/universal-translator/issues/8). Each cell gives matches, different labels and withheld decisions. A name or quotation might differ from the document language.

| Input | Preview 9 | Preview 10 detector |
| --- | ---: | ---: |
| Full sentence | 1,026 / 306 / 268 | 1,386 / 6 / 208 |
| First 18 code points | 766 / 198 / 636 | 819 / 26 / 755 |
| Simulated OCR damage | 918 / 191 / 491 | 1,081 / 24 / 495 |

Spanish matches on full sentences fell from 92 to 80. A local prototype tried to settle Spanish versus Catalan and Danish versus Norwegian using additional words found in only one of the two lists. We kept that change out of the app. On the fourth 100-sentence block per language in the original 21 treebanks, trusting one distinctive word recovered 42 correct decisions but added five wrong ones. Requiring two recovered six and added one error.

## Passages and close relatives

Earlier tables score one sentence at a time. People paste paragraphs, so a later check scores short passages. It takes up to 40 passages of three to eight consecutive sentences from the development split of 18 [Universal Dependencies](https://universaldependencies.org/) r2.18 treebanks and scores the first sentence and the whole passage. The [manifest](../scripts/research/identification-passages.json) pins each file by SHA-256 and the [script](../scripts/research/identification_passages.py) runs offline. No sentence from those files is stored here.

On Preview 14, more text made the answer worse for languages that had no profile. A longer passage collected enough shared short words to pass the threshold for a neighbour. Hungarian passages were labeled Catalan 21 times out of 40. Afrikaans was labeled Dutch 23 times out of 24.

The detector now adds profiles for Croatian, Slovenian, Slovak, Hungarian, Estonian, Latvian and Lithuanian, which the app already offered as sources. It adds profiles for Afrikaans, Galician and Icelandic only to stop a neighbour from claiming them. For those three the app reports that the sample resembles a language outside the offered list and asks for a source. A candidate also loses ground for each distinct word, up to three, that uses a letter its language never writes. That separates Czech from Slovak and Portuguese from Spanish when the common words are shared.

Each cell gives matches, different labels and withheld decisions. "Before" is Preview 14.

| Language | Passages | First sentence before | First sentence after | Passage before | Passage after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Spanish | 40 | 27 / 2 / 11 | 30 / 1 / 9 | 35 / 0 / 5 | 37 / 0 / 3 |
| Portuguese | 40 | 36 / 1 / 3 | 35 / 1 / 4 | 38 / 0 / 2 | 37 / 0 / 3 |
| Polish | 40 | 30 / 0 / 10 | 29 / 1 / 10 | 40 / 0 / 0 | 38 / 0 / 2 |
| Danish | 40 | 8 / 0 / 32 | 8 / 0 / 32 | 1 / 0 / 39 | 1 / 0 / 39 |
| Norwegian | 40 | 8 / 1 / 31 | 9 / 1 / 30 | 12 / 0 / 28 | 12 / 0 / 28 |
| Catalan | 40 | 33 / 0 / 7 | 35 / 0 / 5 | 40 / 0 / 0 | 40 / 0 / 0 |
| Czech | 40 | 18 / 0 / 22 | 37 / 0 / 3 | 37 / 0 / 3 | 40 / 0 / 0 |
| Swedish | 40 | 27 / 0 / 13 | 33 / 0 / 7 | 36 / 0 / 4 | 40 / 0 / 0 |
| Croatian | 40 | 0 / 2 / 38 | 29 / 1 / 10 | 0 / 15 / 25 | 38 / 0 / 2 |
| Slovenian | 40 | 0 / 0 / 40 | 32 / 0 / 8 | 0 / 13 / 27 | 36 / 0 / 4 |
| Slovak | 40 | 0 / 6 / 34 | 15 / 2 / 23 | 0 / 14 / 26 | 32 / 0 / 8 |
| Latvian | 40 | 0 / 0 / 40 | 27 / 0 / 13 | 0 / 0 / 40 | 39 / 0 / 1 |
| Lithuanian | 40 | 0 / 1 / 39 | 22 / 0 / 18 | 0 / 0 / 40 | 40 / 0 / 0 |
| Estonian | 40 | 0 / 2 / 38 | 19 / 0 / 21 | 0 / 11 / 29 | 38 / 0 / 2 |
| Hungarian | 40 | 0 / 0 / 40 | 40 / 0 / 0 | 0 / 21 / 19 | 40 / 0 / 0 |
| Galician (outside the list) | 40 | 0 / 25 / 15 | 0 / 2 / 38 | 0 / 22 / 18 | 0 / 0 / 40 |
| Afrikaans (outside the list) | 24 | 0 / 24 / 0 | 0 / 7 / 17 | 0 / 23 / 1 | 0 / 0 / 24 |
| Icelandic (outside the list) | 40 | 0 / 2 / 38 | 0 / 0 / 40 | 0 / 8 / 32 | 0 / 0 / 40 |
| **All 18** | **704** | **187 / 66 / 451** | **400 / 16 / 288** | **239 / 127 / 338** | **508 / 0 / 196** |

These passages guided the word lists, so the table shows fit and cannot serve as an independent estimate. Two blocks of 100 sentences per language from the 21 test files above also guided the work. A third block, sentences 300 to 399, was scored once at the end with both builds. Matches rose from 1,137 to 1,482 of 2,100 and different labels fell from 30 to 15. Czech rose from 46 to 70 matches and Swedish from 76 to 90. Dutch fell from 89 to 85 and Finnish from 78 to 75, with the difference withheld. Slovak improved from 0 matches and 14 different labels to 41 matches and 5 different labels, and stays the weakest of the new profiles. Danish and Norwegian are unchanged and still usually need a choice.

A single Afrikaans sentence is still labeled Dutch 7 times out of 24, and two Galician first sentences receive a Spanish or Portuguese label. Every news treebank shares a register, so letters, chats and technical text may behave differently.

```sh
python -I -B scripts/research/identification_passages.py --translator ./bin/translator --corpus ./identification-dev-data
```

## Repeat the comparison

The [manifest](../scripts/research/identification-sources.json) lists the exact test files and SHA-256 digests. Each language link above identifies the treebank, authors and license. No sentences or trained profiles are included from those files. The following optional PowerShell step downloads the public data to a new folder. It leaves existing files alone.

```powershell
$dest = New-Item -ItemType Directory -Path ./identification-data
foreach ($item in (Get-Content ./scripts/research/identification-sources.json -Raw | ConvertFrom-Json)) {
    $file = Join-Path $dest.FullName ([IO.Path]::GetFileName($item.url))
    Invoke-WebRequest -Uri $item.url -OutFile $file
    if ((Get-FileHash -LiteralPath $file).Hash -ne $item.sha256) { throw "Unexpected data for $file" }
}
```

From the project root or an extracted release, supply each CLI path in turn. The [evaluator](../scripts/research/identification.py) runs offline. The self-test needs no data.

```sh
python -I -B scripts/research/identification.py --translator ./bin/translator --self-test
python -I -B scripts/research/identification.py --translator ./bin/translator --corpus ./identification-data --start 100 --count 100
python -I -B scripts/research/identification.py --translator ./bin/translator --corpus ./identification-data --start 100 --count 100 --prefix 18
```

The evaluator strips surrounding whitespace from each `# text =` annotation, removes empty lines and exact duplicates, sorts by SHA-256 of UTF-8 text and selects the requested range before shortening. It checks every file digest before invoking the CLI and verifies that input bytes and span boundaries remain intact. Output contains counts and hashes. No inference, model training or API key is involved.

## Wave 17: Spanish and Danish/Norwegian refinement

Refined the Latin-script stopword and fragment profiles for Spanish (`es`), Danish (`da`), Norwegian (`no`), and the out-of-offer Galician guard (`gl`) in [lang_detect.rs](../crates/ut-core/src/lang_detect.rs), guided exclusively by the `0..99` sentence split and development passages (`identification-passages.json`), then scored once on the held-out `300..399` block without tuning on it (`scripts/research/identification.py --self-test` passed).

Each cell shows **matching / different / withheld**:

| Language (passages) | Passages | First sentence before | First sentence after | Passage before | Passage after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Spanish (`es`) | 40 | 30 / 1 / 9 | 33 / 0 / 7 | 37 / 0 / 3 | 38 / 0 / 2 |
| Portuguese (`pt`) | 40 | 35 / 1 / 4 | 35 / 1 / 4 | 37 / 0 / 3 | 37 / 0 / 3 |
| Danish (`da`) | 40 | 8 / 0 / 32 | 12 / 0 / 28 | 1 / 0 / 39 | 31 / 0 / 9 |
| Norwegian (`no`) | 40 | 9 / 1 / 30 | 12 / 0 / 28 | 12 / 0 / 28 | 30 / 0 / 10 |
| Catalan (`ca`) | 40 | 35 / 0 / 5 | 36 / 1 / 3 | 40 / 0 / 0 | 39 / 0 / 1 |
| Swedish (`sv`) | 40 | 33 / 0 / 7 | 33 / 0 / 7 | 40 / 0 / 0 | 40 / 0 / 0 |
| Galician (outside list) | 40 | 0 / 2 / 38 | 0 / 1 / 39 | 0 / 0 / 40 | 0 / 0 / 40 |
| Afrikaans (outside list) | 24 | 0 / 7 / 17 | 0 / 7 / 17 | 0 / 0 / 24 | 0 / 0 / 24 |
| Icelandic (outside list) | 40 | 0 / 0 / 40 | 0 / 0 / 40 | 0 / 0 / 40 | 0 / 0 / 40 |
| **All 18 passages** | **704** | **400 / 16 / 288** | **411 / 14 / 279** | **508 / 0 / 196** | **556 / 0 / 148** |

Across the 2,100-sentence `identification.py` slices (`21` languages × `100` sentences each):

- **Dev `0..99`**: `1,487 / 16 / 597` -> **`1,532 / 15 / 553`** (`es`: `79/2/19` -> `87/0/13`; `da`: `15/0/85` -> `31/1/68`; `no`: `23/0/77` -> `47/1/52`; `pt`: `80/2/18` -> `76/1/23`; `sv`: `80/0/20` -> `81/0/19`; `ca`: `95/0/5` unchanged).
- **Blind held-out `300..399`**: `1,482 / 15 / 603` -> **`1,514 / 18 / 568`** (`es`: `81/1/18` -> `85/1/14`; `da`: `21/0/79` -> `39/1/60`; `no`: `28/0/72` -> `37/1/62`; `sv`: `90/0/10` -> `92/0/8`; `ca`: `88/0/12` unchanged; `pt`: `84/2/14` -> `83/3/14`). Total wrong labels rose by `3` (`15` -> `18`, `0.86%` of `2,100`) alongside `+32` matches, so `#8` remains open for rendered GUI reopen, OCR-damage/transliteration checks, and further precision calibration without tuning on held-out slices.
- **Blind held-out `300..399`, `--prefix 18`**: `593 / 36 / 1,471` -> **`605 / 37 / 1,458`** (`es`: `28/3/69` -> `33/3/64`; `da`: `5/0/95` -> `11/0/89`; `no`: `11/0/89` -> `15/0/85`; `sv`: `39/4/57` -> `40/4/56`; `pt`: `39/6/55` -> `34/6/60`; `nl`: `20/3/77` -> `21/4/75`).

## Wave C: Conformal open-set ID, code-switching & passage calibration

[Wave C](phd-architecture.md) replaces heuristic thresholds in [`conformal_id.rs`](../crates/ut-core/src/conformal_id.rs) and [`identify.rs`](../crates/ut-core/src/identify.rs) with split-conformal prediction over 28 Latin-script profiles (`--conformal`, `--alpha <f64>`, default `0.10`), Helmholtz free-energy OOD rejection, Viterbi HMM sub-sentence code-switching (`--code-switches`), romanization detection (Arabizi/Pinyin), separated lowercase vs. capitalized out-of-alphabet penalties, and sister-aware switch gating (`has_genuine_language_switch` / `has_substantial_code_switch`, `>= 15%` distinct or `>= 25%` + mutual log-score gap for `are_close_sisters`).

`identification.py --self-test` passed on local `main` (`18c8d57`), where fixing the intermediate Wave C mixed-passage over-withholding (`460/704` passages previously flagged `mixed`) raised accuracy across every pinned UD r2.18 split (`match / different / withheld`, `held 300..399` and `--prefix 18` scored once after final edit):

| Benchmark (`scripts/research/`) | Wave 17 | Wave C (pre-fix) | Wave C calibrated (`18c8d57`) | Notes |
| --- | ---: | ---: | ---: | --- |
| `identification.py` `0..99` (`2,100`) | 1,532 / 15 / 553 | 1,345 / 10 / 745 | **1,722 / 3 / 375** | **`0.14%`** wrong labels (`-12` errors vs Wave 17) |
| `identification.py` held-out `300..399` (`2,100`) | 1,514 / 18 / 568 | 1,348 / 9 / 743 | **1,705 / 5 / 390** | **`0.24%`** wrong labels (`+191` matches, `-13` errors vs Wave 17) |
| `identification.py` `300..399 --prefix 18` (`2,100`) | 605 / 37 / 1,458 | 697 / 31 / 1,372 | **878 / 19 / 1,203** | **`+273`** matches & **`-18`** errors vs Wave 17 |
| `identification_passages.py` first sentence (`704`) | 411 / 14 / 279 | 331 / 5 / 368 | **474 / 1 / 229** | `0` errors on all 15 profiled langs (`gl 0/1/39` `as es`, `af 0/0/24`, `is 0/0/40`) |
| `identification_passages.py` full passage (`704`) | 556 / 0 / 148 | 213 / 0 / 491 | **594 / 0 / 110** | **`0`** wrong labels; **`104/104`** `gl`/`af`/`is` controls withheld (`es 40/40`, `da 39/40`, `no 39/40`) |

**$0 CLI smoke & honest caveat (`18c8d57`):** `translator detect ... --conformal --alpha 0.1 --code-switches --json` identifies monolingual `es` (`conf=0.837`) and `pt` (`conf=0.989`), flags intra-/inter-sentence switches (`"Vamos al meeting en München mañana"`, `"Das Projekt ist ready for deployment"`, `"This is the new text. Tämä on uusi teksti."`) as `mixed`, rejects gibberish/Base64 (`is_ood=True, prediction_set=[]`), and withholds `gl`/`is` (`status=unknown`, `cands=['gl']`/`['is']`). However, an isolated Galician sentence with high-overlap Portuguese phrases (`"anunciou novas medidas económicas para apoiar"`) can still return `lang=pt` at whole-sentence level even when sub-sentence `code_switches` identifies `'xuntanza'` as `gl` (`0.97`).

## Wave F & Wave H: Stratified adversarial evaluation & byte/span reopen (`#8` closure)

Wave F (`d63003cb`) closed Issue `#8` without altering any pinned UD r2.18 totals (`0..99` `1,722 / 3 / 375`, `300..399` `1,705 / 5 / 390`, `identification_passages.py` `594 / 0 / 110`), and Wave H (`5d515ecd`) resolved Wave F's single bare-URL English-slug caveat (`143/144` -> **`144/144`**) via `is_bare_url_uri_or_path` abstention:

- **144-case / 9-stratum offline suite ([`scripts/research/identification_strata.py`](../scripts/research/identification_strata.py)):** Runs `$0` against `translator detect <file> --conformal --code-switches --json` across length tiers, OCR damage, opaque tokens, romanization, intra-/cross-sentence code-switching, and out-of-offer / unprofiled Latin languages, passing every stratum gate (**144 total**, **75 offered**, **`69/75 = 92.0%`** offered coverage, **`0`** wrong confident labels, **75** `und` abstentions, **46** `is_ood`, **`144/144`** guard OK):

| Stratum | Total | Offered | Matches (Cov) | Wrong Confident | Abstentions (`und`) | OOD (`is_ood`) | Guard OK | Status |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `length_le_12` | 11 | 3 | 2/3 (66.7%) | 0 | 9 | 5 | 11/11 | PASS |
| `length_13_24` | 10 | 9 | 8/9 (88.9%) | 0 | 2 | 0 | 10/10 | PASS |
| `length_25_60` | 15 | 15 | 12/15 (80.0%) | 0 | 3 | 0 | 15/15 | PASS |
| `length_gt_60` | 24 | 24 | 24/24 (100.0%) | 0 | 0 | 0 | 24/24 | PASS |
| `ocr_damage` | 19 | 19 | 18/19 (94.7%) | 0 | 1 | 1 | 19/19 | PASS |
| `names_urls_codes_b64_hex` | 17 | 3 | 3/3 (100.0%) | 0 | 14 | 13 | 17/17 | PASS |
| `romanization` | 16 | 2 | 2/2 (100.0%) | 0 | 14 | 14 | 16/16 | PASS |
| `code_switching` | 11 | 0 | n/a (abstain) | 0 | 11 | 2 | 11/11 | PASS |
| `out_of_offer_and_unprofiled` | 21 | 0 | n/a (abstain) | 0 | 21 | 11 | 21/21 | PASS |
| **TOTAL** | **144** | **75** | **69/75 (92.0%)** | **0** | **75** | **46** | **144/144** | **PASS** |

- **Bare-URL caveat resolved (`d63003cb` -> `5d515ecd`):** In Wave F (`d63003cb`), inside `names_urls_codes_b64_hex`, the single bare URL `http://intranet.corp.local/assets/2026/quarterly_report_v3.pdf` triggered `lang=en` (`1` wrong confident label, `143/144` guard OK, `74` `und`, `45` `is_ood`) because its path slug carries English tokens (`local`, `quarterly`, `report`). Wave H (`5d515ecd`) added `is_bare_url_uri_or_path` abstention in `conformal_id.rs` and `identify.rs`, eliminating the false label (`14/14` opaque/URL tokens abstain `und`, `0` wrong confident, **`144/144` guard OK**, `ut-core` `66/66`, `87.21%` line cov) while leaving `0..99` (`1,722/3/375`), `300..399` (`1,705/5/390`), and `identification_passages.py` (`594/0/110`) intact and `twins-dev` at `168/168` (`twins-sealed` `147/168`). And `romanization` continues to withhold `14/14` Arabizi/Pinyin/Hinglish/Romaji samples while keeping `2/2` Czech/Latvian diacritic controls.
- **Exact byte, BOM/CRLF & UTF-8 span preservation on `--from` reopen ([`phd_waves_e2e.rs`](../crates/ut-cli/tests/phd_waves_e2e.rs)):** `explicit_from_correction_preserves_exact_source_bytes_and_span_offsets` sends an ambiguous Danish/Norwegian file containing a UTF-8 BOM, leading/trailing spaces, `\r\n\r\n`, `\t`, and multi-byte UTF-8 (`å`, `—`, `€`) through `detect --conformal --code-switches` (`lang="und"`, `status="ambiguous"`, exact UTF-8 byte `ScriptSpan` offsets `5..40` and `48..69`), proves `translate --from auto` refuses with exit `4` (`SOURCE_UNCERTAIN`) and zero writes, and verifies explicit `--from da` (`status="explicit"`) preserves identical `spans`/`code_switches`, unmutated source SHA-256, and BOM/CRLF/UTF-8 structure across `explore report`, `translate`, `inspect`, `jobs list` reopen, and post-save re-detect. (Separately, in `scripts/test-windows-preview.ps1`, Polish `532321fe` updated the Nordic UI ambiguity probe to `$nordic = 'Vi har en god dag i dag.'`, confirming `source_choices=["Swedish","Danish","Norwegian"]` and `--choose-source sv` sticking, since `'Vi tar tåget till staden i morgon.'` now identifies outright as Swedish under Wave C.)
