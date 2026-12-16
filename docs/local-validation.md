# Local translation on an RTX 4090

[Overview](../README.md) · [Guide](guide.md) · [Office and media checks](preview-validation.md)

## The desktop run

On December 16, 2026 the Windows desktop translated the built-in sample with the installed `ollama:gemma4:e2b` backend, English source, German target and informal tone. This is the native Slint window rendered to PNG after the normal translation callback finished.

![Original and editable German translation, with the selected model, language pair and elapsed time](screenshots/quick-text.png)

To repeat it, launch **Translate**, select **Try sample**, choose **en**, **de** and **informal**, then select the installed model under **Model and project** and press **Translate**. The default demo produces synthetic output.

To save a fresh screenshot, run this from the extracted Windows preview in PowerShell. The machine needs a running local Ollama instance with the model already installed. Use a new filename. A screenshot includes the visible text, so use synthetic material when sharing.

```powershell
./bin/ut-desktop.exe --sample --from en --to de --formality informal --backend ollama:gemma4:e2b --run --render-screenshot train.png
```

### What to check

The input is available here for comparison with another model.

```text
Hi Maya,

Our train leaves at 09:30 from platform 4. Please bring the tickets and a jacket.

If it rains, we can meet inside the station instead.
```

The output kept Maya, 09:30, platform 4, the request and all three paragraphs. The original run collapsed paragraph breaks. Quick Text now translates each nonempty line separately and preserves intervening whitespace. This can reduce context across lines. The revised run reported zero automatic warnings. A German editor might still prefer “im Bahnhof” to “in der Station”.

The desktop reported 1,682 ms total, 0 ms queued, 164 ms startup and 1,515 ms computing. An earlier run took 5,411 ms and produced the same text. The JSON printed by the app included the SHA-256 of the UTF-8 translation, `b2bb4ed5e80139dc1dbaaca26885c09da4b2a9781ca7cfadbd252fc20753d3ea`. Wording and timing can vary with the runtime.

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

## Additional checks

- The root Rust workspace passed 91 tests locally on Windows. Line coverage was 81.44% with Rust 1.100.1. The standalone desktop has separate build, lint and rendered workflow checks.
- Windows OCR returned eight regions on a slide exported by PowerPoint. On a separate synthetic clip with an English speech track, the model rendered “Gate 7” as “Torre 7”. The travel glossary produced “Flugsteig 7” twice and “Flugsteig 8” after the cut. The spoken price stayed at 12 euros. The clip uses manual time annotations.
- The Linux CLI built from source under Ubuntu 20.04 in WSL passed the [isolated synthetic checks](../scripts/test-offline.sh) with external routes blocked. This does not establish network isolation of the Windows desktop or an external model server.
- The workspace and desktop dependency audits completed. The desktop dependency tree still includes seven unmaintained packages listed in the [security notes](evaluation-and-security.md).

![The travel glossary produces Flugsteig 7 twice, with Flugsteig 8 selected at 2,000 ms](screenshots/visual-captions.png)

See [the verification procedure](preview-validation.md) for editable Office files, recognition requirements, recovery and remaining platform limits.
