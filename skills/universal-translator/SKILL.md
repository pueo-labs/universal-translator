---
name: universal-translator
description: Local-first, offline document, subtitle, audio, and localization translation via the `translator` CLI with surgical OOXML preservation, deterministic QA receipts, project-scoped TM/glossaries, and zero network egress.
---

# Universal Translator CLI Skill

Use this skill whenever the user asks to inspect, translate, review, transcribe, or evaluate local documents (`.docx`, `.pptx`, `.xlsx`, `.md`, `.html`, `.po`, `.xcstrings`, Android `strings.xml`, `.ftl`, `.srt`, `.vtt`) or local audio (`.wav`, `.flac`, `.mp3`, `.m4a`, `.ogg`) using the local `translator` binary.

## Non-Negotiable Safety Rules

1. **Always inspect first:** Run `translator inspect <file> --json` before translating. It starts zero model workers and touches zero network interfaces, reporting format support, segment count, skipped parts, and blocking hazards (encrypted OLE2, tracked changes, macros, digital signatures, PDF reading-tier notice).
2. **Never silently overwrite:** Never pass `--collision overwrite` unless the user explicitly confirms replacing an existing output file. Default to `fail` or `--collision next-available`.
3. **Never download models silently:** If `translator` exits with code `4` (`MODEL_NOT_INSTALLED`), do **not** attempt to pull weights automatically. Run `translator models list --json` (or `ollama list` if using local Ollama) and ask the user which local model pack to import or select.
4. **Never hide warnings or locators:** Always surface every entry in the JSON receipt's `warnings[]` array verbatim with its exact `locator.display` (e.g., `slide:1/shape:2/p:0`, `OverflowRisk`, `FormulaSkipped`, `UnmatchedPlaceholder`, `PossibleMissingTerm`, `InaudibleSegment`).
5. **Respect Windows file locks:** If `translator` exits with `OUTPUT_FILE_LOCKED`, the completed translation is safely preserved in `.ut-tmp`! Ask the user to close the locked file in Word/PowerPoint/Excel and run `translator jobs retry-save <job_id>` — never re-run inference unnecessarily.

## Standard Workflows

### 1. Safe Document Translation (Inspect → Translate → Audit Receipt)
```bash
translator inspect report.docx --json
translator translate report.docx \
  --from en --to de \
  --backend <pack:id|llama-cli:path.gguf|ollama:model|fake> \
  --glossary terms.tbx \
  --project client-q3 \
  --collision next-available \
  --receipt --json
```
Check `status`, `output_path`, `model.network_egress` (must be `"denied"`), `coverage` (`translated`, `reused_ice`, `reused_tm`, `skipped`, `suspicious`), and `warnings[]`.

### 2. Crash Resume & Locked-Save Recovery
```bash
translator jobs list --json
translator jobs resume <job_id> --json
translator jobs retry-save <job_id> --json
```

### 3. Human Review, Project TM, Invariant-Locked Polish & Clean Re-Export
Only segments explicitly approved via `review approve` enter the project's durable TM (`HumanApproved`):
```bash
translator review list rev:<job_id> --json
translator review approve rev:<job_id> <seg_id> --text "Verified target" --json
translator review retry rev:<job_id> <seg_id> --backend <spec> --feedback "Keep shorter" --json
translator review polish rev:<job_id> <seg_id> --backend <spec> --json
translator review reject-polish rev:<job_id> <seg_id> --json
translator review export-xliff rev:<job_id> --out review.xlf
translator review import-xliff rev:<job_id> review.xlf --approve-final --json
translator review export-doc rev:<job_id> --out report.reviewed.de.docx --json
```

### 4. Audio Transcription → Editable Transcript → Subtitles
Prefer editing misheard proper nouns once in `.ut-transcript.json` before translating into target subtitles:
```bash
translator transcribe interview.wav --from en --asr <whisper-cli:model.bin|fake> --out interview.ut-transcript.json --json
# (User or editor fixes proper nouns in interview.ut-transcript.json; keep [inaudible] intact)
translator translate interview.ut-transcript.json --from en --to ja --backend <spec> --out interview.ja.vtt --json
```
Note: Pure-Rust decoding handles `.wav`, `.flac`, `.mp3`, and `.m4a` with zero external tools. Only pass `--allow-ffmpeg` if the user explicitly opts in for Opus/HE-AAC/video containers.

### 5. Offline Evaluation & Model Comparison
```bash
translator eval run --backend <spec_a> --compare <spec_b> --cesa-out blind-eval.jsonl --json
```
Produces a 7-axis non-composite scorecard, `B = 10,000` document-cluster paired bootstrap CI & p-value, and randomized blind WMT24–26 cESA JSONL + unblinding key.

### 6. Language Auto-Detect, Incremental Revision, Batch & Confined MCP
```bash
translator detect report.docx --json
translator translate deck-v2.pptx --from auto --to de --revise-from rev:<v1_job_id> --glossary terms-v2.tbx --json
translator batch ./docs-in --to de --out-dir ./docs-out --recursive --json
translator mcp-serve --allow-root ./allowed-workspace
```
MCP mode strictly confines all file reads/writes inside `--allow-root` (blocking `..` and symlink escapes with `PATH_CONFINEMENT_DENIED`) and forbids file overwrite.
