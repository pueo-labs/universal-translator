# Connect local models

The [guide](guide.md) covers the app. [Trial results](model-trials.md) list good and bad outcomes from these exact model families. Choose only the parts you want. Model files, runtimes and Python dependencies are separate from the application archive.

## Translation and pictures

The specialist backends start a managed llama.cpp server on loopback with an ephemeral API key. We used build b13171 (88405c1af), Windows CUDA, 4,096 context, one slot, no prompt reuse and thinking disabled. Set absolute paths in the shell that starts the app. Here is the tested Windows layout.

```powershell
$env:UT_LLAMA_SERVER = 'D:\models\runtime\llama.cpp-b13171\llama-server.exe'
$env:UT_INDEX_DIR = 'D:\models\Index-Translate-9B-GGUF'
$env:UT_HY_DIR = 'D:\models\Hy-MT3-7B-GGUF'
$env:UT_LLAMA_CTX_SIZE = '4096'
./bin/ut-desktop.exe --backend index:q4
```

The app allows 90 seconds for server startup after verifying the weights. For slower storage, set `UT_LLAMA_STARTUP_SECONDS` between 5 and 300. A missing file, a digest mismatch or a server exit stops the request.

| Selection | Required files |
| --- | --- |
| `index:q4` and `index:q6` | Choose `Index-Translate-9B.Q4_K_M.gguf` or `Index-Translate-9B.Q6_K.gguf` from the [pinned Index directory](https://huggingface.co/IndexTeam/Index-Translate-9B-GGUF/tree/645939fbab839a656f1bc39975a872bc8ad749f8). For images add `Index-Translate-9B.mmproj-Q8_0.gguf` beside it. |
| `hy-mt3:7b` | `Hy-MT3-7B-Q4_K_M.gguf` from the [pinned Tencent directory](https://huggingface.co/tencent/Hy-MT3-7B-GGUF/tree/4447cb3fa166b0a9b7219fe942a7fa979ac46423). This route handles text. |

The worker checks each specialist weight and projector against its pinned SHA-256. The model list shows candidates before verification. An unsupported language, missing runtime or bad digest stops the request. Specialist chat uses a Rust-generated message and the runtime's chat template. Treat the runtime, template, model and projector as trusted executable inputs. The process boundary and offline flag alone cannot enforce a network sandbox.

For a still, drop a PNG, JPEG or WebP up to 8 MiB, 12 megapixels and 8,192 pixels per edge. The desktop converts it to a bounded PNG. The CLI takes PNG directly. Compare generated text with the picture. No region positions or source transcript are inferred by this route.

```sh
translator image docs/eval/bank.png --from en --to de --backend index:q4 --json
translator text "Please check the schedule." --from en --to de --backend hy-mt3:7b
```

## Humor and language practice

Choose **Settings**, **Find models** to query the local Ollama service. Choose an installed chat model such as `ollama:gemma4:26b`. This is a model selection, separate from the task menu. Optionally set `UT_CHAT_BACKEND` to the name of an installed Ollama backend to switch to it when leaving translation mode. Configure a trusted local service. The default loopback port is 11434. The runtime can have network settings outside the app's control.

- **Make a joke** takes a subject and a description of the intended audience, setting and register. Select **French (Canada)** and try “Montréal coworkers, dry, a single line.” A writer generates several angles. A separate editor request gets the source and candidates, then returns one joke. Ask for a revision in the follow-up field. Inspect the result for regional fit, stereotypes and invented details.
- **Tutor** uses your material and learning goal. For example, ask for beginner French practice with an English explanation. Respond to the question by typing or taking a short voice turn. A new turn carries the material, last visible reply and new feedback. **New** clears the draft. There is no long-term learner profile.
- Either mode accepts a short passage, text loaded from a link, a transcript, a supported document or an image with a vision-capable chat model. The limit for source text is 6,000 UTF-8 bytes. For longer files choose an excerpt. For a recording, transcribe and check the words first. These replies do not update approved translation memory.

```sh
translator joke "We scheduled a meeting to reduce meetings." --from en --to fr-CA --audience "Montreal coworkers, dry one-liner" --backend ollama:gemma4:26b --json
translator tutor "The train is late." --from en --to fr --audience "Beginner. Ask me a question." --backend ollama:gemma4:26b --json
```

Pass `--previous` and `--feedback` for a revision, or replace the text with `--file` and a supported file. The Rust loop separates request state, available actions and execution, following the general [Pi harness design](https://github.com/agentic-labs/pi-mono/blob/main/packages/agent/docs/harness.md). It uses [structured replies](https://docs.ollama.com/capabilities/structured-outputs). The tutor checks the source language and can ask for up to three additional text operations. They identify a phrase, translate an example or check invariants against the input. It cannot request a path, execute a shell command, authorize a recording, load a link or save a file. Treat generated advice as fallible. A formatting check cannot certify fluency.

## Optional speech helper

The [helper](../scripts/local_voice.py) uses Python 3.12, sherpa-onnx 2.0.4, numpy 2.5.5, piper-tts 1.9.2, onnxruntime 1.32.0 and sounddevice 0.5.6 in the tested environment. Use an isolated virtual environment with its own interpreter. The audio device library is needed only for listening and recording. Model directories must be extracted beside each other under `UT_VOICE_MODELS`. Review each release's terms and model card before use. The following SHA-256 values identify the archives tested.

| Download | SHA-256 |
| --- | --- |
| [NVIDIA Parakeet v3 int8, sherpa-onnx export](https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2) | `a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1` |
| [Piper Lessac, English](https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-en_US-lessac-medium.tar.bz2) | `9e3febfacf0abf4270172d2958bcec246032b7e88efc2720840cc80c93de334e` |
| [Piper Thorsten, German](https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-de_DE-thorsten-medium.tar.bz2) | `50487d9c95fdf2191f31d2588569381063ba1591dcd4c7d4bdd30f12b2191714` |
| [Piper SIWIS, French](https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-fr_FR-siwis-medium.tar.bz2) | `375909aa30842b3a4efa10b1beb1d761af792960ae6873b4d53889f96c66195b` |

```powershell
$env:UT_VOICE_MODELS = 'D:\models\universal-speech'
$env:UT_VOICE_PYTHON = "$env:UT_VOICE_MODELS\venv\Scripts\python.exe"
$env:UT_CHAT_BACKEND = 'ollama:gemma4:26b'
./bin/ut-desktop.exe --backend index:q4
```

The packaged app locates the script beside its bin directory. For a source checkout set `UT_VOICE_SCRIPT` to the absolute path of the trusted script. Only configure executables and model directories you trust. Voice model integrity is checked during manual setup, not on each request.

Choose **Speak 5s** to request five seconds from the default microphone. The helper holds that recording in memory, transcribes it and returns editable text. **Stop** terminates the helper. Closing the app cancels an active voice task and waits for the helper to exit. With a recorded file use mono PCM16 WAV at 16 kHz up to 30 seconds. Choose **Listen** for input text or **Read aloud** for the visible reply. Select the source language if detection is uncertain. The configured voices cover English, German and French. French uses a France voice even for Canadian text. A reply mixing two languages may sound unnatural. Speech synthesis uses the selected target language. This workflow handles one turn at a time.

To write a WAV without playing it, pipe UTF-8 text to `scripts/local_voice.py --models <folder> --lang de --speak <new.wav>` using the configured Python. Pass `--hear <clip.wav>` to recognize a file. The [evaluation runner](model-trials.md) uses those same model adapters and saves examples for comparison.
