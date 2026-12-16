# Local Translation Models, Rust-First Runtimes, Quantization & Constrained Decoding

Reviewed 2026-12-15. Surveys the 2025–2026 open-weight translation model landscape, Python-free inference runtimes, quantization and hybrid-cache risks, desktop hardware sizing, and glossary/context decoding strategies. Pairs with the focused candidate check in [index-translate-evaluation.md](index-translate-evaluation.md), verified local RTX 4090 runs (`Gemma 4` and `Qwen 2.5`) in [benchmarks-rtx4090.md](benchmarks-rtx4090.md), and the evaluation/security protocol in [evaluation-and-security.md](evaluation-and-security.md). *(Note: `Index-Translate`, `Hy-MT2`, and `EuroLLM` GGUF trials and `llguidance`/GBNF decoding remain Wave 6 evaluations.)*

---

## 1. Open-Weight Local Translation Models (2025–2026) & License Hygiene

Specialized translation LLMs now decisively outperform same-size general LLMs on desktop hardware (2B–14B), especially on instruction/glossary compliance and low-resource directions. However, **license traps disqualify several prominent models from default distribution**.

### Commercially Clean Candidates (Apache-2.0 / OpenMDW / Permissive)

| Model Family | Sizes (Active) | Architecture | Context | Languages | License | Role in Universal Translator |
|---|---|---|---|---|---|---|
| **[Index-Translate](https://github.com/bilibili/Index-Translate)** (Sept 2026, [`arXiv:2609.40181`](https://arxiv.org/abs/2609.40181)) | 2B, 9B, 35B-A3B (MoE) | Qwen3.5 hybrid (3:1 Gated DeltaNet + GQA) | 256K native (32K rec.) | **150** | Apache-2.0 *(verify per-file GGUFs)* | **Primary broad-coverage candidate.** Native `instTrans` hard/soft constraints; official GGUFs (2B Q4_K_M 1.31 GB, 9B Q4_K_M 5.78 GB / Q6_K 7.56 GB, 35B-A3B Q4_K_M 21.71 GB). Must gate hybrid recurrent caching (§3). |
| **[Hy-MT2](https://github.com/Tencent-Hunyuan/Hy-MT2)** (May 2026, Tencent Hunyuan) | 1.8B, 7B, 30B-A3B (MoE) | Dense & MoE | 32K+ | **33** (+5 dialects) | **Apache-2.0** *(EU/UK/SK territorial ban removed vs. HY-MT1.5!)* | **Primary peer specialist** on core 33 languages. Built explicitly for terminology intervention, JSON/XML markup, context-aware & subtitle translation. |
| **[EuroLLM-9B / 22B](https://arxiv.org/abs/2602.05879)** (2025–2026) | 1.7B, 9B, 22B | Standard dense GQA | 32K | **35** (all 24 EU + 11 major) | Apache-2.0 (open data + weights) | **Pure-GQA European specialist & control baseline** (zero hybrid recurrent-state caching hazards; strong on underserved EU pairs). |
| **[Gemma 4](https://blog.google)** (Apr 2026) | E2B, E4B, 12B, 26B-A4B, 31B | General multimodal | 256K | 140+ | **Apache-2.0** *(shifted from Gemma 3 ToU!)* | Strong general-purpose Apache-2.0 baseline and candidate reference-free offline evaluator (WMT26); test head-to-head against MT specialists. |
| **[Seed-X-7B](https://arxiv.org/abs/2507.13618)** (July 2025) | 7B | Dense (Mistral-derived) | Standard | 28 | OpenMDW-1.0 (permissive commercial) | Domain-strong RL-aligned specialist (legal/finance/biomed/tech); narrower 28-language scope; disable CoT for low latency. |
| **[MADLAD-400](https://huggingface.co/google/madlad400-3b-mt)** & **[Bergamot / Marian](https://browser.mt)** | 50M–300M (Bergamot) / 3B (MADLAD) | T5 / Marian Encoder-Decoder | 512 tokens | 15–25 (Bergamot) / **419** (MADLAD) | Apache-2.0 / MIT | **Specialized fallbacks only:** Bergamot for sub-8 GB CPU-only instant quick-paste (<50 ms); MADLAD-400 INT8 for extreme long-tail languages (151–419). Zero document context, glossary, or markup awareness. |

### Disqualified from Default Bundling (Evaluation Reference or User-Supplied Only)

| Model | Why Excluded from Default Shipping |
|---|---|
| **Hunyuan-MT-7B / HY-MT1.5** ([`arXiv:2509.05209`](https://arxiv.org/abs/2509.05209)) | Tencent Community License **legally excludes the EU, UK, and South Korea** + 100M MAU cap. Superseded by Apache-2.0 **Hy-MT2**. |
| **TranslateGemma** (Jan 2026, [`arXiv:2601.09012`](https://arxiv.org/abs/2601.09012)) | Gated **Gemma Terms of Use** (click-through + flow-down obligations) **and** rigid `{source}/{target}/{text}` prompt template with **no native in-prompt glossary/constraint support**. |
| **Tower+** ([`arXiv:2506.17080`](https://arxiv.org/abs/2506.17080)), **Aya Expanse**, **NLLB-200** | **CC-BY-NC-4.0** (non-commercial restriction). |
| **X-ALMA / ALMA-R** | Weights inherit Llama-2 Community License despite MIT code repo; short 4K–8K context. |
| **Qwen-MT** | Cloud API-only (`qwen-mt-turbo`); local use relies on base **Qwen3/Qwen3.5** (Apache-2.0) or MT fine-tunes like Index-Translate. |

---

## 2. Python-Free Local Inference Runtimes

The runtime must run offline on macOS (Metal), Windows (Vulkan/CUDA/CPU), and Linux (Vulkan/CUDA/ROCm/CPU) without Python, crash-isolate C++ GPU code from the Rust host, and survive continuous parser CVE churn.

| Runtime | Integration | GPU / CPU Breadth | Constrained Decoding | Crash & Security Posture | Verdict |
|---|---|---|---|---|---|
| **`llama.cpp` Managed Sidecar** (`-DGGML_BACKEND_DL=ON`) | Out-of-process worker over stdio pipes / UDS / named pipe | **Best:** Metal (macOS), **Vulkan default** (all Win/Linux GPUs) + optional CUDA/ROCm + CPU | Built-in **GBNF** + **`llguidance`** (`-DLLAMA_LLGUIDANCE=ON`) | **High:** C++ segfault/OOM/GGUF parser bug isolated from UI/CLI; OS-sandboxed with zero network | **Primary Recommended Backend** (Wave 1–2) |
| **`llama-cpp-2` (In-Process Rust FFI)** | Linked directly into CLI/Desktop | Complex CMake/CUDA/Vulkan build matrix | Direct sampler API | **Low:** Any GGUF parser bug or GPU driver crash takes down or compromises the host process | **Do not link in-process** (only acceptable inside a dedicated sandboxed child worker binary) |
| **[`mistral.rs`](https://github.com/EricLBuehler/mistral.rs)** (Pure Rust / Candle) | In-process Rust crate | Metal (PagedAttention), CUDA, CPU — **NO Vulkan, NO DirectML, NO Windows AMD GPU** | Native `llguidance` | Memory-safe host scheduler (unsafe GPU kernels remain) | **Watchlist, not sole cross-platform engine** (strands non-NVIDIA Windows/Linux laptops on CPU) |
| **[`candle`](https://github.com/huggingface/candle)** | Pure Rust tensor lib | Metal, CUDA, CPU | DIY | Memory-safe host | Too low-level to track Day-0 hybrid/MoE architectures across multiple MT families |
| **[`ort`](https://github.com/pykeio/ort)** (ONNX Runtime) | Rust FFI (sandboxable) | CoreML, DirectML, CUDA, OpenVINO, CPU | Limited for 9B–35B LLMs | C++ FFI | **Best secondary runtime for non-LLM packs** (Silero VAD, Parakeet ASR, CTC aligners, OCR, tiny NMT) |
| **`ctranslate2` (`ct2rs`)** | Rust FFI | CPU (MKL/Ruy), CUDA (no Metal) | Beam/prefix only | C++ FFI | **Optional Wave 4+ CPU-only INT8 lane** if Bergamot/MADLAD-400 packs are added |

### Security & Operational Rules for `llama.cpp`

- **Continuous GGUF/mmproj CVE surface:** Beyond `b8146` (`CVE-2026-27940`, heap overflow bypass of `CVE-2025-53630`), 2025–2026 saw `CVE-2026-33298` (`ggml_nbytes` overflow), `CVE-2026-18581` (Minja Jinja parser crash), `CVE-2026-21869` (`llama-server` OOB write), and late-2026 multimodal RCE **`CVE-2026-131834`** (`mmproj` GGUF heap overflow). See [evaluation-and-security.md](evaluation-and-security.md).
- **Mandatory mitigations:**
  1. Verify SHA-256 of model files in Rust *before* launching the sandboxed sidecar.
  2. **Never execute embedded GGUF `tokenizer.chat_template`** (build prompts strictly in versioned Rust adapters).
  3. Quarantine `mmproj` vision/audio projectors until multimodal support is explicitly qualified.
  4. Keep host↔worker IPC on anonymous stdio pipes (`translator ↔ __worker`, zero TCP). Inside the worker, `llama-cli:` uses stdio directly; explicit `llama-server-gguf:` binds an ephemeral `127.0.0.1` port protected by a 256-bit OS CSPRNG Bearer `--api-key`, and explicit `ollama:` connects strictly to loopback `127.0.0.1:11434` via zero-crate `std::net::TcpStream`.
  5. Test **mid-generation cancellation** explicitly so cancelled jobs immediately abort decode and release active slots without leaking VRAM/RAM.

---

## 3. Quantization & Hybrid Architecture Risks

### Quantization Degradation on Machine Translation

- Per **Marie & Fujita (Aug 2025, [`arXiv:2508.20893`](https://arxiv.org/abs/2508.20893))** across 55 languages and the **WMT25 Model Compression Shared Task** ([Gaido et al., 2025](https://aclanthology.org/2025.wmt-1.25/)):
  - **4-bit (`Q4_K_M`, ~4.8 bpw)** holds up well on high-resource pairs at ≥9B, **but degrades disproportionately on low-resource, morphologically rich, and non-Latin directions** (e.g., `en→ar`) and on models <9B.
  - **Sub-4-bit (2-bit / extreme 3-bit)** causes severe MT collapse (syntax breakdown, off-target drift, dropped XML tags) — exclude from default packs.
  - **`Q6_K` (~6.6 bpw)** recovers near-FP16 fidelity across low-resource pairs, exact numbers/named entities, and inline XML compliance; it is the highest-value upgrade on ≥16–32 GB machines.

### Hybrid Gated DeltaNet / SSM Caching Trap (Index-Translate / Qwen3.5)

Index-Translate (Qwen3.5 backbone) pairs **8 full-GQA layers** with **24 Gated DeltaNet recurrent layers**:
- **Full-attention KV cache:** `8 × 2 × 4 × 256 × 2 B (FP16)` ≈ **32 KiB/token** (~1.0 GiB at 32K context).
- **DeltaNet recurrent + conv1d state:** **~49.5 MiB fixed overhead per active slot AND per saved context checkpoint** (constant with sequence length, but multiplied by every cached checkpoint).
- **Documented `llama.cpp` pitfalls:**
  1. Recurrent states cannot rewind in-place; early partial-restore paths exhibited **silent state drift and digit dropping**.
  2. Unbounded `--cache-ram -1` leaks tens of GB of unmanaged ~50 MB DeltaNet checkpoints until OOM.
  3. Any subtle prompt drift (whitespace or `<think></think>` mismatch) silently forces full prefill (`n_past = 0`).
- **Required policy:** Ban `--cache-ram -1`; bound `--cache-ram` and `--ctx-checkpoints` explicitly; flush slot state whenever glossary, target language, prompt template, or document changes; gate any prefix caching behind an automated **warm-vs-cold exact output agreement test** (and keep pure-GQA models like `EuroLLM-9B` as clean caching controls).

### Realistic Desktop Hardware Sizing (Hypotheses Until Measured Locally)

| Tier | Typical Machine | Practical Local Model Tier | Working Context | Caveats |
|---|---|---|---|---|
| **Tier 0: Entry** | 8 GB RAM (CPU or 8 GB Apple Silicon) | Bergamot/Marian (covered pairs) or **2B `Q4_K_M`** (`Index-Translate-2B` 1.31 GB / `Hy-MT2-1.8B`) | 2K–4K | 9B swaps/thrashes OS; 2B has higher low-resource & tag error rates — label honestly. |
| **Tier 1: Mainstream** | 16 GB RAM (16 GB Mac or 8 GB VRAM GPU + 16 GB RAM) | **7B–9B `Q4_K_M`** (`Index-Translate-9B` 5.78 GB / `Hy-MT2-7B` / `EuroLLM-9B`) | 4K–16K (`-fa on`, 1 slot) | Wave 1 sweet spot. 8 GB VRAM is tight past 8K ctx (watch PCIe spill). |
| **Tier 2: Creator / Pro** | 32 GB RAM (32 GB Mac or 12–16 GB VRAM GPU) | **9B `Q6_K`** (7.56 GB — **recommended quality default**), 12B `Q4_K_M`/`Q6_K`, or 35B-A3B `Q4_K_M` (21.7 GB w/ `--n-cpu-moe`) | 16K–32K | `9B Q6_K` is best fidelity-per-GB. 35B-A3B on 32 GB unified memory is tight under multitasking. |
| **Tier 3: Workstation** | 64 GB+ RAM or 24–32 GB+ VRAM | **35B-A3B `Q4_K_M`/`Q6_K`**, `Hy-MT2-30B-A3B`, `EuroLLM-22B Q6_K`, `Gemma 4 26B-A4B` | 32K+ | MoE activates only ~3B params/token, yielding fast decode even with partial CPU expert offload. |
| **CPU-Only (16–32 GB)** | Dual-channel DDR5, AVX2/AVX-512 | 2B `Q4_K_M` (interactive), 7B–9B `Q4_K_M` (batch), or Bergamot/MADLAD INT8 | 4K–8K | Expect ~4–12 tok/s on 9B dense CPU vs. faster active-param rate on 35B-A3B if ≥32 GB RAM. |

---

## 4. Constrained Decoding, Document Context, Prompt Injection & Decoding Budget

### Structural Constraints vs. Inflectable Glossaries

- **Use [`llguidance`](https://github.com/guidance-ai/llguidance) / GBNF strictly for structural invariants:** output envelope delimiters, legal inline placeholder/tag trees (`<g1>...</g1>`, `<x2/>`), and exact-copy Do-Not-Translate (DNT) literals (URLs, CLI flags, product codes).
- **Never use naive surface-form Trie locking for inflectable glossary terms:** forcing an uninflected lemma breaks grammatical case, gender, and number in German, Slavic, Finnish, and Arabic. Instead, inject only the **terms matched in the current segment/paragraph** via structured prompts (`instTrans` / `Hy-MT2` format — per [WMT25 Terminology findings](https://aclanthology.org/2025.wmt-1.30/), random/bloated term lists hurt!), verify via morphological Rust QA ([terminology-memory-and-qa.md](terminology-memory-and-qa.md)), and trigger ≤1 targeted retry on misses.

### Segment-Scoped Sliding-Window Document Context

- [WMT25 General MT](https://aclanthology.org/2025.wmt-1.22/) found that **single-pass whole-document LLM translation routinely drops paragraphs and loses alignment** even when documents fit comfortably in 32K–256K context windows.
- **Recommended local pattern (Hu et al., EMNLP 2025, [`arXiv:2503.10494`](https://arxiv.org/abs/2503.10494)):** Translate logical OOXML/subtitle segments sequentially with read-only surrounding context (**Past-*K* translated segments** + section/slide heading + matched glossary terms + top-*k* project fuzzy TM pairs). This preserves exact OOXML XML anchors while fixing cross-sentence pronouns, register, and terminology drift.

### Prompt Injection Defense for Untrusted Document Text

Hostile instructions embedded in DOCX prose, hidden runs, comments, or slide notes hijack general chat LLMs at high rates ([WMT24 Prompt Injection MT Test Suite, `arXiv:2410.05047`](https://arxiv.org/abs/2410.05047)). Defense in depth:
1. Prefer translation-specialized models (`Index-Translate`, `Hy-MT2`) over chat assistants.
2. Wrap untrusted source text in **per-segment cryptographic random 128-bit nonce delimiters** (FATH pattern, [`arXiv:2410.21492`](https://arxiv.org/abs/2410.21492), e.g., `<src_<32-hex>>...</src_<32-hex>>` → `<tgt_<32-hex>>...</tgt_<32-hex>>`), optionally enforced by `llguidance` in Wave 6.
3. Enforce **zero ambient authority** in the worker (no tools, no filesystem writes, no network).
4. Flag language-mismatch, refusal boilerplate, length collapse, or dropped placeholders deterministically.

### Single-Pass + Deterministic Retry vs. MBR Decoding

- Standard Minimum Bayes Risk (MBR) decoding (30–100 samples + $O(N^2)$ neural QE scoring) is prohibitive locally (30–100× latency + multi-GB QE model). Moreover, modern RL/DPO-aligned MT models (`Index-Translate`, `Hy-MT2`, `Seed-X`) already distill most MBR gains into single-pass decoding.
- **Default hot path:** Single-pass greedy (thinking disabled) → sub-millisecond deterministic Rust QA → **at most 1 targeted retry** on hard invariant failure (tag/placeholder/URL/number/forbidden term) → honest partial result with intact source if still failing. Reserve multi-candidate generation (3–5 alternatives) for explicit user-triggered Wave 5 segment review.

---

## References

- Index-Translate: https://arxiv.org/abs/2609.40181 | https://github.com/bilibili/Index-Translate
- Hy-MT2 & Hunyuan-MT: https://github.com/Tencent-Hunyuan/Hy-MT2 | https://arxiv.org/abs/2509.05209
- TranslateGemma, EuroLLM, Seed-X, Tower+: https://arxiv.org/abs/2601.09012 | https://arxiv.org/abs/2602.05879 | https://arxiv.org/abs/2507.13618 | https://arxiv.org/abs/2506.17080
- WMT25 General, Compression & Terminology: https://aclanthology.org/2025.wmt-1.22/ | https://aclanthology.org/2025.wmt-1.25/ | https://aclanthology.org/2025.wmt-1.30/
- Quantization in MT (Marie & Fujita, 2025): https://arxiv.org/abs/2508.20893
- Multi-Turn Document MT (Hu et al., 2025): https://arxiv.org/abs/2503.10494
- Prompt Injection in MT & Nonce Delimiters: https://arxiv.org/abs/2410.05047 | https://arxiv.org/abs/2410.21492
- Runtimes & Advisories: https://github.com/ggml-org/llama.cpp/security/advisories | https://github.com/guidance-ai/llguidance | https://github.com/EricLBuehler/mistral.rs | https://github.com/pykeio/ort
