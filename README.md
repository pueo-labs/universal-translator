# Universal Translator

Translate an editable file into another language and get an editable copy back. Drop a Word document, PowerPoint deck or audio clip into a native desktop app, or pass its path to the same Rust engine from a terminal. The original stays untouched.

**Status:** Private research project. This repository contains a product plan, not a working translator.

## The experience

- **Files:** choose source (or detect it), target and optional glossary. Preview text that cannot be safely translated or may overflow. Save an editable translated copy beside the original, or choose an output folder.
- **Text:** paste text for a quick translation. Keep named terms, numbers, links and units; allow a glossary and side-by-side review.
- **Clips:** transcribe in the spoken language with timestamps, translate that transcript to the chosen target, and export text, SRT or WebVTT. Original and translated text remain separate. Spoken output with licensed or consented voices is a later, optional feature.
- **Desktop:** one native Rust app for macOS, Windows and Linux, with file drop and an equivalent keyboard flow. Show queue, model, local/remote status, progress, cancel, warnings and the output location. Exact OS/arch support is earned by package tests.

## Proposed commands

```text
translator inspect "Quarterly plan.docx" --json
translator translate "Quarterly plan.docx" --to de --out "Quarterly plan.de.docx"
translator transcribe "Interview.wav" --out interview.srt
translator translate "Interview.wav" --to ja --out interview.ja.vtt
```

Plain output for people; stable JSON for harnesses. Missing model or unsupported content returns an actionable result, not a prompt, implicit download, or cloud fallback in unattended mode.

## Boundaries

Rust first. Share the document and job engine across CLI and desktop; no Python runtime or mandatory service. Use a small number of maintained libraries for archive/XML, media decoding and desktop UI. Model backends are replaceable, explicit and local by default. No account, telemetry, API spend, network requests for work, or remote processing by default. No silent overwrite, full-document recreation, or claim that a valid package guarantees a visually good translation.

See [roadmap](ROADMAP.md). Existing tools can inform the design: Nemalo for source-bound reading, Scribe for local transcription workflows and Retonr for fidelity checks. None is a runtime dependency.
