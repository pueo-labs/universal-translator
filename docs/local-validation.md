# Local translation on an RTX 4090

[Overview](../README.md) · [Guide](guide.md) · [Office and media checks](preview-validation.md)

## The desktop run

On December 16, 2026 the Windows desktop translated the built-in sample with the installed `ollama:gemma4:e2b` backend, English source, German target and informal tone. This is the native Slint window rendered to PNG after the normal translation callback finished.

![Original and editable German translation, with the selected model, language pair and elapsed time](screenshots/quick-text.png)

To repeat it, launch **Translate**, select **Try sample**, choose **English**, **German** and **Informal**, then select the installed model under **Model and project** and press **Translate**. The default demo produces synthetic output.

To save a fresh screenshot, run this from the extracted Windows preview in PowerShell. The machine needs a running local Ollama instance with the model already installed. Use a new filename. A screenshot includes the visible text, so use synthetic material when sharing.

```powershell
./bin/ut-desktop.exe --theme light --sample --from en --to de --formality informal --backend ollama:gemma4:e2b --run --render-screenshot train.png
```

### What to check

The input is available here for comparison with another model.

```text
Hi Maya,

Our train leaves at 09:30 from platform 4. Please bring the tickets and a jacket.

If it rains, we can meet inside the station instead.
```

The output kept Maya, 09:30, platform 4, the request and all three paragraphs. The original run collapsed paragraph breaks. Quick Text now translates each nonempty line separately and preserves intervening whitespace. This can reduce context across lines. The revised run reported zero automatic warnings. A German editor might still prefer “im Bahnhof” to “in der Station”.

In Light mode the desktop reported 1,485 ms total, 0 ms queued, 113 ms startup and 1,368 ms computing. [Dark mode](screenshots/quick-text-dark.png) took 1,257 ms and produced the same text. These sequential runs do not compare rendering speeds. The JSON printed by the app included the SHA-256 of the UTF-8 translation, `b2bb4ed5e80139dc1dbaaca26885c09da4b2a9781ca7cfadbd252fc20753d3ea`. Wording and timing can vary with the runtime.

## Repeated short requests

The [measurement script](../scripts/measure-quick.ps1) ran 20 trials of “Review the budget of 125 euros.” during development of preview 2. Each trial used a fresh worker, the same worker again and a restarted worker. The model was already resident in the Ollama server. The first and restarted samples include worker startup. They do not measure a cold model load.

| Worker | Samples | Median | 95th percentile |
| --- | ---: | ---: | ---: |
| First request | 20 | 486 ms | 566 ms |
| Reused | 20 | 409 ms | 454 ms |
| Restarted | 20 | 470 ms | 588 ms |

All 60 results matched within their trials. No automatic warnings fired. The script sampled the whole GPU 104 times. Memory was 4,828 MiB before, peaked at 5,485 MiB and ended at 5,208 MiB. Peak observed GPU utilization was 85%. All 40 observed workers exited after the run. The sampled translator process tree peaked at 13,430,784 bytes of working set, excluding the separately running model server. Sampling may miss transient peaks. Other processes can use the same GPU.

| Component | Observed |
| --- | --- |
| GPU | NVIDIA GeForce RTX 4090, 24,564 MiB, driver 621.47 |
| Server | Ollama 0.40.21, context 4,096 tokens |
| Loaded model | Gemma 4 E2B Q4_K_M, 1,714,138,644 bytes of server-reported VRAM |
| Model digest | `7fbdbf8f5e45a75bb122155ed546e765b4d9c53a1285f62fd9f506baa1c5a47e` |

```powershell
./scripts/measure-quick.ps1 -Translator ./bin/translator.exe -Directory ./quick-run -Trials 20
```

### First request after eviction

In a separate single trial the same server was running, but Gemma had expired from the resident model list. The first request took 6,282 ms, including 73 ms for worker startup and 6,208 ms for the request to the model. A repeated request took 380 ms. A restarted worker took 419 ms. All three outputs matched. GPU memory rose from 1,879 MiB to 4,893 MiB, with a sampled peak of 4,898 MiB. Neither worker remained after exit. This single observation includes model loading and inference. It does not isolate disk I/O or predict a typical cold start. To repeat, wait for the model to expire on its own, run the script once with a fresh directory and `-Trials 1`, and check that `resident_before` is false.

## Failures found during validation

The ordinary text command ran the [seven development inputs](index-examples.json) with two installed models, Gemma 4 E2B and Ministral 3 8B. This used the standard translation route, with a glossary and formal tone on the finance case. Neither model received the Index template or the optional context preferences from the fixture. The tests establish regressions to check, without ranking quality or selecting a different default.

- One Gemma response dropped the opening and closing tags around “Gate 7”. A repeat after the fix stopped with QA exit 6. A malformed tag, duplicate placeholder or changed number binding now fails before publication. A span that loses all its words or new Markdown emphasis triggers a formatting warning. A fluent mistranslation can still pass.
- Both German translations preserved the prohibition with “darf 1.250,50 Euro nicht überschreiten”. The original rule expected adjacent words. The revised rule handles the intervening amount. Thai negative imperatives have separate regression cases.
- Windows OCR located “The river bank is steep.” and “The bank closes at noon.” in distinct regions of a synthetic slide. Gemma selected “Flussufer” and “Bank”. It also used the incorrect article “Der” for “Flussufer”. Correcting the second line to 12:30 returned only that region, with unchanged coordinates.

### Recorded speech and correction

A separate file-only trial used Microsoft Zira Desktop to generate four English sentences and inserted a one-second noise-only interval. Windows Speech Recognizer 8.0 for US English took the five pre-cut WAV files individually. This external step used dictation with no transcript grammar. The preview received a timestamped annotation file. No microphone was used.

| Script | Recognizer output |
| --- | --- |
| The ticket costs twelve euros. | The ticket costs 12 year as |
| Please ask Mara to wait at the station. | Please ask the right away at the station |
| Do not take the last train. | Do not take the last train |
| Noise only | If |
| Please check the platform number. | Please check the platform number if |

Correcting just the second turn returned only that interval and preserved the original recognition. Replaying the reviewed script with Gemma preserved the twelve euros, Mara and the prohibition. The noise-only interval remained inaudible. One German rendering repeated “bitte” awkwardly. Timing came from the known clip boundaries. This exercise measures neither live caption delay nor unscripted speech accuracy.

During review we found that deleting a row in the transcript editor could shift words into a different time range. Saving and exporting now reject changed timestamps, removed rows and overwritten inaudible markers. A separate regression uses a long first translation, silence, an inaudible cue and a short reply. Bilingual output keeps each turn together so different sentence lengths cannot misalign the following turn. Long captions can still need manual shortening.

### Evidence controls

A scripted partner demonstrated five combinations from two actions and three objects. The app abstained on a held-out sixth combination after three demonstrations, read it as “show lamp” after four and produced the corresponding pair of glyphs after five. Changing a confirmed reading from cup to tray in one saved session left a second partner’s lamp and a blank session unchanged.

A separate seven-second synthetic WAV used two pairs of tones per second. Six examples included a repeated interval pattern at a new pitch. The seventh combination was held out. Interpretation and composition both succeeded using manually supplied interval labels and file hashes. This tests the saved evidence, without testing recognition of the sounds themselves.

## Additional checks

- The root Rust workspace passed 96 tests locally on Windows. Line coverage was 81.80% with Rust 1.100.1. Five additional desktop tests cover language labels, theme persistence and transcript editing. The desktop has separate build, lint and rendered workflow checks.
- Windows OCR returned eight regions on a slide exported by PowerPoint. On a separate synthetic clip with an English speech track, the model rendered “Gate 7” as “Torre 7”. The travel glossary produced “Flugsteig 7” twice and “Flugsteig 8” after the cut. The spoken price stayed at 12 euros. The clip uses manual time annotations.
- The Linux CLI built from source under Ubuntu 20.04 in WSL passed the [isolated synthetic checks](../scripts/test-offline.sh) with external routes blocked. This does not establish network isolation of the Windows desktop or an external model server.
- The workspace and desktop dependency audits completed. The desktop dependency tree still includes seven unmaintained packages listed in the [security notes](evaluation-and-security.md).

![The travel glossary produces Flugsteig 7 twice, with Flugsteig 8 selected at 2,000 ms](screenshots/visual-captions.png)

See [the verification procedure](preview-validation.md) for editable Office files, recognition requirements, recovery and remaining platform limits.
