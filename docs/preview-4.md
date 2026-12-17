# Preview 4 validation

On December 16, 2026 we ran the same recording and translation on Windows and Linux. These are development measurements on two systems. They are useful for choosing a starting configuration. They cannot predict the speed or quality of another installation.

## Timed speech

![An actual Windows Media session with fourteen timestamped English and German lines from a train conversation](screenshots/timed-transcript.png)

This is the unedited output. The eighth line should say “The bank closes at noon.” Parakeet heard “bag.” The absence of a structural warning tells you nothing about that substitution.

We synthesized the [v1 cases](eval/v1.json) with Piper, including English and German, pauses, two negative controls and noisy speech. We fed 30.651 seconds of audio to the CLI without providing words, times, turn counts or speaker labels. The detector used the [Silero model](https://github.com/snakers4/silero-vad) with [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx/blob/master/python-api-examples/vad-remove-non-speech-segments-from-file.py). Parakeet transcribed each interval with up to 100 ms of context on either side. The exported times exclude the padding.

| Measure | Observed |
| --- | --- |
| Distinct matches with at least 50% intersection over union | 14 of 14 |
| Extra intervals / activity on silence or noise alone | 0 / 0 |
| Absolute start difference, median / p95 | 30 / 236 ms |
| Absolute end difference, median / p95 | 24 / 86 ms |
| Word edits with the entire clip passed to the recognizer once | 15 of 78 |
| Word edits with automatic intervals | 10 of 78 |
| Word edits with supplied intervals | 9 of 78 |

The [scorer](../scripts/evaluate.py) assigns the largest time overlaps first with each interval used at most once. Timing references are synthetic clip edges, including any silence in the synthesized clips. They do not measure live endpoint delay. Word comparisons ignore case and punctuation. Writing “12” for “twelve” still counts as an edit.

In a separate run using known turn boundaries and directions, Index Q4 retained the checked details on 13 of 14 typed inputs and 12 of 14 recognized inputs. After synthesis and readback, the same counts passed. Both controls remained blank. These are narrow content checks. They do not grade language quality, accents or naturalness. See the [earlier model comparison](model-trials.md) for the method.

## Fast turns, noise and stereo

A second test reorders the 14 spoken clips, adds four French sentences and provides no timestamps to the model. The original detector merged 18 fast turns into two captions and made 35 word edits. A second pass now considers shorter pauses only inside intervals longer than six seconds. It tries wider pauses first and leaves at least 800 ms on either side of each cut. Keeping the first split encountered had separated “nicht zwanzig” from the rest of a correction. The revised ordering kept the phrase together.

| Recording | Matches | Word edits / 109 | Start / end absolute error at p95 |
| --- | ---: | ---: | ---: |
| 500 ms gaps | 18/18 | 11 | 230 / 86 ms |
| 40 ms gaps | 18/18 | 11 | 222 / 106 ms |
| 48 kHz stereo, 500 ms gaps | 18/18 | 8 | 230 / 86 ms |
| Added noise, 500 ms gaps | 18/18 | 10 | 230 / 105 ms |

We used these examples to tune the detector. They are regression tests, and the recognizer still makes mistakes. Short pauses can also occur inside a sentence. Spontaneous speech and overlapping speakers need separate evaluation. Use `--timing-trials` instead of `--auto-segments` below to include these four recordings. The French clips use the France French voice.

## Translation hardware

We used the same Index 9B Q4 weights, llama.cpp b13171, 4,096 context, four CPU threads and the prompt “Review the budget of 125 euros.” All four routes returned “Überprüfen Sie das Budget von 125 Euro.” The Linux test had only a loopback device and no external routes. Both computers produced identical recognized text on the recording. ASR always used the CPU.

| Host and requested translation device | First request | Reused worker | Restart | CPU transcription |
| --- | ---: | ---: | ---: | ---: |
| Windows 11, CPU | 11,259 ms | 3,273 ms | 12,022 ms | 3,625 ms |
| Windows 11, RTX 4090, CUDA0 | 7,670 ms | 155 ms | 9,058 ms | 3,594 ms |
| Linux, Ryzen AI Max+ PRO 495, CPU | 6,882 ms | 1,905 ms | 6,706 ms | 1,879 ms |
| Linux, integrated Radeon, ROCm0 | 4,305 ms | 398 ms | 4,300 ms | 2,190 ms |

Translation columns are the CLI’s p50 values from two samples per state, a small smoke test. File verification, process startup, memory pressure, storage and OS caches affect timings. The Linux run used temporary memory-backed model storage. The AMD runtime was built for gfx1151 with HIP and reported 52 GiB free at test time. A separate 2 GiB Linux cgroup test made the 188 GiB host report the tighter limit and flag the Q4 file for memory pressure. Neither GPU is required. Metal, Vulkan and CPU-only machines with limited physical memory still need independent measurements.

## Reproduce

Follow [local setup](local-models.md) and use an empty output directory per command. Run the speech suite with the configured Python interpreter. It writes synthetic recordings, transcripts, translations and reports. The default suite needs only the CLI and Python.

```sh
python scripts/evaluate.py --translator ./bin/translator --out checks
python scripts/evaluate.py --translator ./bin/translator --models "$UT_VOICE_MODELS" --backend index:q4 --split all --auto-segments --out trial
python scripts/benchmark-device.py --translator ./bin/translator --recording trial/conversation.wav --device cpu --threads 4 --trials 2 --out cpu-test
```

Run the last command again using the device name from `llama-server --list-devices` and a new output directory. Verify the translation, warnings and model selection before comparing times. The device is requested from the runtime. The script cannot establish how many layers the runtime placed on an accelerator.

## Tutor and unknown writing

We tried the ticket exercise in [the setup guide](local-models.md) with Qwen3.6 27B and Index Q4. A zero budget produced a direct answer. A one-call turn used the specialist. A four-call turn used the specialist and identification. A subsequent learner answer triggered a literal comparison. The initial trial credited a machine example to the learner. Separating automated references from learner feedback corrected that error on rerun. A reply still invented a reason for a German preposition. Check grammar explanations against a trusted reference.

Discover now lets you compare competing boundaries for one token. Add a text file with the following lines, select document 1 and line 1, enter `kalu` under **Original token**, then choose **Split**.

```text
kalu
ka lu
kal u
kazu
k?lu
```

The program finds both `ka | lu` and `kal | u` with citations. On lines 4 and 5 it withholds a split for missing evidence and damage respectively. It uses exact standalone forms on other lines, observes Unicode grapheme boundaries and shows up to eight alternatives with up to four supporting lines per form. Order carries no score. The query changes neither the packet nor its history. This synthetic control makes no historical decipherment claim.

```sh
translator explore new sample.json --file lines.txt
translator explore segment sample.json --document 1 --line 1 --signal kalu --json
```
