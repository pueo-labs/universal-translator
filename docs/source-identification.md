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
