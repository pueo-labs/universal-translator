# Model trials and the shared evaluation set

The [Preview 8 context experiment](field-experiments.md#translation-in-context) compares three local routes on eleven English to German passages, including wrong interpretations that produced no warning.

Windows x64, GeForce RTX 4090, December 16, 2026. These development runs used original synthetic material. They establish a repeatable comparison and expose errors. They cannot establish a universally best model. See [setup](local-models.md) for the runtime and weight pins.

## Same example, four routes

The versioned [dataset](eval/v1.json) contains 14 spoken English and German lines in both directions, a silence control, a noise-only control, eight identification probes, a disputed archive and a recipe for 100 synthetic languages. There are six development and eight test utterances. One test utterance has seeded additive noise. Each spoken example includes a reference, speaker, direction and named checks. The test slice is public and has now been examined. Reserve fresh speakers, utterances and recording conditions for future independent measurements.

The [runner](../scripts/evaluate.py) takes a new output directory. Starting in the extracted preview or checkout with Python 3.12 and the CLI built, run the first command for model-free checks. The second uses the optional [voice setup](local-models.md). Change the destination for each trial.

```powershell
python scripts/evaluate.py --translator ./bin/translator.exe --out controls
& $env:UT_VOICE_PYTHON scripts/evaluate.py --translator ./bin/translator.exe --models $env:UT_VOICE_MODELS --backend index:q4 --split all --out run-q4
```

The model-free run validates every reference and checks ID uniqueness, held-out citations, contradictory evidence, retraction, abstention and recognition of known text. It runs under the network-disabled Linux test. The [decipherment report](decipherment.md) gives its results and the next historical targets.

The voice run generates a WAV per case and one mixed recording. It saves the script and recognizer transcript as independent source-hashed tracks, passes both through the actual CLI replay pipeline, exports captions and synthesizes every translated line. Each spoken result is transcribed again. Compare `report.json`, `text-results.json`, `speech-results.json` and the recordings. The raw measures stay separate. A successful run means the measurements finished. Inspect missed checks even when the program exits successfully.

| Eight test utterances | Text to text | Text to voice | Voice to text in target language | Voice to voice |
| --- | ---: | ---: | ---: | ---: |
| Index 9B Q4_K_M | 8/8 | 8/8 | 7/8 | 7/8 |
| Index 9B Q6_K | 8/8 | 8/8 | 7/8 | 7/8 |
| Hy-MT3 7B Q4_K_M | 8/8 | 7/8 | 7/8 | 6/8 |

Counts mean every configured lexical check passed on that route's last text, including a Parakeet readback for voice output. These checks cover selected entities, polarity, units, repetition and senses. They do not grade overall meaning or voice naturalness. All three used byte-identical source recordings. The two controls returned no speech and no translation. In the six development examples Q4 passed five on each route. It rendered “station” as “Station” where the fixture requires “Bahnhof”. Q6 and Hy passed all six.

- **Recognition.** [Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) int8 made 3 word edits in 36 development words and 6 in 42 test words with known turn boundaries. A continuous mixed-language pass made 15 edits in 78 words. The measure ignores case and punctuation and counts digit spelling changes. Boundaries came from synthesis. This does not test automatic speaker or endpoint detection.
- **Error propagation.** “The bank closes at noon” became “The bag closes at noon”. The Q4 German output contained “Tasche”. All three systems missed the bank check after recognition. Review names and numbers before sending a turn.
- **Voice output.** Piper spoke English and German using Lessac and Thorsten. Parakeet read the Hy German “Gate” as “Garte”. This could be a pronunciation or recognition problem. For the eight test cases the text-to-voice readback edit counts were 3/41, 3/41 and 4/42 in table order. The voice-to-voice readback counts against generated target text were 0/42, 0/42 and 2/45. A perfect readback can preserve an upstream mistake.

## Direct text and image tests

[Seven prompt fixtures](index-examples.json) include structured German, Japanese, English and Thai output. [The timing script](../scripts/measure-specialists.py) logs prompt hashes, weights, runtime, token counts, observed device memory and complete response times. Use `--route q4`, `q6`, `hy` or `gemma` with `--translator` and a fresh `--out`. This comparison uses a 4,096-token context, greedy decoding and thinking disabled. The Index pair uses the same publisher-style prompts. Hy and Gemma use the same English peer instructions. Each timing is one run. Memory is the highest sampled whole-device reading after a response, including other applications.

| Route | Weight verification | Runtime ready | Response range for seven cases | Device memory before / highest sample |
| --- | ---: | ---: | ---: | ---: |
| Index 9B Q4 | 4,336 ms | 6,785 ms | 164 to 404 ms | 2,527 / 8,034 MiB |
| Index 9B Q6 | 4,729 ms | 4,526 ms | 175 to 459 ms | 2,437 / 9,343 MiB |
| Hy-MT3 7B | 3,201 ms | 3,549 ms | 127 to 370 ms | 2,454 / 8,527 MiB |
| Gemma 4 E2B via Ollama | Installed digest | First request includes load | 77 to 4,441 ms | 2,680 / 5,737 MiB |

Only the first three kept both slide tags. All four preserved the JSON key and placeholder, and all four transliterated “Mina” despite an explicit preservation request. The CLI's separate formatting checks can reject bad output. These timings measure the model call before those checks. The complete desktop run includes verification and startup.

![Actual Index translation of the bank panels](screenshots/direct-image.png)

On one synthetic two-panel PNG, Index Q4 with its vision projector translated “river bank” as “Flussufer” and the financial institution as “Bank”. Gemma 4 E2B returned “Bistart”. No OCR transcript went to either model. For this example use Index with the verified projector. A single success says little about handwriting, scans, rotation or reading order.

## Reuse and document jobs

On the same 4090, run `translator eval quick --trials 5 --from en --to de --backend index:q4 --text "Review the budget of 125 euros." --json` and repeat with `index:q6` and `hy-mt3:7b`. Each trial starts a worker, reuses it and then starts a replacement. First and restart include verification and loading. Filesystem caches can remain warm. Each of the 30 comparisons within a trial matched its first translation exactly. All 45 requests returned without QA warnings. No managed server remained after each series.

| Model | First p50 / p95 (ms) | Reused p50 / p95 (ms) | Restart p50 / p95 (ms) |
| --- | ---: | ---: | ---: |
| Index Q4 | 8,143 / 11,978 | 132 / 166 | 9,129 / 11,553 |
| Index Q6 | 9,483 / 14,313 | 153 / 189 | 9,957 / 13,503 |
| Hy-MT3 | 9,148 / 14,825 | 142 / 296 | 9,155 / 10,008 |

For a single short phrase, starting the model dominated latency. These are five samples per phase. The p95 here is the slowest observed request. This test uses the same phrase to check reproducibility. It cannot establish general throughput or latency under contention.

For the documents, generate fixtures, use a fresh database per job, translate from English to German with the same three backends, then approve and export as in the [Office check](preview-validation.md). The table uses CLI receipt times for one job per cell, including startup. Device memory was sampled with `nvidia-smi` about every quarter second during processing. All six jobs started and ended at 798 MiB of total device usage. Samples can miss short peaks.

| Model | quarterly-plan.docx | product-deck.pptx | Highest sample across both |
| --- | ---: | ---: | ---: |
| Index Q4 | 8,727 ms | 9,136 ms | 6,312 MiB |
| Index Q6 | 10,135 ms | 14,020 ms | 7,710 MiB |
| Hy-MT3 | 7,637 ms | 9,660 ms | 6,724 MiB |

Each model translated seven Word and ten PowerPoint segments. Every receipt remained partial. The Word file has a locked title, a protected equation, a stale fallback and an image. The slides have an image, skipped master and layout content, and an overflow risk. Source hashes were unchanged. Five Word and thirteen PowerPoint package members, including relationships and media, were byte-identical after decompression. The comparison allowed translated descriptions, language metadata and run normalization in the changed XML.

All three flagged slide 1, shape 2, paragraph 0. In PowerPoint 16 each heading used 64.8 pt with 24.75 pt available. Approving `<g1>Status</g1>` reduced it to 21.6 pt. All three reviewed copies of both files survived editing, saving and reopening in Word or PowerPoint 16. Hy-MT3 rendered the Arabic sign “مخرج 7” as “Regisseur 7” (director). The sign context calls for “Ausgang 7” (exit), which both Index models produced. Correcting the Hy-MT3 output in Review also survived reopening. Its polarity warning on “Zero network egress” translated as “Kein Netzwerk-Ausgang” was a false alarm. Both the missed ambiguity and the false warning matter when choosing a model.

## Offline execution

In a Linux network namespace with only loopback enabled and no external routes, a locally compiled CPU build of llama.cpp b13171 completed first, reused and restarted requests with each of the three verified models. Index Q4 also translated seven Word passages in 33,371 ms and the bank image in 40,697 ms. It returned “Das Flussufer ist steil. Die Bank schließt mittags.” The Word source hash was unchanged. The CLI ran from source under WSL. Model files were staged temporarily in memory because launching over the Windows mount exceeded the original 30-second server deadline. With the new 90-second server deadline, a fresh Index Q4 request succeeded directly from the same Windows mount in 81.3 seconds including verification. It preserved the amount of 125 euros and matched the Windows translation. This check covers the subprocess tree inside that namespace. Windows timings above were collected separately.

## What to compare next

Use [Index-Translate](https://huggingface.co/IndexTeam/Index-Translate-9B-GGUF) with a projector for document images. Compare [Hy-MT3](https://github.com/Tencent-Hunyuan/Hy-MT3) against the earlier [Hy-MT2](https://huggingface.co/tencent/Hy-MT2-7B-GGUF) and [EuroLLM 9B](https://huggingface.co/utter-project/EuroLLM-9B-Instruct-2512) and [22B](https://huggingface.co/utter-project/EuroLLM-22B-Instruct-2512) on real European document pairs. Expand the [Index comparison](index-translate-evaluation.md) to the smaller and larger tiers where memory permits.

For recognition compare [Qwen3-ASR](https://huggingface.co/Qwen/Qwen3-ASR-1.7B) and [SenseVoice](https://huggingface.co/FunAudioLLM/SenseVoiceSmall) on names, code switching, speaker changes and quiet clips. The [Omni GGUF card](https://huggingface.co/IndexTeam/Index-Translate-omni-9B-GGUF/blob/main/README.md) limits the export to text and vision. Do not count it as an audio run. Evaluate spontaneous speech and perceived voice quality separately.

For jokes compare a literal baseline, a newly written joke and an audience-directed revision on the same input. Rate retention of a concrete detail, natural register, local comprehension, originality, surprise and stereotyping independently. For tutoring, separate model-generated examples from learner attempts and check explanations against the tool observations. Keep these creative tasks out of translation memory.
