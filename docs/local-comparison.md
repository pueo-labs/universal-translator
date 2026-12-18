# Compare two local translations

Use this optional batch workflow for a passage worth checking twice. If you just want to check one existing translation, [compare the saved files](translation-checks.md) without running either model.

## Try an eight-line story

Use PowerShell 7 and Python 3.10 or newer from the extracted Preview 14 archive. Follow [model setup](local-models.md) to set `UT_LLAMA_SERVER`, `UT_INDEX_DIR` and `UT_HY_DIR` to absolute paths for the runtime and installed Q4_K_M weights. The two models run one at a time. The script uses only the Python standard library. Use a fresh, private folder outside cloud sync.

```powershell
$base = Join-Path $HOME ('Translation-' + [guid]::NewGuid())
$inbox = New-Item -ItemType Directory -Path (Join-Path $base 'inbox')
$work = Join-Path $base 'results'
$story = Get-Content docs/eval/tide-archive.json -Raw | ConvertFrom-Json
$story.source | Set-Content (Join-Path $inbox 'story.txt') -Encoding utf8NoBOM
$options = @('--from', 'en', '--to', 'fr', '--input', $inbox.FullName, '--work', $work)
$result = python -I -B scripts/compare-local.py @options --backcheck | ConvertFrom-Json
if ($LASTEXITCODE -or !$result.run) { throw 'Comparison failed' }
$run = Join-Path $work $result.run
Get-Content "$run/draft.txt"
Invoke-Item "$run/review.html"
$report = Get-Content "$run/comparison.json" -Raw | ConvertFrom-Json
$report.rows | Where-Object review | Format-List line,source,drafts,picked,reason,returns
python -I -B scripts/research/story.py --draft "$run/draft.txt"
```

In a source checkout, add `--translator` with the full path to the built CLI. For a rehearsal without models run `python -I -B scripts/compare-local.py --self-test`. It interrupts the second model, resumes, tests a changed input and rejects a corrupted checkpoint.

Index 9B and Hy-MT3 7B each receive the original with a fresh project database. Neither sees the other's choices. The script checks job status, route, isolation metadata, input and output digests, line counts, coverage and warning locations. Each model has up to eight minutes per call. With `--backcheck`, Hy translates the Index result back and Index translates the Hy result back. Omit that option for two calls instead of four.

### Read the review page

The offline page uses your system theme and wraps the two drafts into a single column on a narrow screen. Use **Show only lines marked for review** when there is a mixture of flagged and unflagged text. Expand either return with the keyboard. The page contains the passages, displays markup as text and loads no external resources. Keep it private. This is a snapshot. Edit a separate copy of `draft.txt`.

### How the draft is selected

1. Keep the source where both routes have a blocking warning. If only one is blocked, take the other. A blocked route may already contain a source fallback.
2. If just one remaining route has a number mismatch, take the other. Check what the number refers to. Both models can preserve a time and assign it to the wrong event.
3. Otherwise use Index and mark disagreements for inspection. Equality allows Unicode canonical equivalents. Any forward warning, return warning or difference between forward drafts sets `review`. The report retains both alternatives and the reason for each pick. Agreement does not grant approval.

The optional returns help locate questions. In a Windows GPU run one return changed **at** to **before**. Translating back adds another opportunity for error. The draft selector ignores return wording. A rule in the [story checks](translation-practice.md) applies to this particular story only. Two correct lines can still conflict over the identity of a character, a title or which promise is binding.

## Leave a folder running

```powershell
python -I -B scripts/compare-local.py @options --backcheck --watch 30
```

- Each scan checks the top level for UTF-8 `.txt` files up to 64 KiB and 256 lines. Use LF or CRLF, optional UTF-8 BOM and at least one nonblank line. Write under a temporary extension and rename when finished. Watch mode waits for matching reads on consecutive polls and rechecks before publishing. One-shot runs assume complete inputs.
- Use one writer per work folder. Keep the inbox and results separate. Use regular local files on a filesystem supporting hard links, such as NTFS. Keep both folders under your control. Names appear in the console. Drafts and JSON contain private text. Hashes detect accidental changes and cannot authenticate a malicious writer.
- Read the JSON summary per file. A one-shot run returns nonzero on any failure and still tries other files. The watcher reports a short troubleshooting hint without echoing passages. If a folder goes missing, it waits for a regular directory to return. A change in file identity, size or modification time resets the retry delay. The watcher backs off repeated file failures for up to an hour between attempts, subject to the poll interval. Stop with Ctrl+C. Restart with the same options. No service is installed. Archive old inputs and results separately to limit disk use and polling time.
- Treat `done.json` as the completion marker. It is published last and contains SHA-256 digests of the draft, the review page and the JSON comparison. The run key covers source bytes, languages, return mode, CLI and scripts. Identical inputs can share a result. On restart the runner verifies cached stages and refuses conflicting artifacts. Use a new work directory to investigate damage or compare changed hardware or runtime settings. Edit a separate copy of the draft.
- Only the two named local routes are available. There is no provider fallback. Use explicit supported tags. An installed language choice does not guarantee equal model coverage. Check [Hy-MT3's model card](https://huggingface.co/tencent/Hy-MT3-7B). Use [paired media](paired-media.md) to check a single passage against a same-name sign and recording. The [delivery plan](delivery-waves.md) covers mapping words to regions and correcting individual intervals.

## The missing departure time

In a local Windows run, the train was supposed to leave at 09:30. Boarding before 09:15 was prohibited. The Korean Index draft retained only 09:15. Hy retained both times. The number check selected Hy. Hy returned the Index draft without the departure time. Index returned the Hy draft with both times. In Japanese, a valid `9時30分` in one draft triggered an alert in Preview 13. Preview 14 checks numeric hours and minutes together.

![Local comparison of the Korean train announcement. Only the selected Hy draft retains the 09:30 departure.](screenshots/korean-comparison.png)

To replay, create a fresh inbox and use these six lines together in one UTF-8 text file. Set the output language to `ko`, then try `ja`. The example contact details are fictional.

```text
The train leaves at 09:30 from platform 4, not platform 7. Please do not board before 09:15.
The last bus costs 13 dollars, not 30 dollars.
Leave at 09:15, not before 09:15.
Departure is at 00:01 on 3 May.
Send details to Mira@Example.org or visit https://example.org/Help.
The doctor saw her duck. It swam into the reeds.
```

For both builds we compared the two forward drafts on all six lines in Arabic, Chinese, Czech, Finnish, French, German, Hindi, Indonesian, Italian, Japanese, Korean, Portuguese, Russian, Spanish, Swedish and Turkish. The Preview 13 trial included optional returns. The Preview 14 development trial used just the forward passes. Both ran local Q4_K_M weights on an RTX 4090.

| Decision across 96 lines | Preview 13 | Preview 14 candidate |
| --- | ---: | ---: |
| Index draft | 88 | 94 |
| Hy draft | 1 | 2 |
| Keep original after two blocks | 7 | 0 |

All seven double blocks were fares. For example, `13 dollaria` in Finnish and `13 dolarů` in Czech can preserve the value and currency. The earlier checker missed these forms. Preview 14 recognizes additional currency names in seven languages and still blocks changed currency identities. Index remained blocked for the Russian fare. Hy supplied `13 долларов` and `30 долларов`. The example shows why a separate draft can help. Automatic selection counts alone cannot establish an accuracy gain. The text runner can retain individual source sentences inside a partially translated line, so check blocking warnings even when a draft looks fluent.

## What did the two models actually do?

December 17, 2026. A Preview 13 development build on Windows with an RTX 4090 processed **720 translations**. Both local Q4_K_M models translated the same 24 English passages into 15 languages. Each passage came from a different source document, evenly split between news and Wikipedia. The [pinned IDs and file hashes](../scripts/research/parallel-sources.json) use [Universal Dependencies Parallel UD](https://universaldependencies.org/treebanks/en_pud/index.html) release 2.18. We selected English originals of 30 to 220 characters outside the earlier identification study documents. Neither model received the reference. Public test material could have appeared in model training.

The table shows **mean sentence chrF2** on a 0 to 100 scale. Higher means greater character overlap with a particular reference. Difference is Index minus Hy before rounding. The last two columns give Index / Hy. Rotating references by one position measures accidental overlap with the wrong passage. Warnings count individual alerts in the development build before the French clock adjustment. No line was blocked.

| Target | Index | Hy | Difference | Paired 95% interval | Rotated | Warnings |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Finnish | 59.99 | 64.10 | -4.11 | -8.02 to -0.86 | 19.48 / 19.18 | 3 / 3 |
| Swedish | 66.41 | 66.95 | -0.54 | -3.80 to 2.94 | 16.73 / 16.44 | 2 / 3 |
| Turkish | 61.87 | 60.87 | 0.99 | -3.39 to 4.99 | 17.68 / 16.73 | 5 / 5 |
| Indonesian | 70.29 | 69.56 | 0.73 | -3.12 to 4.78 | 20.32 / 20.07 | 2 / 3 |
| Czech | 50.18 | 50.95 | -0.77 | -3.75 to 2.10 | 15.10 / 14.62 | 2 / 2 |
| Korean | 28.42 | 28.36 | 0.06 | -3.42 to 3.81 | 4.44 / 4.67 | 6 / 6 |
| German | 63.12 | 60.88 | 2.24 | -0.69 to 5.60 | 18.54 / 18.46 | 2 / 2 |
| French | 63.09 | 62.80 | 0.29 | -2.83 to 3.45 | 18.98 / 18.59 | 7 / 6 |
| Spanish | 62.48 | 63.32 | -0.84 | -4.05 to 1.73 | 19.30 / 19.10 | 3 / 3 |
| Italian | 68.01 | 66.80 | 1.21 | -2.12 to 5.06 | 19.08 / 18.49 | 3 / 3 |
| Portuguese | 73.63 | 73.12 | 0.51 | -3.53 to 3.93 | 17.98 / 18.16 | 3 / 3 |
| Russian | 56.81 | 57.46 | -0.65 | -3.92 to 2.88 | 15.91 / 15.54 | 3 / 2 |
| Hindi | 53.85 | 52.86 | 0.99 | -2.03 to 4.24 | 14.97 / 14.88 | 1 / 1 |
| Japanese | 35.12 | 34.62 | 0.50 | -2.18 to 2.97 | 5.60 / 5.93 | 8 / 7 |
| Arabic | 54.10 | 52.55 | 1.56 | -0.68 to 3.67 | 15.48 / 15.22 | 4 / 5 |

Only the Finnish interval excludes zero. With 15 exploratory comparisons, 24 passages per language and no multiplicity adjustment, treat it as a reason to test fresh Finnish documents. Differences in script, morphology and reference style make cross-language rankings misleading. A legitimate paraphrase can score worse than a contradiction. The [six story controls](translation-practice.md) demonstrate this failure.

The [scorer](../scripts/research/parallel.py) normalizes to NFC, removes whitespace, preserves case and counts matched character sequences with multiplicity. Average precision P and recall R separately over lengths 1 through 6 supported by both strings. The [chrF](https://aclanthology.org/W15-3049/) variant here computes 100 × 5PR / (4P + R), or zero without overlap. Average over sentences. Resample the 24 paired differences with replacement 2,000 times using seed 221 and report the 50th and 1,950th sorted means. The interval captures variation across these examples. It cannot address [reference quality](https://arxiv.org/abs/2401.01283), training overlap, model randomness or unseen genres.

### Reproduce the study

The optional download below contacts GitHub for corpus files only. Review each treebank's terms at its `details` link first. No corpus files ship in the archive. Skip the download if you already have the matching files named by language code.

```powershell
$banks = (Get-Content scripts/research/parallel-sources.json -Raw | ConvertFrom-Json).treebanks
$banks | Format-Table name,details
```

```powershell
$corpus = New-Item -ItemType Directory -Path (Join-Path $HOME ('PUD-' + [guid]::NewGuid()))
foreach ($bank in $banks) {
    $file = Join-Path $corpus ($bank.code + '.conllu')
    Invoke-WebRequest -Uri $bank.source -OutFile $file -ErrorAction Stop
    if ((Get-FileHash $file).Hash -ne $bank.sha256) { throw "Unexpected data for $($bank.code)" }
}
```

Run the comparison offline. Add `--targets fi de` to start smaller. Rerun to verify and reuse completed model and language pairs. A different executable, script or sample requires a fresh history.

```powershell
python -I -B scripts/research/parallel.py --self-test
python -I -B scripts/research/parallel.py --corpus $corpus --history "$corpus/results"
```

### Would a hosted comparison be worthwhile?

No external translation service received these samples. A comparison should measure consequential mistakes and time to fix them on the same licensed inputs, with masked model names and an independent reference. The outputs of a commercial engine are another candidate.

As checked December 17, 2026, [DeepL's API plans](https://support.deepl.com/hc/en-us/articles/360021200939-DeepL-API-plans) give Developer a total allowance of one million characters with no speech access. That allowance does not renew monthly. A 92-character prompt sent to 45 targets would be roughly 4,140 source characters before repeats. Paid plans may incur overages. Check [usage controls](https://support.deepl.com/hc/en-us/articles/360020685580-API-usage-and-cost-control) before considering any account.

For this project, keep the comparison local. [DeepL's terms](https://www.deepl.com/en/pro-license) address retention and personal data on Developer and restrict development of similar products and machine translation technology. Obtain written clearance for this specific use and explicit budget approval before any such integration. A free allowance alone does not resolve those questions.
