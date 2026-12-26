---
name: universal-translator
description: Local-first, offline document, subtitle, audio, and localization translation via the `translator` CLI with surgical OOXML preservation, deterministic QA receipts, project-scoped TM/glossaries, portable presets, and zero network egress.
---

# Universal Translator CLI Skill

Use this skill whenever the user asks to inspect, translate, review, transcribe, diagnose hardware/runtimes, or evaluate local documents (`.docx`, `.pptx`, `.xlsx`, `.md`, `.html`, `.txt`, `.po`, `.xcstrings`, Android `strings.xml`, `.ftl`, `.mf2`, Flutter `.arb`, `.srt`, `.vtt`, `.ut-transcript.json`, plus structural `.pdf` inspection) or local audio (`.wav`, `.flac`, `.mp3`, `.m4a`, OGG Vorbis, plus Opus/video via explicit `--allow-ffmpeg`) using the local `translator` binary.

## Non-Negotiable Safety Rules

1. **Always inspect first:** Run `translator inspect <file> --json` before translating. It starts zero model workers and touches zero network interfaces, reporting format support, segment count, skipped parts, and blocking hazards (encrypted OLE2, tracked changes, macros, digital signatures, PDF structural inspection / reading-tier notice). Note: `inspect --json` exits with code `4` when blockers are present while emitting a single valid JSON `InspectReport` on stdout.
2. **Never silently overwrite:** Never pass `--collision overwrite` unless the user explicitly confirms replacing an existing output file. Default to `fail` or `--collision next-available`.
3. **Never download models silently:** If `translator` exits with code `3` (`MODEL_MISSING`), do **not** attempt to pull weights automatically. Run `translator doctor --json` or `translator models list --json` and ask the user which local model pack or loopback Ollama model to select or import.
4. **Never hide warnings or locators:** Always surface every entry in the JSON receipt's `warnings[]` array verbatim with its exact `locator.display` and `SCREAMING_SNAKE_CASE` warning code (e.g., `slide:1/shape:2/p:0`, `OVERFLOW_RISK`, `FORMULA_SKIPPED`, `UNMATCHED_PLACEHOLDER`, `GLOSSARY_MISSING`, `FORBIDDEN_TERM_HIT`, `INAUDIBLE_SPAN`, `PDF_FIDELITY_TIER`).
5. **Recover without rerunning inference.** Exit `5` can mean a collision or a lock. Check `translator jobs list --json`. For `awaiting_output_commit` use `translator jobs retry-save <job_id> --collision next-available --json`. For an interrupted job use `jobs resume` with the unchanged source. A changed source or staged digest requires investigation.
6. **Distinguish demos from actual results.** Specify a real installed backend and recognizer for real work. The defaults are synthetic. Use `translator detect <file> --to de --backend pack:<id>@<version> --json` to inspect evidence and pair support. `declared` records a manifest assertion only. Preserve the original if `lang` is `und` and the source is uncertain. Respect explicit source choices.
7. **Check the receipt.** Exit `0` can include `partial` or `completed_with_warnings`. Inspect locators, skipped parts and unchanged text. For review use `--no-tm` for a correction limited to one document. Preserve export restrictions in encounter and archive packets. Use `replay` only on explicit annotations for the matching media.

## Exit Codes

| Code | Meaning |
| --- | --- |
| `0` | Success (`OK`) |
| `1` | Internal / runtime error |
| `2` | Invalid CLI usage / arguments |
| `3` | Model missing or not installed (`MODEL_MISSING`) |
| `4` | Unsupported input, inspect blockers, or security refusal (`UNSUPPORTED`) |
| `5` | Output collision or Windows file lock (`COLLISION_OR_LOCKED`) |
| `6` | QA threshold / blocking invariant check failed (`QA_THRESHOLD`) |
| `130` | Cancelled cleanly (`CANCELLED`) |

## Standard Workflows

### 1. Device Capability Check & Portable Project Presets
```bash
translator doctor --json
translator preset init client-de.ut-preset.json --name "Client Formal DE" --project client-q3 --from en --to de --formality formal --glossary terms.tbx --json
translator preset validate client-de.ut-preset.json --json
```

### 2. Safe Document Translation (Inspect → Translate → Audit Receipt)
```bash
translator inspect report.docx --json
translator translate report.docx \
  --from auto --to de \
  --formality formal \
  --backend <pack:id|llama-server-gguf:path.gguf|llama-cli:path.gguf|ollama:model|fake> \
  --glossary terms.tbx \
  --project client-q3 \
  --collision next-available \
  --receipt --json
```
Or reuse a saved preset: `translator translate report.docx --preset client-de.ut-preset.json --collision next-available --receipt --json`.
Check `status`, `output_path`, `model.network_egress` (must be `"denied"`), `coverage` (`translated`, `reused_ice`, `reused_tm`, `skipped`, `suspicious`), and `warnings[]`.

### 3. Crash Resume and Locked-Save Recovery
```bash
translator jobs list --json
translator jobs resume <job_id> --json
translator jobs retry-save <job_id> --json
```

Choose only the recovery command that matches the inspected job state. Stop if the source or staged digest changed.

#### Permanent project deletion is separate

Never run `jobs purge` during recovery or to clear a lock. It removes project data from the selected database, including jobs, revisions, translation memory and glossaries. It does not guarantee secure/SSD erasure, and it leaves original source and exported files on disk untouched.

Bare `translator jobs purge <project_id>` (without an explicit confirmation mode) **refuses** (exit `2`) without modifying or creating a database. MCP mode (`mcp-serve`) exposes **no** purge or delete tool.

If deletion is separately requested by the user, follow the two-step scoped preview flow:
1. Inspect the exact target scope read-only first (refuses missing/wrong DB paths, missing projects, or symlinks):
   ```bash
   translator jobs purge <project_id> --preview [--db <path>] --json
   ```
   Review `preview` (removed counts, retained projects/jobs/original files, `consequences`, `undo_and_retention`, canonical `db_path`, `project_id`) and `confirm_token` (`scope_fingerprint`), and verify with the user what must be retained.
2. Execute only after fresh, explicit user confirmation bound to that exact `project_id`, DB path, and unmodified project state:
   - Scripted / non-interactive operator authorization using the fresh preview token:
     ```bash
     translator jobs purge <project_id> --confirm-token <scope_fingerprint> [--db <path>] --json
     ```
   - Human interactive terminal (requires a TTY; prompts for exact `<project_id>`):
     ```bash
     translator jobs purge <project_id> --confirm-interactive [--db <path>]
     ```
If the selected project or DB changes, or project state mutates after preview, the confirmation token is rejected cleanly with zero rows deleted. Stop at `--preview` whenever the target or impact is unclear.

### 4. Human Review, Zero-LLM Impact Preview, Invariant-Locked Polish & Clean Re-Export
Only segments explicitly approved via `review approve` (or `review import-xliff --approve-final` on `state="final"` units) enter the project's durable TM (`HumanApproved`):
```bash
translator review list rev:<job_id> --json
translator review impact rev:<job_id> --glossary terms-v2.tbx --formality formal --json
translator glossary diff terms-v1.tbx terms-v2.tbx --from en --to de --json
translator review approve rev:<job_id> <seg_id> --text "Verified target" --json
translator review retry rev:<job_id> <seg_id> --backend <spec> --feedback "Keep shorter" --json
translator review polish rev:<job_id> <seg_id> --backend <spec> --json
translator review reject-polish rev:<job_id> <seg_id> --json
translator review export-xliff rev:<job_id> --out review.xlf
translator review import-xliff rev:<job_id> review.xlf --approve-final --json
translator review export-doc rev:<job_id> --out report.reviewed.de.docx --json
```

### 5. Quick Text (Including Stdin Pipe) & Audio → Editable Transcript → Subtitles
```bash
echo "Review the budget ($1,250.50)." | translator text - --to de --formality formal --backend <spec> --out translated.txt --json

translator transcribe interview.wav --from en --asr <whisper-cli:model.bin|fake> --out interview.ut-transcript.json --json
# (User or editor fixes proper nouns in interview.ut-transcript.json; keep [inaudible] intact)
translator translate interview.ut-transcript.json --from en --to ja --backend <spec> --out interview.ja.vtt --json
```
Pure-Rust decoding handles `.wav`, `.flac`, `.mp3`, `.m4a`, and OGG Vorbis with zero external tools. Only pass `--allow-ffmpeg` if the user explicitly opts in for OGG Opus, HE-AAC, or video containers (`.mp4`/`.mkv`/`.webm`).

### 6. Offline Evaluation, Batch, Incremental Revision, PDF Overlay, Comedy, Multimodal Discovery, Completions & Confined MCP
```bash
translator eval run --backend <spec_a> --compare <spec_b> --cesa-out blind-eval.jsonl --json
translator detect report.docx --json
translator translate deck-v2.pptx --from auto --to de --revise-from rev:<v1_job_id> --glossary terms-v2.tbx --concurrency 4 --json
translator batch ./docs-in --to de --out-dir ./docs-out --recursive --concurrency 4 --json
translator pdf extract paper.pdf --json
translator pdf overlay paper.pdf --from en --to de --backend <spec> --concurrency 4 --out paper.overlay.html --json
translator pdf ocr-track paper.pdf --out paper.ocr-track.json --json
translator comedy check docs/examples/office-lights.utset --json
translator comedy diff before.txt after.txt --setup "手を振る" --dialogue --json
translator discover text corpus.txt --json
translator discover audio recording.wav --json
translator discover visual docs/eval/bank.png --json
translator discover bench --seeds 4 --export-artifacts ./solari-out --json
translator discover stress-bench --seeds 4 --export-artifacts ./vaelor-out --json
translator decipher cognates unknown-words.txt --known known-lexicon.json [--export-pack induced-pack.json] --json
translator langpack draft pack.json "<source text>" --to en --json
translator completions bash   # or zsh | fish | powershell
translator mcp-serve --allow-root ./allowed-workspace --backend <spec>
```
For `discover`, `decipher cognates`, and `langpack draft`: pass only bounded regular non-symlink files, inspect `abstained`, `is_speech_like`, and `abstention_reason` cleanly (noise and pure-sine controls abstain rather than hallucinating units or cognates), and never promote provisional cognate/discovery outputs or compositional SVO drafts into confirmed language packs or human-verified translations without explicit `langpack verify` checks and user confirmation.

MCP mode supports MCP `2026-07-28` (`server/discover`, `outputSchema`, `structuredContent`) and `2024-11-05` (`initialize`), strictly confines all file reads/writes inside `--allow-root` (blocking `..`, mixed-separator UNC paths, and symlink escapes with `PATH_CONFINEMENT_DENIED`), forbids file overwrite, requires `--backend <spec>` at server startup for any real local model backend (`ollama:`, `llama-cli:`, `llama-server-gguf:`, `pack:`), supports bounded `time_budget_ms` calls with `ut_resume_job` / `ut_cancel_job`, and emits `SYNTHETIC_BACKEND` in `warnings[]` whenever `execution_mode` is `deterministic_fake`.
