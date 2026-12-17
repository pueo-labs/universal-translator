# Research families

A result should be inspectable after the model or the explanation changes. [OpenAI's math collection](https://github.com/openai/math) groups related work in families, publishes [checking material](https://github.com/openai/math/tree/main/lean) separately and preserves [corrections and withdrawals](https://github.com/openai/math/blob/main/history.md). We borrow the organization. A language rule passing a finite test can still be wrong on the next inscription. A model vote does not certify meaning.

## Family 01, initial and final form changes

Three pairs of invented words are visible. The proposed explanation is data, a prefix or suffix, an old string and its replacement. The verifier accepts only these fields, limits the alphabet and length and runs its own transformation. It never executes the returned text. A separate scorer uses 128 new word stems plus two damaged inputs. An observed failure refutes the candidate on these data. A malformed answer or an interrupted client is unverified. A pass has scope only within this generator.

The [inflection shared tasks](https://github.com/sigmorphon/2024InflectionST) are a useful reference for form generation. Here every source and test case is synthetic. The seed and checker are local. They do not leave the app in a model prompt. These public tests are for development.

### Run and replay

Run these examples from a writable copy of `scripts/research` with Python 3.10 or newer. No packages are required. For a full comparison, [run the local suite](word-patterns.md#repeat-a-complete-local-run).

```powershell
python -I -B claims.py --seed 2049
python -I -B claim_checks.py
python -I -B claims.py --seed 2049 --provider ollama --model qwen3.6:27b
```

The first two commands are CPU only, with no model or network. Ollama uses an installed model on the local loopback address. It must be running with the named model already available. No downloads are requested. The local solver searches all supported edits. It declines a non-unique answer. The model is an alternative source of ideas. The offline checker is identical for both.

Each attempt creates a JSON record under Families/01-edge-changes by seed. Exit 0 means the test passed, 1 indicates a counterexample, 2 means unverified. To revisit a failed local candidate, pass its JSON file to `python -I -B claims.py --provider ollama --repair FILE`. The one allowed follow-up for a given original record uses failed training pairs only. The earlier result stays visible. Replay checks the parent record, prompt hash, test hash and verdict. Hashes help detect mistakes. Anyone able to replace the files can also replace hashes.

### Development observations

- The built-in CPU checker tested 1,000 generated rule problems, 128,000 hidden forms and 2,000 damaged controls. Local enumeration solved all in this deliberately restricted family.
- On Windows, with seeds 2049 to 2056, Qwen3.6 27B passed all eight. Gemma 4 E2B passed zero of eight with schema constraints. The eight single feedback attempts did not resolve those failures. There is also a preliminary unverified Gemma response. The initial Qwen pilot used JSON mode before the schema was tightened. These are troubleshooting observations on a tiny task. They cannot rank general translation models.
- The [interactive study](word-patterns.md) also tries groups defined by neighboring letters. It includes a real counterexample and a more flexible hypothesis. Its labels describe supplied pairs and cannot establish a historical reading.
- The [Linear B check](#linear-b-transfer-check) tests a known vessel sign, a changed word ending, a wrong gloss and a retraction. [The CLI lab](language-lab.md) separately tests generated four-role languages, printed symbols, two Maya examples and three Navajo nouns.

### Four local models on fresh problems

On December 17, 2026 we gave every solver the same 16 invented problems. Each of four transformations occurred four times. We used seeds 47101 through 47113, then 47116, 47117 and 47119. A pass requires a well-formed rule, exact agreement on all three examples and 128 new forms, and two withheld controls. Sampling by transformation type keeps the test balanced. The model sees only the three pairs and instructions.

| Solver | Problems passed | New forms correct | Warm median per attempt | Runtime allocation |
| --- | ---: | ---: | ---: | ---: |
| CPU enumeration | 16/16 | 2,048/2,048 | Under 1 ms | No model |
| Ministral 3 8B | 16/16 | 2,048/2,048 | 274 ms | 5.65 GB |
| Gemma 4 E2B | 0/16 | 0/2,048 | 364 ms | 1.71 GB |
| Gemma 4 26B | 16/16 | 2,048/2,048 | 264 ms | 17.41 GB |
| Qwen 3.6 27B | 16/16 | 2,048/2,048 | 548 ms | 16.35 GB |

The Windows machine had an RTX 4090. The four installed models used Q4_K_M weights. Warm medians exclude the first call per model. They include local model checks, request, parsing and scoring. Allocations come from [Ollama's running model endpoint](https://docs.ollama.com/api/ps), sampled after each request in decimal GB. They describe the loaded model and its runtime buffers. Peak process memory and minimum hardware requirements need separate measurements.

In a preliminary run the server chose a 262,144-token context for Ministral. Reported allocation reached 43.46 GB and the model was split between host and GPU. We stopped after ten completed trials. With the [context window](https://docs.ollama.com/context-length) limited to 4,096, allocation dropped to 5.65 GB, all on the GPU. For the same nine warm cases, median request time fell from 4,383 to 276 ms. The research client requests this smaller context, caps output at 192 tokens, asks to keep weights loaded for 30 seconds and refuses remote aliases. It does not change server settings.

Use the CPU enumerator for this narrow rule family. It solved every case cheaply. This test does not justify a model ranking on natural language. In particular, E2B produced legal JSON that still failed to explain the pairs. Keep content checks separate from schema checks.

## No-spend boundary

Validation uses the CPU, local files and the installed translator. It never reads an API key, signs in, launches an external account client or contacts a paid endpoint. The optional Ollama trial is separate and uses only an allowlisted local model at 127.0.0.1. Never download weights or switch to a provider in response to failure. A paid operation requires explicit approval of the provider, scope and maximum cost for that particular action.

For external proposals the provider label creates a text file **only**. No client is launched. This also applies to included quota plans since automatic top-ups or account changes may turn a request into a charge. Example commands for the same three invented pairs follow.

```powershell
python -I -B claims.py --provider codex --seed 2049
python -I -B claims.py --provider codex --seed 2049 --response answer.json
```

Other labels are agy, grok and openrouter. The second command takes an existing local response. Its only accepted data is a JSON object with three strings, edge (prefix or suffix), old and new. The evaluator derives the hidden inputs locally. The label is a note about the proposed source. It is not evidence of provider identity. The optional exchange route is tested with network calls and external process launches blocked by assertions in the test harness. No paid adapters are enabled.

[Codex sign-in](https://developers.openai.com/codex/auth) distinguishes plan access from API-key billing. [Antigravity plans](https://antigravity.google/docs/plans/) and [Grok plans](https://docs.x.ai/x-subscription/pricing) can involve usage credits. [OpenRouter](https://openrouter.ai/docs/api/reference/limits) has separate credit and request limits. No entitlement or spending limit is inferred from a client being installed.

Next, test fresh, rights-cleared sources from distinct document families. Separate transcription quality, rule consistency and meaning. Preserve counterexamples even after a new rule passes.

## Linear B transfer check

From `scripts/research`, run `python -I -B linear.py path/to/translator.exe new-folder`.

This is an edited selection of three items apiece from two related Pylos inventory entries. It keeps word, vessel and numeral, omits descriptors, replaces scholarly transliteration with standard Unicode signs and adds spaces. These excerpts illustrate a known reading of related inventory records.

- Training comes from [PY Ta 709, line 3](https://mnamon.sns.it/index.php?id=20&lang=en&page=Esempi). The word ti-ri-po names a tripod. The vessel sign and a one are already identified.
- The query comes from [Cambridge, PY Ta 641, page 5](https://www.classics.cam.ac.uk/sites/default/files/process.pdf#page=5). The first form is ti-ri-po-de with a dual ending. The entry has a tripod sign and the numeral two. See also [Göttingen, slide 9](https://spw.uni-goettingen.de/projects/aig/doc/GRC-INT-002.pdf#page=9).
- Control is a constructed line with the known singular form, a damaged token and an untrained count. The competing cup gloss is intentionally false.

Exact matching should transfer the shared vessel sign, withhold the new inflected form and count, abstain on a conflicting sign, leave the separate control unchanged and return to the original result after undo. No image recognition or morphological inference is happening. This gives a future test for learning dual number from separate examples. Reopen the cited packet and summary to inspect the evidence. If characters appear as boxes, use a font covering Linear B and Aegean numerals.
