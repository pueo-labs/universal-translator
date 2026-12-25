# Evaluation Methodology, "DeepL-Class Quality" Proof & Local-First Threat Model

## Unreleased (main): Waves 4–8 (QA parity, bindings + repair, concurrency, Landlock/Job hardening, PDF IR & comedy prosody)

- **Post-Translation QA Parity & Monotonic Self-Repair (`crates/ut-formats`, `crates/ut-engine`):** All localization (`.po`, `.xcstrings`, Android `.xml`, `.ftl`, `.mf2`, `.arb`), Markdown, HTML, subtitle (`.srt`/`.vtt`), transcript, OOXML, and `translator pdf overlay` routes run `evaluate_wire_segment` (`check_segment_qa` + strict `<xN/>` placeholder token validation), gate `Past-K` updates strictly on segment acceptance, enforce `pulldown-cmark` non-text structural skeleton parity on Markdown, and execute bounded 1-attempt strictly monotonic verifier-guided repair (`fake:repair-on-retry` deterministic E2E proof).
- **Blind Sealed Twin Checks Upgrade (`crates/ut-core/src/{bindings,qa}.rs`):** Unified clause-pair temporal/entity/role bindings, localized clock and month-day range matchers, diacritic-folded/exonym/kanji entity linking, directional place preservation, Spanish negation/restriction count fixes, and Dutch/English transfer verb coverage raised blind `docs/eval/twins-sealed.json` detection from `123/168` to **`141/168`** (`role 18->21/21`, `entity 0->15/21`) with **`0` good false alarms** and **`3` harmless rewording false alarms** (`twins-dev`: `168/168`, `0` false alarms).
- **Bounded Worker Concurrency & Context-Aware Overlays (`crates/ut-model-ipc`, `crates/ut-engine`, `crates/ut-cli`):** Added bounded `TranslateMany` worker IPC and `--concurrency <1..=8>` (`UT_LLAMA_PARALLEL`), deterministic ordering with multi-worker speedup tests, heading/next-source/past-context on `pdf overlay`, OOXML/TXT/subtitle worker prewarm, Form XObject extraction with cycle/depth bounds, wrapped prose merging + soft ASCII de-hyphenation, and zero-script warning-annotated HTML overlays (`render_bilingual_overlay_html_with_warnings`).
- **Specialist Context Sanitization & Warm Batch Isolation:** Generic routes continue to fence context inside per-attempt 128-bit FATH `<ctx_nonce>` delimiters; specialist prompts (`index::text_prompt` and `hy_prompt`) explicitly sanitize context strings via `sanitize_specialist_context` under a bounded 1,200-character budget. Warm `pack:` `llama-server-gguf:` jobs re-verify GGUF SHA-256 at both start and end (`MODEL_DIGEST_MISMATCH`), and `run_batch` proves zero cross-file canary leakage across a 5-format batch sharing one warm worker.
- **Linux Landlock LSM, Windows Job ActiveProcessLimit & MCP `2026-07-28` (`crates/ut-model-ipc/src/{sandbox,supervisor}.rs`, `crates/ut-cli/src/mcp.rs`):** On Linux, offline workers now install pure-`libc` Landlock ABI v1+ filesystem confinement (read-only system/model paths, R/W `/dev/null` only; skipped under `LLVM_PROFILE_FILE` coverage instrumentation) alongside `seccomp-bpf`; Windows Job Objects add `JOB_OBJECT_LIMIT_ACTIVE_PROCESS` (`ActiveProcessLimit = 4`); `translator __worker --sandbox-canary` probes `fs_write_denied`; MCP adds `server/discover` (`2026-07-28`), `outputSchema`, `structuredContent`, `ut_resume_job` backend verification, and `SYNTHETIC_BACKEND` warnings.
- **Comedy Homograph & Ma Pacing Coverage (`crates/ut-engine/src/comedy.rs`):** Expanded offline trap linting from 16 to 36 Japanese stage/TTS homographs, added `MISSING_PRE_PUNCHLINE_PAUSE` and `CUMULATIVE_BREATH_OVERLOAD`, and added pause ratio % + `pace_summary` to `ComedyDiffReport`.

## Preview 24 bug-hunt, security & QoL polish

Completing Waves 1–3 with a dedicated bug/security pass and QoL refinements:
- **TUI `/clear` Transcript Zeroing (`crates/ut-cli/src/tui.rs`):** `/clear` scrubs and zeroes every transcript line buffer before clearing the display so cleared/ephemeral text does not persist in terminal memory.
- **Canonical PDF Path & Chunked Lookup Defenses:** `translator pdf` validates `SAME_PATH` against non-canonical paths (e.g. `./file.pdf`) and refuses symlink targets before committing (`crates/ut-cli/src/main.rs`), `extract_page_font_cmaps` deduplicates repeated `/ToUnicode` stream decoding per page (`crates/ut-formats/src/pdf.rs`), and `hardened_https_fetch` kills `curl` immediately on `>= 1 MiB + 512 B` responses instead of waiting on stalled chunked transfers (`crates/ut-cli/src/agent.rs`).
- **Doctor & Home QoL Polish:** `translator doctor` and desktop Doctor summaries surface worker isolation mode and sandbox status (`worker_sandbox`), and desktop Home routes heavy local `/repair` requests asynchronously without blocking `CompanionOrb`.

## Preview 23 kernel worker hardening, ToUnicode PDF CMap & live repair/discourse

Wave 3 of the [10× Roadmap Research](10x-roadmap-research.md) strengthens runtime isolation, live verification loops, and real-world PDF extraction:
- **Worker Process & Kernel Hardening (`crates/ut-model-ipc/src/sandbox.rs`):** `apply_worker_process_hardening` enforces `RLIMIT_CORE = 0` inside Unix workers so sensitive prose cannot write core dumps; on little-endian Linux (`x86_64` / `aarch64`), offline worker backends (`fake*`, `llama-cli:*`) install `PR_SET_NO_NEW_PRIVS` and a 10-instruction classic `seccomp-bpf` filter denying `socket(AF_INET|AF_INET6)` with `EPERM` while leaving `127.0.0.1` loopback HTTP backends (`ollama:*`, `index:*`, `hy-mt3:7b`, `llama-server*`) functional; Windows Job Objects also attach `JobObjectBasicUIRestrictions`. `translator __worker --sandbox-canary` and `translator doctor --json` (`worker_sandbox`) verify and surface these controls cleanly without claiming Linux Landlock, macOS App Sandbox, or Windows `AppContainer`.
- **Live Verifier-Guided Repair & Privacy-Redacted Discourse Checks:** `HarnessRuntime` adds `/repair <source> || <draft>` and automatic bounded repair in natural turns via `QuickSession::translate_candidate`, strictly keeping the better draft; `translate_file` runs `DiscourseTracker` across stored document segments with scoped `project:<id>` SQLite TKG `preferred_*` terms and emits only redacted segment-number warnings so private source/target prose never leaks into receipts.
- **Type0 `/ToUnicode` PDF CMaps & Scanned OCR Tracks:** `crates/ut-formats/src/pdf.rs` parses bounded `/ToUnicode` `bfchar`/`bfrange` tables per page font and exports `PdfOcrTrackManifest` via `translator pdf ocr-track`.

## Preview 22 PDF IR, syntax-aware SimulST & worker audit

Wave 2 of the [10× Roadmap Research](10x-roadmap-research.md) adds pure-Rust coordinate-anchored PDF text-span IR and bilingual review HTML overlays (`crates/ut-formats/src/pdf.rs`) plus agentic/SimulST hardening:
- **Bounded PDF Parsing & Decompression-Bomb Controls:** Enforces a 32 MiB input cap, 25,000-object limit, 4 MiB per-stream and 32 MiB cumulative `FlateDecode` inflation caps (via pure-Rust `miniz_oxide`), 20,000-span limit, encrypted PDF refusal (`SecurityRefusal`), explicit `requires_ocr` flagging for image-only pages, HTML entity escaping (zero `<script>` tags), and non-destructive same-path refusal in `translator pdf extract|overlay` and `/pdf <path>`.
- **Syntax-Aware SimulST Comparison:** `compare_syntax_trigger` (`crates/ut-engine/src/live_captions.rs`, `translator live-captions --syntax-compare`) quantifies mid-clause commit reductions on recorded passes without touching unverified microphone/speaker devices.
- **Honest Worker Audit & Zero-Disk Ephemeral Proof:** `worker_sandbox_audit()` (`crates/ut-worker/src/lib.rs`) records proxy-env stripping (`HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`/`NO_PROXY`), Windows Job Object / Linux `PR_SET_PDEATHSIG` / Unix `setpgid` containment, and `false` kernel-sandbox flags (`seccomp-bpf`/Landlock/App Sandbox/`AppContainer` still open); `ephemeral_mode_writes_zero_files_to_disk` verifies zero disk writes in `translator agent --ephemeral`.

## Preview 21 verifier-guided repair & discourse coherence

Wave 1 of the [10× Roadmap Research](10x-roadmap-research.md) pairs deterministic verification with strictly monotonic self-repair (`crates/ut-engine/src/repair.rs`), cross-segment discourse tracking (`DiscourseTracker`, `/discourse` tied to scoped TKG terms), expanded directional time/weekday range & Latin↔Latin entity-preservation rules (`crates/ut-core/src/bindings.rs`), expanded 16-entry Japanese homograph + breath-mora comedy checks (`crates/ut-engine/src/comedy.rs`), and compiled executable morphology rules (`crates/ut-engine/src/patterns.rs`). `verifier_guided_repair` accepts candidate revisions strictly only when blocking/total deterministic violations decrease without regressions.

## Preview 20 agentic isolation & privacy hardening

The Pi-inspired Rust agentic harness ([agent-harness.md](agent-harness.md)) runs with zero telemetry, Privacy-First defaults, faithful non-judgmental translator instructions, and zero HTTP/TLS/async/`mio` crates in the 14-crate core workspace:
- **Paranoid Zero-Logging (`PrivacyMode::Ephemeral`, `--ephemeral`):** Keeps conversations in memory only, refuses SQLite TKG writes (`/remember`, `/retract`) and JSONL session exports, zeroes active strings on `/clear`, and locks Online access strictly to `Offline`.
- **CaMeL Document-Taint Gate (`document_tainted`):** Inspecting or loading a local document marks the session tainted so even configured `Allowlist` web lookups downgrade to `NeedsApproval` and pause in `AgentVisualState::AwaitingApproval` until explicitly approved once.
- **Bounded & Sanitized I/O:** Custom desktop avatar images reject symlinks, enforce a 4 MiB byte cap and 1024×1024 dimension bound; declarative ability packs reject symlinks and cap reads at 32 × 64 KiB JSON files with zero shell execution; `translator agent` / `tui` online lookups pin public IPv4 addresses on system `curl` with redirects/custom ports disabled, silence `curl` stderr, truncate extracted UTF-8 text at 16 KiB on char boundaries, fence results with `[web_untrusted]`, and strip terminal escapes via `sanitize_terminal_text`.

## Preview 19 evaluation upgrades

Wave 1 adds deterministic cross-lingual propositional bindings (`crates/ut-core/src/bindings.rs`) and eight-language deontic/epistemic modality equivalence checking (`crates/ut-core/src/qa.rs`), improving blind detection on `docs/eval/twins-sealed.json` from `66/168` to `123/168` while cutting harmless rewording false alarms from `24` to `3` (without opening or tuning on the sealed split). Wave 2 adds open-world Bayesian experimental design (`analyze_bayesian`) detecting `600/600` out-of-list rules with zero wrong answers over 3,000 generated contrast sessions, and Wave 3 adds three-objective Pareto analysis (`--sweep`) for live-captions streaming commit thresholds.

## Preview 18 hardening

Round 2 security hardening closed remaining unbounded file-read and staging-hygiene paths: `ut-ffi` `ut_translate_file_json` now enforces a regular-file check and 4 MiB cap on `glossary_path`; `ModelRegistry::list_packs` ignores symlinked manifests and enforces a 1 MiB regular-file bound, while `import_local_file` uses unique staging/temp names and cleans up partial staging artifacts on error; `ut-engine` `inspect_file` and all text/subtitle/localization routes in `translate_file` enforce a 64 MiB regular-file bound; `Track::open` and `live_captions::replay_file` check `is_file()` before bounded reads; and CLI `tm import` / `review import-xliff` enforce a 32 MiB regular-file UTF-8 cap before opening SQLite databases.

## Preview 17 hardening

Glossary and preset reads in the CLI (`load_preset_file`, `load_glossary_file`), desktop (`load_glossary_auto`), and MCP server (`ut_translate_file`) now enforce regular-file checks and a 4 MiB byte cap before parsing; MCP `ut_translate_text` enforces a 64 KiB text cap and `confine_existing_path` rejects directory targets such as `.`. Explicitly initiated desktop `Load page` requests poll `cancel` and terminate/reap the `curl` child immediately on stop, CLI output writes clean up orphan `.ut-tmp.*` files on collision failure, OOXML XML decoding supports UTF-16BE BOMs, and `scripts/local_voice.py` rejects symlinked rehearsal folders and removes incomplete bundle directories on write errors.

## Preview 3 boundaries

The web importer makes an explicit HTTPS request only after **Load page**. See [the limits](guide.md). The tutor has a fixed set of in-memory language tools with bounded rounds. Neither a model nor imported text can request arbitrary tools. The user can choose to record one five-second microphone turn. The optional voice helper, system curl, local model server and pinned specialist chat templates are separate trust boundaries. Verify external binaries and speech packages before use.

The trial scripts save full synthetic text, recognition results and recordings in the chosen output directory. Do not use private material for a shareable report. Both dependency audits passed during development with the seven desktop maintenance warnings listed below. The architecture sections describe goals and older paths. The network-disabled smoke check is specific to tested CLI routes. Compilation alone cannot prove zero network activity.

## Preview 2 checks

On December 16, 2026 both Cargo lockfiles passed `cargo audit`. The desktop audit still reports seven unmaintained dependencies, `bincode`, `chrono`, `pin-utils`, `ttf-parser`, `zbus_names`, `zvariant` and `zvariant_derive`. The audit listed no fixed upgrade for them. Track upstream replacements and rerun both audits on dependency changes. The workspace also passed the dependency ban and license checks.

The desktop limits decoded still dimensions and byte size and checks annotations against the original media digest. A changed source stops processing. Encounter imports check active agreements against the original successful observation. Discovery checks source digests and citations before accepting a batch of examples. The files are local plaintext. Keep them and any screenshots in a location appropriate to their contents.

The [local checks](local-validation.md) distinguish the Linux network namespace test from Windows runs with an external model server. A separate worker process, an empty proxy configuration or a runtime policy label alone cannot establish network isolation. Desktop and model server sandboxing remain open work.

The sections below describe the evaluation design. See the [guide](guide.md) for available commands and [historical measurements](benchmarks-rtx4090.md) for earlier hardware results.

---

## 1. Modern MT Evaluation (WMT24 → WMT26) & Metric Blind Spots

### Protocol Shift: Direct Assessment → ESA → Contrastive ESA (cESA)

Three consecutive WMT cycles reshaped evaluation for high-quality LLM and commercial MT:
- **WMT24 ([Kocmi et al., 2024](https://aclanthology.org/2024.wmt-1.1/), [Freitag et al., 2024](https://aclanthology.org/2024.wmt-1.2/)):** Replaced Direct Assessment with **ESA (Error Span Annotation)** ([`arXiv:2406.11580`](https://arxiv.org/abs/2406.11580)) — marking major/minor error spans plus a 0–100 score, achieving MQM-class reliability without MQM certification overhead.
- **WMT25 (*"Time to Stop Evaluating on Easy Test Sets"*, [Kocmi et al., 2025](https://aclanthology.org/2025.wmt-1.22/), [Lavie et al., 2025](https://aclanthology.org/2025.wmt-1.24/)):** Moved to difficulty-sampled full multi-paragraph documents; easy news/Wikipedia sentence sets (and FLORES alone) no longer separate top systems.
- **WMT26 ([Kocmi et al., 2026](https://aclanthology.org/2026.wmt-main.48/), [cESA](https://aclanthology.org/2026.wmt-main.47/), [Lavie et al., 2026](https://aclanthology.org/2026.wmt-main.49/)):** Introduced **cESA (Contrastive ESA)** — bilingual annotators judge anonymized candidate documents **side by side** (eliminating post-hoc z-score calibration drift) — and found compact open-weight reference-free LLM judges (e.g., Gemma 4 class) became competitive with proprietary frontier judges across scoring, span detection, and error-free detection.

**Protocol decision for Universal Translator:** Use **blind side-by-side cESA** on full documents/decks/transcripts whenever comparing our pinned local model against a strong local baseline or a legitimately available DeepL reference.

### Why Neural Metrics Disagree — And Seven Known Blind Spots

On top-tier LLM translations, COMET-22, xCOMET, MetricX-24, COMETKiwi, and GEMBA-MQM frequently rank systems differently due to reference "translationese" bias, fluent-hallucination over-scoring, LLM-judge self-preference, holistic vs. error-span granularity, and top-end score compression. Per **Kocmi et al. (ACL 2024, *"Navigating the Metrics Maze"*, [`2024.acl-long.110`](https://aclanthology.org/2024.acl-long.110/))**, tiny scalar differences (such as IndexTeam's `0.8789` vs. `0.8794` FLORES COMET-22 gap) carry near-zero probability of reflecting a human-detectable difference.

Diagnostic challenge sets ([ACES](https://aclanthology.org/2022.wmt-1.44/), [DEMETR](https://aclanthology.org/2022.emnlp-main.649/)) and decoding studies ([Amrhein & Sennrich, 2022](https://aclanthology.org/2022.aacl-main.83/); [Yan et al., 2023](https://arxiv.org/abs/2307.03131)) document seven chronic blind spots:

| Blind Spot | Why Neural Metrics Miss It | Universal Translator Countermeasure |
|---|---|---|
| **Negation / polarity flips** | High cosine similarity between a sentence and its negation in XLM-R/mT5 | Contrastive polarity stress suite + two-tier polarity check |
| **Numbers, dates, units, entities** | Single-token numeric drift (`$1.4M` → `$14M`) barely moves pooled embeddings | Deterministic Rust canonicalizer & hard verifier |
| **Fluent hallucinations & omissions** | Target fluency inflates regression scores | Calibrated length-ratio diagnostic + xCOMET/cESA spans + silence-hallucination gate |
| **Terminology mismatches** | Near-synonyms score identically to mandated glossary terms | Deterministic morphological glossary checker + WMT25 causal controls (no-term/proper/random) |
| **Inline markup & placeholders** | Stripped/tokenized poorly; broken XML barely affects semantic scores | Deterministic tag/AST invariant checker + real editor round-trip render test |
| **Document coherence / pronouns** | Sentence-level metrics cannot see cross-sentence gender/term drift | Document-level cESA + cross-segment consistency check + ContraPro / MT-GenEval |
| **Metric gaming (Goodhart's Law)** | Reranking/MBR against COMET/MetricX inflates proxy scores while human quality peaks and drops | **Strict Judge/Optimizer Separation:** any metric used at runtime is banned as an evaluation judge |

---

## 2. Proving "DeepL-Class Quality" Rigorously

### Statistical & Comparison Rules

1. **Document-cluster paired bootstrap resampling (not i.i.d. sentence resampling):** Segments inside a document/deck/clip are correlated; sentence-level bootstrap ([Koehn, 2004](https://aclanthology.org/W04-3250/)) produces anti-conservative $p$-values. Resample **whole documents/clips as clusters** ($B \ge 10{,}000$), reporting paired difference $\Delta$, 95% BCa CI, two-sided permutation $p$-value ([Deutsch et al., 2021](https://aclanthology.org/2021.tacl-1.67/)), Holm–Bonferroni correction, and Kocmi minimum meaningful $\Delta$ calibration.
2. **Equal-compute & equal-budget retry discipline:** Compare single-pass greedy (`N=1`, thinking off) cleanly against baselines; whenever evaluating retries or multi-candidate passes, compare against an equal-latency baseline on identical hardware using **held-out** judges from a different model family.
3. **Dev vs. held-out firewall:** Tune prompts, retry rules, and QA thresholds **only** on a small frozen `dev_frozen/` slice; run `heldout_public/` only on frozen release candidates. Never send private user documents to DeepL or any external comparator.
4. **Seven-Axis Non-Composite Scorecard** (never collapse into one blended number):
   - **Axis 1 — Deterministic Hard Invariants (0 silent corruptions):** XML/OOXML validity, tag/placeholder/URL/formula integrity, exact numeric/date/unit fidelity, zero prompt-injection escape, zero cross-project leak.
   - **Axis 2 — Automated Meaning Panel:** Reference-based (`MetricX-24-Hybrid` / `xCOMET-XL`), Reference-free (`MetricX-24-QE` + compact open-weight LLM judge from a *non-translator* model family), plus non-neural `chrF++`.
   - **Axis 3 — Blind Human Quality (cESA):** Major/minor errors per 100 words, 0–100 cESA score, pairwise win/tie/loss vs. baseline & DeepL with document-cluster 95% CI, inter-annotator agreement on ≥20% overlap.
   - **Axis 4 — Terminology & Register:** Glossary adherence + WMT25 causal delta + register compliance.
   - **Axis 5 — Layout, Timing & Package Fidelity:** Named editor open/edit pass rate, rendered overflow/clipping count, subtitle **SubER** & timestamp drift (ms).
   - **Axis 6 — Abstention & Warning Calibration:** Recall on planted hard errors / unreadable media vs. false-alarm rate on benign mixed-language & code controls.
   - **Axis 7 — On-Device Efficiency:** TTFS (time to first usable segment, p50/p95), end-to-end latency, peak RSS, peak VRAM / unified-memory pressure, CPU spill, hardware + exact quant build.

### Benchmark Portfolio & Versioned Synthetic Stress Suite

- **Public benchmarks:** [**FLORES+**](https://huggingface.co/datasets/openlanguagedata/flores_plus) (low-resource & off-target regression), [**WMT24++**](https://huggingface.co/datasets/google/wmt24pp) (55 languages, 4 domains) + **WMT25/26 DocMT** (hard multi-paragraph documents), **WMT25 Terminology** (causal no-term/proper/random controls), **ContraPro / MT-GenEval** (discourse pronouns & gender), **ACES / DEMETR** (critical-error probes), and **FLEURS / MuST-C / EuroParl-ST** scored with **SubER**.
- **Version-controlled synthetic fixtures (zero licensing issues):**
  1. EN→DE (+30–40%) tight PPTX box overflow (pinned open fonts), CJK, Arabic RTL + LTR islands.
  2. Nested/reordered inline tags (`<g1>..<g2>..`), ICU MF2 / `printf` placeholders, Markdown code blocks.
  3. Double negations, modal flips (`must not` vs `need not`), decimal/thousand traps, slash dates, unit/currency preservation.
  4. Benign false-positive controls (legitimate mixed-language tech prose, code snippets, legal repetition).
  5. Revised deck delta (moved approved passage + 1 glossary change + 1 box overflow).
  6. Adversarial security & hallucination fixtures (ZIP bomb, XXE, quadratic XML attrs, `TargetMode="External"`, `w:vanish`/white-text/comment prompt injections, silent/noise-only WAV clips).

---

## 3. Local-First Threat Model (Untrusted Files + Local C/C++ Inference)

Running locally eliminates cloud exposure — and introduces **six endpoint attack surfaces** that must be engineered and tested explicitly:

| ID | Threat Vector | Mechanism | Architectural Mitigation | CI Verification |
|---|---|---|---|---|
| **T1** | **Archive / XML Parser DoS** | ZIP bombs, zip-slip, XXE/Billion Laughs, `quick-xml` algorithmic DoS ([RUSTSEC-2026-0194](https://rustsec.org/advisories/RUSTSEC-2026-0194.html), [RUSTSEC-2026-0195](https://rustsec.org/advisories/RUSTSEC-2026-0195.html)), `TargetMode="External"` templates | Memory-safe Rust parsing, `.take()` byte quotas, `allow_dtd: false`, streaming `quick-xml` depth/attr/namespace caps, `cargo deny` CI gate (+ Wave 7 `cargo audit`), reject/warn external templates | Adversarial OOXML fixture suite asserts bounded RSS, fast refusal, zero network |
| **T2** | **C/C++ Inference Engine RCE** | Memory corruption in `llama.cpp` (`CVE-2026-27940`, `CVE-2026-33298`, `CVE-2026-21869`, `CVE-2026-18581`, `CVE-2026-131834` mmproj RCE) or `whisper.cpp` (`CVE-2026-150756`, `CVE-2026-110810`) | **Never link C/C++ ML engines in-process.** Run in out-of-process `translator __worker` (Windows Job Object, Linux `PR_SET_PDEATHSIG`, Unix `setpgid`; Wave 7 adds kernel `seccomp`/AppContainer/App Sandbox) | Crash/resume test verifies worker dies cleanly without killing CLI/UI or losing checkpoints |
| **T3** | **Indirect Prompt Injection via Documents** | Adversarial instructions in body text, DOCX `w:vanish`, white/1pt runs, XML comments, or slide notes ([Sun & Miceli-Barone, WMT24](https://arxiv.org/abs/2410.05047)) | CaMeL-style isolation ([`arXiv:2503.18813`](https://arxiv.org/abs/2503.18813)): zero tool/FS/network authority in translator model; quarantine/surface hidden runs & comments; FATH 128-bit OS CSPRNG per-segment nonce delimiters ([`arXiv:2410.21492`](https://arxiv.org/abs/2410.21492)); strict Rust XML escaping; post-translation numeric/URL/placeholder invariants | Adversarial MT prompt-injection fixtures assert 0% markup/URL/tool escape and 100% blocking on RTX 4090 |
| **T4** | **Silent Network Egress / Telemetry** | Transitive HTTP crate, HF auto-download, DNS lookup, external XML schema, update checker | Workspace crate firewall (`cargo deny check bans licenses` + `cargo tree` banning HTTP/TLS/async across all 14 core crates) + Linux CI `unshare -rn` (+ Wave 7 OS sandboxes §4) | Network-denied Linux `unshare -rn` CI run + compile-time crate firewall |
| **T5** | **Model Supply-Chain Tampering** | Trojanized community GGUF, malicious `tokenizer.chat_template` (Minja `CVE-2026-18581` / prompt backdoor), unclear license | Verify SHA-256 against pinned CAS manifest in Rust *before* spawning worker (`pack:<id>`); use Rust completion prompts or the pinned specialist chat template; never download weights silently | Digest-mismatch refusal test (`ut-registry`) + Rust prompt adapter tests |
| **T6** | **Cross-Project Leakage & Residual Data** | Hybrid recurrent/KV cache bleeding across documents, silent global TM reuse, world-readable `/tmp` artifacts, text in default logs/crash dumps | Flush worker state (`FlushState`) between documents; project-scoped DB/TM; zero source/target text in default logs; same-dir staging; explicit `translator jobs purge <project_id>` (documenting SSD/FDE caveats) | **Canary leak test (`hardening_e2e.rs`):** translate Doc A containing `CANARY_9F3A`, immediately translate Doc B on same worker → assert 0 occurrences |

### Model Format Security Posture

- **SafeTensors:** Minimal JSON header + raw tensors parsed in Rust (`safetensors`); safest format, though lacking standard consumer K/IQ-quant GGUF ecosystem today.
- **GGUF:** De facto local desktop format, but rich binary metadata + embedded `tokenizer.chat_template` parsed in C/C++ with recurrent CVE history. Use strictly with pre-load SHA-256 verification, sandboxed out-of-process worker, Rust prompts and verified specialist templates, and continuous `llama.cpp` patching well past `b8146`.
- **ONNX:** Useful for small auxiliary models (Silero VAD, Parakeet ASR, OCR); disable custom ops and relative external-weight paths, verify SHA-256, and sandbox worker identically.

---

## 4. Verifiable Cross-Platform Zero-Egress Enforcement

The core dependency rules restrict HTTP libraries. Linux CI also tests CLI workflows in a network namespace. Per-OS kernel worker sandboxes remain scheduled for Wave 7.

| Layer / OS | Status & Enforcement | CI Verification | Critical Gotchas |
|---|---|---|---|
| **All OSes (Compile-Time — Shipped)** | All 14 core workspace crates link **zero** HTTP/TLS/async crates (`deny.toml` bans `reqwest`, `hyper`, `ureq`, `rustls`, `native-tls`, `openssl`, `curl`, `tokio`, `mio`). `ut-registry` is strictly air-gapped. | `cargo deny check bans licenses` + `cargo tree` firewall | Stops accidental transitive telemetry before runtime |
| **Linux (`unshare -rn` + `seccomp-bpf` + Landlock Shipped)** | Runs `PR_SET_PDEATHSIG` + proxy env removal + **`seccomp-bpf`** blocking `socket(AF_INET\|AF_INET6)` for offline backends + pure-`libc` **Landlock** filesystem confinement (read-only system/model paths, R/W `/dev/null` only) | `unshare -rn` offline CLI run (`doctor`, `inspect`, `translate`, `eval`, `first-contact`, `completions`), canary `network_denied` + `fs_write_denied` | **Critical Landlock caveat:** Landlock ABI v4+ restricts TCP only — NOT UDP — so pairing with `seccomp-bpf` / `CLONE_NEWNET` remains mandatory; Landlock is skipped under `LLVM_PROFILE_FILE` coverage runs so `.profraw` writes succeed. |
| **macOS (Process Group + Core Limit Shipped; App Sandbox Open)** | Runs `setpgid` + `RLIMIT_CORE = 0` + proxy env removal; signed **App Sandbox** (`com.apple.security.app-sandbox = true` without network entitlements) remains open release work | `hardening_e2e` + macOS CI suite | `sandbox-exec` is deprecated by Apple; signed App Sandbox entitlements remain required for release builds. |
| **Windows (Job Object + ActiveProcessLimit Shipped; AppContainer Open)** | Attaches `translator __worker` to a **Job Object** (`KILL_ON_JOB_CLOSE`, UI restrictions, `ActiveProcessLimit = 4`) + proxy env removal; **Windows AppContainer** remains open work | `hardening_e2e` + Windows CI suite | Full AppContainer isolation requires passing only inherited pipe handles and a read-only handle to the verified model file. |

---

## References

- WMT24–26 & Evaluation: WMT24 ([2024.wmt-1.1](https://aclanthology.org/2024.wmt-1.1/), [2024.wmt-1.2](https://aclanthology.org/2024.wmt-1.2/)), ESA ([arXiv:2406.11580](https://arxiv.org/abs/2406.11580)), Navigating the Metrics Maze ([2024.acl-long.110](https://aclanthology.org/2024.acl-long.110/)), WMT25 ([2025.wmt-1.22](https://aclanthology.org/2025.wmt-1.22/), [2025.wmt-1.24](https://aclanthology.org/2025.wmt-1.24/), [2025.wmt-1.30](https://aclanthology.org/2025.wmt-1.30/)), WMT26 & cESA ([2026.wmt-main.47](https://aclanthology.org/2026.wmt-main.47/), [2026.wmt-main.48](https://aclanthology.org/2026.wmt-main.48/), [2026.wmt-main.49](https://aclanthology.org/2026.wmt-main.49/))
- Metrics, Diagnostics & Stats: MetricX-24 ([2024.wmt-1.35](https://aclanthology.org/2024.wmt-1.35/)), xCOMET ([arXiv:2310.10482](https://arxiv.org/abs/2310.10482)), ACES ([2022.wmt-1.44](https://aclanthology.org/2022.wmt-1.44/)), DEMETR ([2022.emnlp-main.649](https://aclanthology.org/2022.emnlp-main.649/)), Koehn (2004, [W04-3250](https://aclanthology.org/W04-3250/)), Deutsch et al. (2021, [2021.tacl-1.67](https://aclanthology.org/2021.tacl-1.67/))
- Prompt Injection & Security: Sun & Miceli-Barone (WMT24, [arXiv:2410.05047](https://arxiv.org/abs/2410.05047)), Spotlighting ([arXiv:2403.14720](https://arxiv.org/abs/2403.14720)), CaMeL ([arXiv:2503.18813](https://arxiv.org/abs/2503.18813)), FATH ([arXiv:2410.21492](https://arxiv.org/abs/2410.21492))
- Advisories: `llama.cpp` ([github.com/ggml-org/llama.cpp/security/advisories](https://github.com/ggml-org/llama.cpp/security/advisories)), `quick-xml` ([RUSTSEC-2026-0194](https://rustsec.org/advisories/RUSTSEC-2026-0194.html), [RUSTSEC-2026-0195](https://rustsec.org/advisories/RUSTSEC-2026-0195.html))
