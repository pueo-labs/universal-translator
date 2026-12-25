# Core Architecture & 10× Leverage Roadmap Research (2026)

[Overview](../README.md) · [Product Vision](../VISION.md) · [Roadmap](../ROADMAP.md) · [Delivery Waves](delivery-waves.md)

## 1. What Universal Translator Is at Its Core

Across documents, speech/captions, images/video regions, unknown-script fieldwork, Japanese comedy rehearsal, and the Pi-inspired agentic harness, Universal Translator is **not** a thin API wrapper around a single language model. Its core invariant is a unified Rust architectural loop with four properties:

1. **Source-Anchored Intermediate Representation (IR):** Inputs parse into immutable source digests + localized editable units (`SegmentIr`, OOXML byte spans, timed caption cues, visual text bounding boxes, PDF/layout spans, fieldwork transcription citations) so the untouched original never moves.
2. **Epistemic Provenance & Isolation:** Every claim retains *where it came from* and *who confirmed it* (`user_approved`, `partner_confirmed`, `observed`, `web_untrusted`), separated across bitemporal SQLite TKG scopes (`project:<id>`, `comedy:<audience>`, `encounter:<partner>`) and protected by Paranoid zero-logging (`--ephemeral`) and CaMeL document-taint gates.
3. **Neuro-Symbolic Verification & Surgical Repair:** Fluent LLM output is checked by deterministic multilingual verifiers (numbers, currencies, units, inline tags, propositional argument/amount/contrast/time bindings, eight-language deontic/epistemic modality, callback integrity, selective caption undo conflicts). Any targeted revision repairs only broken constraints without discarding already-approved work.
4. **Zero-Surveillance Local Agency:** Local inference stays isolated out-of-process (`ut-worker`), core libraries link zero HTTP/TLS/async runtimes, and optional web lookups remain strictly opt-in, host-allowlisted, and fenced.

---

## 2. Six 10× Leverage Axes Grounded in 2025–2026 Research

### Axis 1 — Neuro-Symbolic Verifier-Guided Self-Repair & Selective Test-Time Scaling
- **Research signal (WMT25/26 DocMT & Test-Time Scaling, TRIVE, STEINS):** Single-pass greedy translation misses cross-clause bindings, entity preservation, and register constraints even on large open-weight models, while naive $N$-sample MBR reranking wastes compute and risks proxy gaming. Structured verification (`check_segment_qa`, propositional bindings) followed by concise counter-evidence repair directives (`1–2` bounded repair passes) that accept a candidate *only* when deterministic violations decrease converts local 7B–14B models into reliable translators without unconditional Best-of-$N$ latency.
- **Measured gap addressed:** On `docs/eval/twins-sealed.json`, Preview 19 caught `123/168` adversarial corruptions cleanly and Wave 5 unified clause-pair bindings raised blind detection to **`141/168`** (`0` correct-translation false alarms, `role 21/21`, `entity 15/21`), leaving `27/168` sealed cases open alongside real-model verifier-guided repair ablations ([Issue #15](https://github.com/pueo-labs/universal-translator/issues/15), [Issue #2](https://github.com/pueo-labs/universal-translator/issues/2)).

### Axis 2 — Document-Level Discourse Coherence via Scoped Bitemporal TKG
- **Research signal (WMT25/26 Document-Level MT, ContraPro, MT-GenEval):** WMT25 moved evaluation to multi-paragraph full documents because sentence-level metrics blind systems to pronoun antecedent drift, character gender consistency, and cross-slide terminology inconsistency (`Platform` rendered as *Plattform* on Slide 1 and *Gleis* on Slide 4).
- **10× synthesis:** Combine document-wide `DiscourseTracker` scans with scoped SQLite TKG term locking (`project:<id>`) so cross-segment entity/term consistency travels automatically through worker context and agentic `/discourse` checks ([Issue #15](https://github.com/pueo-labs/universal-translator/issues/15), [Issue #1](https://github.com/pueo-labs/universal-translator/issues/1)).

### Axis 3 — Layout-Preserving Local PDF Text-Span IR & Bilingual Overlay Export
- **Research signal (BabelDOC, MinerU, PDFMathTranslate):** Modern local PDF translation separates geometric reading-order extraction (columns, tables, headers/footers, inline equations) from local translation, preserving formula spans cleanly and re-typesetting text into bounding boxes or side-by-side overlays without falsifying lossless round-trip editability.
- **10× synthesis:** Extend Universal Translator's existing structural PDF inspector (`ut-formats`) with coordinate-anchored selectable text-span IR, deterministic overflow/equation guards, and bilingual HTML/annotation overlay exports, keeping scanned/OCR pages explicitly separated under VLM/OCR review ([Issue #16](https://github.com/pueo-labs/universal-translator/issues/16), [Issue #9](https://github.com/pueo-labs/universal-translator/issues/9)).

### Axis 4 — Syntax-Aware Unsegmented SimulST & Barge-In Voice Repair
- **Research signal (IWSLT 2025/2026 SASST, StreamSpeech, LocalAgreement):** Combining causal sliding encoders with syntax-boundary read/write triggers (`SASST`) and stability depth `n` prevents word-order thrashing across SVO→SOV pairs (`en -> de/ja`), while Continuous Capture + Barge-In must suppress TTS echo cleanly.
- **10× synthesis:** Pair Preview 19's three-objective Pareto latency/erasure sweep (`--sweep`) with clause-boundary trigger rules and live OS audio loopback cancellation tests ([Issue #10](https://github.com/pueo-labs/universal-translator/issues/10), [Issue #7](https://github.com/pueo-labs/universal-translator/issues/7)).

### Axis 5 — Executable Code-Augmented Grammar Books & Active EIG Discovery
- **Research signal (ACL *Code-Augmented Grammar Books* + active learning):** Representing descriptive morphological rules as executable functions (`apply(stem)` / `verify_rules`) rather than loose prose enables deterministic testing against positive/negative evidence and systematic falsification queries alongside open-world Bayesian Experimental Design (`H_other`).
- **10× synthesis:** Compile Preview 20's induced affix patterns (`crates/ut-engine/src/patterns.rs`) into testable `ExecutableRule` transforms that surface exact counterexamples and propose highest-information falsification stems for `#5` and `#3`.

### Axis 6 — Performer-Grade Japanese Prosody, Homograph/Mora Lints & OS Worker Sandboxing
- **Research signal (COMPASS EMNLP 2026, `#13`, Threat Model §4):** Scripted comedy fails on TTS homograph traps (e.g., `十分` read as *jūbun* vs. *juppun*) and breathless multi-clause deliveries long before audio reaches an audience. On security, true local-first trust requires tightening kernel-enforced zero-egress sandboxes (Linux `seccomp-bpf` + Landlock, macOS App Sandbox entitlements, Windows AppContainer) paired with Preview 20's CaMeL taint gate and Paranoid zero-logging ([Issue #17](https://github.com/pueo-labs/universal-translator/issues/17), [Issue #13](https://github.com/pueo-labs/universal-translator/issues/13)).

---

## 3. Execution Waves

1. **Wave 1 (Preview 21, shipped):** General `entity`/`time_swap`/`nl` transfer bindings (`#15`/`#2`), `verifier_guided_repair` + `DiscourseTracker` (`/discourse`, `#15`), 16-trap Japanese homograph reading-trap + breath-mora lints (`#13`), and compiled executable morphology rules (`#5`/`#3`).
2. **Wave 2 (Preview 22, shipped):** Coordinate-anchored local PDF text-span IR, math/code preservation, bilingual side-by-side HTML overlay exporter (`#16`), syntax-aware SimulST trigger comparison (`--syntax-compare`, `#10`), and honest worker sandbox audits + zero-disk `--ephemeral` E2E proof (`#17`).
3. **Wave 3 & Polish (Previews 23–24, shipped):** Linux `seccomp-bpf` offline socket denial, Unix `RLIMIT_CORE=0`, Windows Job UI limits, `--sandbox-canary` + `doctor` isolation reporting (`#17`), live `/repair` + harness auto-repair + redacted document `DiscourseTracker` checks in `translate_file` (`#15`), Type0 `/ToUnicode` PDF CMap decoding + `translator pdf ocr-track` scanned-page manifests (`#16`/`#9`), TUI `/clear` memory scrubbing, canonical PDF `SAME_PATH` refusal, and bounded chunked-lookup termination.
4. **Wave 4 (Main — #19, #20, #21, #22, #23):** Deterministic QA parity, strict printf/brace placeholder masking, Past-K acceptance gating, and Markdown structural parity across all 11 README formats + PDF overlays (`#19`); warm managed `llama-server-gguf:` routing for `pack:` with end-of-job SHA-256 checks + shared `SharedBatchWorker` reuse (`#20`); bounded sanitized context packets across generic and specialist routes (`#21`); resumable MCP `2026-07-28` (`server/discover`, `outputSchema`, `structuredContent`, `SYNTHETIC_BACKEND`, `ut_resume_job`, `ut_cancel_job`, `#22`); plus daily Dependabot (`#23`).
5. **Wave 5 (Main — #15, #2, #19):** General clause-pair bindings + Spanish negation fixes raising blind `twins-sealed` detection from `123/168` to **`141/168`** (`role 21/21`, `entity 15/21`, `0` good FA, `3` harmless FA) paired with universal 1-attempt strictly monotonic verifier-guided repair (`fake:repair-on-retry` E2E proof across all documented formats).
6. **Wave 6 (Main — #20, #16, #7):** Bounded `TranslateMany` worker IPC (`1..=8` concurrency, `UT_LLAMA_PARALLEL`), `--concurrency` CLI flag, context-aware PDF overlays (section heading, next-source lookahead, past context), and OOXML/TXT/subtitle worker prewarm.
7. **Wave 7 (Main — #17):** Pure-`libc` Linux Landlock LSM filesystem confinement alongside `seccomp-bpf` (`LLVM_PROFILE_FILE`-aware), Windows Job `ActiveProcessLimit = 4`, and `fs_write_denied` sandbox canary verification.
8. **Wave 8 (Main — #13, #16):** Comedy expansion to 36 Japanese homograph traps, `MISSING_PRE_PUNCHLINE_PAUSE`, `CUMULATIVE_BREATH_OVERLOAD`, and `ComedyDiffReport` pause ratio / `pace_summary`; plus PDF IR 2.0 Form XObject recursion (depth/cycle bounded), wrapped prose merging + soft ASCII de-hyphenation, and warning-annotated zero-script overlays (`render_bilingual_overlay_html_with_warnings`).
9. **Remaining Open Hardware, Kernel & Human Trials:** macOS App Sandbox entitlements, Windows `AppContainer`, scanned-PDF local VLM/OCR execution (`#16`), real `llama.cpp` b13171 throughput/concurrency and specialist context ablations (`#2`, `#7`, `#20`, `#21`), external MCP SDK v2.4.1 / Kilo reach tests (`#22`), continuous microphone capture & speaker interruption (`#10`, `#14`), remaining `27/168` sealed-split adversarial checks (`#2`, `#15`), and human Japanese comedy listener & assistive screen-reader evaluations (`#6`, `#11`, `#13`).
