# Audio Clips, Subtitles, Speech & Dubbing Architecture

Reviewed 2026-12-15. Deep engineering design for Wave 3 (local clip transcription, translated subtitles, intact timestamps) and later opt-in speech milestones (Wave 6 ONNX neural audio packs; Wave 8 consented TTS/dubbing and live two-way speech), honoring Universal Translator's **Rust-first, minimal-dependency, Python-free, offline-by-default** boundaries.

> **Current Implementation Status (`crates/ut-audio`):** Shipped today are Tier-1 pure-Rust decoding (`symphonia` + `hound` + custom mono 16 kHz linear resampler for WAV/FLAC/MP3/M4A/OGG Vorbis), explicit Tier-2 `--allow-ffmpeg` piping (`-protocol_whitelist file,pipe`), pure-Rust `EnergySpectralVad` behind the `VadEngine` trait, `whisper-cli:<model.bin>` ASR (`-mc 0`), honest `[inaudible]` protection (`INAUDIBLE_SPAN`), word-level speaker overlap joins (`assign_speakers_by_word_overlap`), editable `.ut-transcript.json`, script-aware Latin/CJK/Arabic BiDi SRT/WebVTT (`preserve-cues` & `resegment-turns`, `--bilingual`), and live `SubER` evaluation. ONNX neural packs (**Silero VAD v5**, Parakeet TDT / SenseVoice / Qwen3-ASR, CTC forced aligners, Sortformer/pyannote diarization, `rubato`/`libopus`, and "Compress for reading speed" diff passes) are **Wave 6** expansions below.

---

## 1. End-to-End Wave 3 Pipeline (Cascaded by Design)

```text
[Audio / Media Clip]
  ├─ Tier 1 (built-in pure Rust): symphonia (+ optional static BSD libopus) -> rubato FFT -> 16 kHz mono f32
  └─ Tier 2 (explicit opt-in): user/PATH ffmpeg pipe (never auto-downloaded) -> 16 kHz mono f32
        │
        ▼
[Silero VAD v5 (MIT, ort/sherpa-onnx, 1 CPU thread)] -> Original-timeline SpeechSpans + SilenceSpans
        │
        ▼
[Sandboxed Pluggable ASR Worker] (speech spans only; condition_on_previous_text = false)
  ├─ Broad ~99-lang baseline: whisper.cpp (large-v3-turbo, ASR ONLY!)
  ├─ Fast EU (25 langs, CC-BY-4.0): sherpa-onnx Parakeet TDT 0.6B v3 (INT8)
  └─ CJK / Multilingual: sherpa-onnx SenseVoiceSmall or Qwen3-ASR (Apache-2.0; Q8_0 audio encoder)
        │
        ▼
[Timestamps, Optional Diarization & Uncertainty Gate]
  ├─ Word timing: Native TDT / Whisper DTW / optional INT8 CTC Forced Aligner (wav2vec2/MMS via ort)
  ├─ Optional Diarization: Sortformer v2 (CC-BY-4.0, <=4 spk) or pyannote-seg-3.0 + 3D-Speaker (HF-gated)
  └─ Honest Markers: Speech energy w/ empty/rejected ASR -> explicit `[inaudible]`; low posterior -> Warning
        │
        ▼
[Canonical Editable Transcript IR] (audio-linked segments, word timings, speakers, silences, warnings)
  ├─ User fixes a proper noun once -> retranslates only affected utterances
  └─ Utterance Grouping -> Shared UT Text MT Engine (Wave 1 glossary, TM, placeholders, numeric QA!)
        │
        ▼
[Script-Aware Subtitle Layout & QA Engine]
  ├─ Target CPS/CPL profiles (Latin 42/20, JA 13/4, ZH 16/9-11, KO 16/12, AR 42/20 + Unicode Bidi)
  └─ Separate Source + Target SRT/WebVTT exports (+ explicit --bilingual mode & overflow warnings)
```

### Why Cascaded (`ASR → Editable Transcript → Text MT`) Beats Direct S2TT

1. **Arbitrary target language pairs without silent pivots:** Whisper direct translation only targets English, and **`whisper-large-v3-turbo` (pruned 4-layer decoder) breaks even X→EN translation**; NVIDIA Canary-1B-v2 is EN↔24 EU only; Index-Translate-Omni speech is ZH↔EN only. Cascading pairs any ASR language with any UT text MT target directly.
2. **Editable, source-bound review:** Users read and fix the verbatim source transcript beside the translation, click any segment to hear source audio, correct a name once, and retranslate only affected utterances.
3. **Shared glossary, placeholder & numeric QA:** Reuses Wave 1's exact glossary, DNT, formality, and numeric/entity verification engine rather than duplicating controls inside opaque audio LLMs.
4. **Clean error attribution:** Separates acoustic mishearing (ASR WER) from translation error (MT adequacy) and subtitle timing error (**SubER**).
5. **Code-switching mitigation:** Run per-VAD-chunk language detection where supported and allow per-segment source-language overrides in review, validated against a bilingual code-switched fixture.

---

## 2. Rust Audio Ingestion, Codec Boundaries & VAD

### Pure-Rust Tier 1 vs. External FFmpeg Tier 2

| Layer | Crate / Tool | Coverage | Real-World Limits |
|---|---|---|---|
| **Tier 1 — Built-in Pure Rust** | [`symphonia`](https://github.com/pdeljanov/Symphonia) + [`rubato`](https://github.com/HEnquist/rubato) + `hound` | WAV, FLAC, MP3, Vorbis, ALAC, AAC-LC, OGG, MP4/M4A/MOV, MKV/WebM; FFT resample to 16 kHz mono `f32`; zero C/LGPL burden | **No pure-Rust Opus decoder** in current `symphonia` (breaks `.ogg`/`.opus`/`.webm` voice notes unless pairing tiny BSD `libopus`); no HE-AAC, AC-3/E-AC-3, AMR, WMA, MPEG-TS (`.ts`), or RF64 >4 GB WAVs (`hound`). |
| **Tier 2 — Opt-in External `ffmpeg`** | User-installed / PATH `ffmpeg` invoked via pipe | Covers arbitrary video containers, multi-track selection, HE-AAC, AC-3, AMR, `.ts`, embedded subtitle inspection | **Never auto-download `ffmpeg`** and **never statically link LGPL/GPL FFmpeg** (breaks minimal deps and iOS static-linking hygiene). On unsupported codec without configured `ffmpeg`, return an exact actionable error. |

### Front-End VAD: Silero VAD v5 (MIT) vs. License Traps

- **Select [Silero VAD v5](https://github.com/snakers4/silero-vad) (MIT license):** Runs at <1 ms per 32 ms frame on **1 CPU thread** via `ort` or `sherpa-onnx`.
- **Reject [TEN VAD](https://github.com/TEN-framework/ten-vad):** Uses a non-OSI custom license with commercial/competitive restrictions incompatible with clean distribution.
- **Timeline preservation rule:** Use a conservative threshold (~0.20–0.30) with 150–300 ms padding so soft consonants are not clipped, map every speech span back onto **original media milliseconds**, and preserve silence intervals explicitly in the IR (`TranscriptUnitKind::Silence`).

---

## 3. Local ASR, Forced Alignment, Hallucination Control & Diarization

### Python-Free Local ASR Candidates (2025–2026)

| Model | Size / Runtime | Languages | License & Caveats | Fit |
|---|---|---|---|---|
| **Whisper `large-v3-turbo`** | 809M (~547 MB Q5_0) via [`whisper.cpp`](https://github.com/ggml-org/whisper.cpp) | ~99 (**ASR only!**) | MIT. **Run out-of-process** (2026 CVEs: `CVE-2026-150756`, `CVE-2026-110810`). | Broadest multilingual baseline; **never** invoke `task="translate"`. |
| **[NVIDIA Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)** | 600M (~600 MB INT8 ONNX) via [`sherpa-onnx`](https://github.com/k2-fsa/sherpa-onnx) | 25 European langs | **CC-BY-4.0** (attribution) | Very fast on CPU, native word timestamps, transducer blank token strongly resists silence hallucinations. No CJK/Arabic/Indic. |
| **[Qwen3-ASR 0.6B / 1.7B](https://huggingface.co/Qwen/Qwen3-ASR-1.7B)** | GGUF | 52 langs & dialects | **Apache-2.0** | Strong multilingual/CJK + Apache-2.0 `Qwen3-ForcedAligner-0.6B`. **Quant trap:** keep audio encoder at `Q8_0`/FP16 to prevent empty-output collapse. |
| **[SenseVoiceSmall](https://github.com/FunAudioLLM/SenseVoice)** | ~234M INT8 ONNX via `sherpa-onnx` | Core 5 (ZH, Yue, EN, JA, KO) | MIT code / FunASR Model License | Ultra-fast non-autoregressive CJK+EN; needs CTC/aligner for tight timestamps. |
| **[Moonshine](https://arxiv.org/abs/2410.15608)** | 27M–62M ONNX | EN + v2 multilingual | **Trap:** MIT for EN/streaming, **non-commercial** on legacy non-EN weights | Edge EN streaming only, not general multilingual batch. |
| **SeamlessM4T v2** | 2.3B | ~100 | **CC-BY-NC-4.0 (disqualified)** | Non-commercial license + PyTorch-centric stack. |

**ASR hotword / glossary trap:** Whisper's `initial_prompt` has a **224-token ceiling**, ignores imperative rules, and hallucinates if stuffed with raw term lists; format as concise natural prose or prefer `sherpa-onnx` transducer Aho-Corasick hotwords where supported.

### Hallucination Control & Honest `[inaudible]` Marking

[Koenecke et al. (ACM FAccT 2024, *"Careless Whisper"*)](https://arxiv.org/abs/2402.08021) documented fabricated, often harmful Whisper hallucinations concentrated in non-vocal pauses; [Wang et al. (Interspeech 2025, *"Calm-Whisper"*)](https://arxiv.org/abs/2505.12969) traced >75% of non-speech hallucinations to just 3 decoder self-attention heads.

**Mandatory Wave 3 guardrails:**
1. Run Silero VAD v5 first so silence and steady HVAC/room hum never enter Whisper.
2. Disable cross-chunk conditioning by default (`condition_on_previous_text = false` / `-mc 0`) and enforce gzip entropy + logprob rejection thresholds.
3. **Explicit `[inaudible]` emission (not silent omission):** When VAD detects active speech energy (≥ 400 ms) but ASR returns empty, trips repetition/entropy filters, or fails low-logprob hallucination checks, emit a timestamped `[inaudible]` placeholder segment with `WarningCode::InaudibleSpan` (`"INAUDIBLE_SPAN"`) linked to source playback.
4. **Protect uncertainty tags through MT:** Pass `[inaudible]`, `[music]`, and `[overlap]` as protected `<ph>` tokens so the text translator never rewrites or deletes them.
5. **Forced alignment:** Use native timestamps for Parakeet TDT; for Whisper, ship DTW as baseline (matching model-specific head presets) and support an optional **INT8 CTC Forced Aligner** (`wav2vec2`/MMS via `ort`) when tighter word bounds or post-edit re-alignment are needed.

### Opt-In Local Speaker Diarization

- Keep diarization **opt-in** (extra compute, RAM, and model pack).
- **`sherpa-onnx` / `pyannote-rs` (`pyannote-segmentation-3.0` + 3D-Speaker/WeSpeaker):** MIT code, arbitrary speaker count, fast INT8 CPU clustering, **but `pyannote/segmentation-3.0` is Hugging Face gated** (requires manual acceptance — check redistribution terms).
- **[NVIDIA Streaming Sortformer v2](https://huggingface.co/nvidia/diar_streaming_sortformer_4spk-v2):** Clean **CC-BY-4.0** (note: v2.1 moved to NVIDIA Open Model License), streaming-capable, no clustering step, capped at 4 speakers.
- **Word-level speaker join:** Assign speakers by majority overlap against **word-level timestamps** (never coarse 15 s segments), split cues cleanly at speaker turns, and surface multi-label overlaps as `[overlap]` warnings or dual-speaker `- ` lines.

---

## 4. Script-Aware Subtitle Engineering & Translation Timing

### Do Not Hardcode Latin 42 CPL / 20 CPS

Per [Netflix Timed Text Style Guides](https://partnerhelp.netflixstudios.com/hc/en-us/sections/203565508-Timed-Text-Style-Guides) and [BBC Subtitle Guidelines](https://bbc.github.io/subtitle-guidelines/), measure **Unicode grapheme clusters with East-Asian width weights** (excluding markup tags), never UTF-8 byte lengths:

| Script / Language | Max Lines | Max CPL | Max CPS (Adult / Kids) | Key Rules |
|---|---|---|---|---|
| **Latin (Netflix / EBU)** | 2 | 42 (BBC: 37) | 20 / 17 (EBU: 15–17 base) | Min duration 833 ms, max 7.0 s, min gap ~83 ms; syntactic line breaks, bottom-heavy pyramid |
| **Japanese** | 2 | 13 (horiz.) / 11 (vert.) | **4 CPS** | Full-width = 1.0, half-width = 0.5; `<ruby><rt>` for rare kanji |
| **Chinese (Simp./Trad.)** | 2 | 16 (max 18) | **9–11** / 9 CPS | No Latin spaces; balanced line breaks |
| **Korean** | 2 | 16 | **12 CPS** | Latin/spaces count as 0.5 char |
| **Arabic (RTL)** | 2 | 42 | 20 / 17 CPS | Emit Unicode BiDi isolates (`U+2067` RLI / `U+2066` LRI / `U+2069` PDI) around mixed LTR numbers/names in both SRT & WebVTT |

### Solving Subtitle Expansion, Reordering & Player Reality

- **Translate whole utterances, then re-segment:** Translating isolated subtitle cues breaks SVO↔SOV word order across cue splits. Group contiguous same-speaker words into complete sentences (bounded by speaker turns, pauses > ~700 ms, terminal punctuation), translate with UT's text MT engine, and re-segment inside the utterance's original time envelope (respecting internal pauses > ~500 ms).
- **Direct SRT/WebVTT file translation (Wave 4, no audio):** Offer explicit `preserve-cues` (exact original timestamps + overflow warnings) vs. `resegment-turns` (merge sentences within speaker/pause bounds, translate, re-split).
- **Treat CPS/CPL overflow like PPTX box overflow:** Never silently drop words or invent timestamps. Emit `ReadingSpeedExceeded` / `LineLengthExceeded` warnings with click-to-jump; offer an opt-in **"Compress for reading speed"** diff pass that the user accepts or rejects.
- **Export & player caveats:** Default to **separate source and target files** (`clip.en.vtt` + `clip.ja.vtt`), plus an explicit `--bilingual` mode that warns on line-limit doubling. Because VLC and many hardware players strip WebVTT `STYLE` blocks and `<v>` voice tags, never rely solely on CSS color for speaker labels (provide `- ` plain-text fallback).
- **Evaluation metric:** Score subtitle pipelines with **[SubER (Subtitle Edit Rate)](https://arxiv.org/abs/2205.05805)** alongside separate ASR WER and MT adequacy metrics.

---

## 5. Later Opt-In Milestones: Consented TTS, Dubbing & Live Two-Way Speech

### Local TTS License Landmines & Provenance

| TTS Candidate | Footprint / Runtime | License & Hidden Traps | Verdict |
|---|---|---|---|
| **[Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M)** | 82M ONNX (`sherpa-onnx` / `ort`), stock voices only | Weights **Apache-2.0**, **BUT default G2P pulls `espeak-ng` (GPL-3.0)!** | **Strongest first stock-voice candidate** *only* with permissive G2P (or external user `espeak-ng` boundary). Stock-only avoids unconsented cloning risk. |
| **Piper (`piper1-gpl`)** | 15–60M VITS ONNX | **Moved to GPL-3.0** + `espeak-ng` GPL-3.0 + mixed per-voice licenses | Avoid bundling in permissively licensed builds. |
| **F5-TTS / Fish Speech / KittenTTS 2** | Heavy / cloning | **CC-BY-NC** (official F5-TTS, Fish) or custom revenue-capped community terms | **Disqualified** from default distribution. |
| **Chatterbox / CosyVoice** | 0.5B+ PyTorch-first | MIT (Chatterbox, unmaintained) / Apache-2.0 (CosyVoice) | Heavy for local Rust CPU; keep voice cloning out of early waves. |

**Mandatory provenance & timing rules for any future spoken output:**
- Label every synthesized output in three layers: (1) visible UI/receipt/filename badge, (2) cryptographic **[C2PA manifest via `c2pa-rs`](https://github.com/contentauth/c2pa-rs)** (`ai_generated`, model ID, stock/consented voice flag), and (3) optional in-band **MIT [Meta AudioSeal](https://github.com/facebookresearch/audioseal)** watermark.
- Any future consented dubbing requires an explicit local consent attestation bound to the reference clip (zero cross-project voiceprint storage), **isochronous duration budgeting** ([IsoChronoMeter](https://arxiv.org/abs/2410.11127), [LSST+LABS](https://arxiv.org/abs/2506.00740)), bounded TTS rate scaling (`0.85×–1.18×`), and `DubbingTimingOverflow` warnings when meaning cannot fit naturally.

### Six Hard Barriers Before Live Two-Way Local Speech (Wave 5+)

1. **Streaming endpointing:** Fixed silence timeouts either clip pauses or kill conversational turn-taking; requires streaming transducers + end-of-turn prediction.
2. **SOV↔SVO lag vs. revision flicker:** Early emission causes screen flicker and **cannot be retracted once spoken aloud**; spoken output must wait for stable clauses (~1.5–3.5 s lag).
3. **Acoustic Echo Cancellation (AEC) & barge-in:** Open laptop speakers create infinite self-translation loops without 10 ms-frame AEC (candidate: pure-Rust WebRTC AEC3 ports `aec3`/`sonora` + `cpal` duplex sync).
4. **Short-utterance LID misfires:** `"Sí"`/`"No"`/`"Okay"` break hands-free room-mic auto-switching; start with explicit two-button push-to-talk / per-side language assignment.
5. **5-stage concurrent contention:** Real-time audio callback (`cpal`+AEC) + VAD + streaming ASR + local MT LLM + TTS fight for unified memory bandwidth unless isolated with lock-free ring buffers.
6. **Laptop thermals & battery:** Sustained neural inference throttles laptops within minutes; requires VAD/PTT idle gating and measured sustained real-time factor (`RTF < 1.0`) per hardware class.

---

## References

- Rust Audio & VAD: `symphonia` (https://github.com/pdeljanov/Symphonia), `rubato` (https://github.com/HEnquist/rubato), Silero VAD (https://github.com/snakers4/silero-vad), TEN VAD license note (https://github.com/TEN-framework/ten-vad)
- ASR & Diarization: `whisper.cpp` (https://github.com/ggml-org/whisper.cpp), `sherpa-onnx` (https://github.com/k2-fsa/sherpa-onnx), Parakeet TDT v3 (https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3), Qwen3-ASR (https://huggingface.co/Qwen/Qwen3-ASR-1.7B), Sortformer v2 (https://huggingface.co/nvidia/diar_streaming_sortformer_4spk-v2)
- Hallucinations & Subtitles: Careless Whisper (https://arxiv.org/abs/2402.08021), Calm-Whisper (https://arxiv.org/abs/2505.12969), SubER (https://arxiv.org/abs/2205.05805), Netflix Timed Text Guides (https://partnerhelp.netflixstudios.com/hc/en-us/sections/203565508-Timed-Text-Style-Guides), BBC Subtitle Guidelines (https://bbc.github.io/subtitle-guidelines/), W3C WebVTT (https://www.w3.org/TR/webvtt/)
- Provenance & Isochrony: `c2pa-rs` (https://github.com/contentauth/c2pa-rs), Meta AudioSeal (https://github.com/facebookresearch/audioseal), IsoChronoMeter (https://arxiv.org/abs/2410.11127), LSST+LABS (https://arxiv.org/abs/2506.00740)
