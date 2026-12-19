# Provider continuity drill: restore one real task offline

A hosted-model policy change is not a reason to copy private chats or rush training work. It is a useful trigger to preserve reproducible, authorized work: exact source, lightweight synthetic inputs, expected behavior, permitted model artifacts, local runtime, and the evidence to tell whether they still work on a different machine. The release archive alone isn't that bundle.

## First receipt: English to German on an already-owned machine

| Item | Pinned starting point | Status today |
| --- | --- | --- |
| Application | [Preview 15 release](https://github.com/pueo-labs/universal-translator/releases/tag/v0.1.0-preview.15), verify the correct target archive against its published manifest | Release docs are available. Record the actual retained archive checksum and source separately; checksum equality alone isn't publisher authentication. |
| Model | `Index-Translate-9B.Q4_K_M.gguf`, [publisher revision 645939fbab839a656f1bc39975a872bc8ad749f8](https://huggingface.co/IndexTeam/Index-Translate-9B-GGUF/tree/645939fbab839a656f1bc39975a872bc8ad749f8), selector `index:q4` | The app docs name the pinned revision and existing verification path. This note did not download the file or independently verify current possession, file bytes or redistribution rights. Save the applicable notices alongside approved bytes. |
| Runtime | [llama.cpp b13171](https://github.com/ggml-org/llama.cpp/releases/tag/b13171), build `88405c1af` per [pinned setup notes](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/local-models.md); record the exact OS-specific archive and runtime checksum, installed dependencies, driver and device | The Windows CUDA configuration is documented. A build tag or another platform's binary is not a restore record. No vision projector, image stack, or ASR needed for this task. |
| Input and checks | [Preview 15 development examples](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/docs/index-examples.json): `quick-budget` plus one controlled negation case below | Source fixtures verified at the release tag. Judge preservation of meaning and invariants, not verbatim equality or the model's rating of itself. |
| Evidence | Existing [local model tests](local-validation.md) and [network-isolated synthetic CLI script](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.15/scripts/test-offline.sh) | Separate evidence: a real translation on an installed runtime, and synthetic cases in a blocked-network namespace. Neither is a from-scratch restore of that exact real configuration. **Clean restore not yet run.** |

## Windows runtime preflight: CPU first, CUDA separately

If the exact Preview 15 archive, reviewed Index Q4 file, and b13171 Windows x64 CPU archive are already retained, do the first clean Windows restore with `UT_LLAMA_DEVICE=cpu`. Check the package and actual runtime placement; a successful CPU run proves recovery of the task, not performance or GPU compatibility. If that CPU kit is absent, record what's missing or use a separately documented retained lane. No auto-download or replacement.

The prior Windows report names b13171 and CUDA without identifying a toolkit variant. For a GPU repeat, inventory the matched runtime/DLL pair (or independently identify equivalent retained libraries), record the driver, verify the loaded device, and don't infer the toolkit from `llama-server.exe`. A clean guest with networking disabled and read-only material is one option if already available; test working loopback and blocked egress separately. A failure before model load could be a missing runtime dependency, not a model failure.

[Expected publisher digests](https://github.com/ggml-org/llama.cpp/attestations/79689881#subjects), not a list of files confirmed retained:

| Windows x64 artifact | Expected SHA-256 |
| --- | --- |
| `llama-b13171-bin-win-cpu-x64.zip` | `5d91f747a77f5418ba825ec7f6b7a51c31fdbada720a51ad6ba3c3982525fbef` |
| `llama-b13171-bin-win-cuda-12.4-x64.zip` | `eeb76673d161f9711eccc069628d922ed2e21447f9204908a8b51c48bf07207b` |
| `cudart-llama-bin-win-cuda-12.4-x64.zip` | `8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6` |
| `llama-b13171-bin-win-cuda-13.5-x64.zip` | `a3dda258640781774c571ad944708a854f8058970c5a64494c8e9af7d13b106a` |
| `cudart-llama-bin-win-cuda-13.5-x64.zip` | `c2bf4cc202bfbaaa7a0b75f5082457c3811326947bb216059b72839d844e9cba` |

## Procedure: use already retained, authorized files

1. Copy only the reviewed installer/archive, local runtime/licenses and exact compatible model file to a scratch destination from approved media. Save a clean checklist of dependency and driver prerequisites. No `latest` tag, no auto-pull, no third-party repository code, and no hosted provider key. If something is missing, stop with the named prerequisite; do not purchase or download it as part of this drill. Use an unprivileged test account with no pre-existing model cache and keep the existing app/vault untouched.
2. In a clean guest or equivalent verified containment, disallow outbound traffic for the app and its child processes while allowing loopback for the managed server. Use an independent known-good isolation check, record it, and start with an empty application DB and cache. A printed offline mode or local URL isn't proof. If isolation cannot be confirmed, report a local model run only, not an offline pass.
3. Follow the pinned local setup notes for `UT_LLAMA_SERVER`, `UT_INDEX_DIR` and the context/runtime flags. Use `translator doctor --verify-models --json` to confirm artifacts, then run the real `index:q4` backend twice, including a clean relaunch. Record exit code, model/representation/runtime versions, flags, model verification and actual output. Check that missing files stop the run without fetching anything using a disposable copy or missing path, without deleting the original. The synthetic offline script is a separate regression run, not a substitute for this step.
4. Validate the outputs with a bilingual reader or checkable invariants plus spot review:
   - **Known case:** “Review the budget of 125 euros.” Output is usable German and preserves 125 euros and the request to review.
   - **Negative control pair:** “Do not pay more than 15 euros.” and “Pay more than 15 euros.” Both preserve amount and currency; only the first retains the prohibition. Review meaning, not a single German cue word; do not treat a polished mistranslation as success. Keep these synthetic items distinct from any held-out product evaluation.
5. Reopen clean from the retained material, with the initial catalog unavailable, and repeat once. Record artifact and license hashes; isolation, OS/hardware, UTC timestamps; exact commands, inputs, outputs and interpretation; any unresolved dependency; and failures or incomplete controls. Report each stage separately: `pinned`, `retained`, `verified`, `real task`, `clean offline restore`. An unknown stays unknown. No raw customer material, private paths, keys, or wholesale chat export in a shareable receipt.

For custody/recovery use [ModelPrepper's existing offline drill](https://github.com/blisspixel/ModelPrepper/blob/main/docs/validation-drills.md#offline-task-and-restore) and its [readiness issue #29](https://github.com/blisspixel/ModelPrepper/issues/29); do not add a second vault or new schema in the translator. After this succeeds, the same pattern can carry a benign local research task: one permitted corpus plus sources, pinned retrieval/configuration and a small set of expected citations and abstentions. Compare outputs on the same fixed evidence, rather than assuming a different model is a drop-in replacement.
