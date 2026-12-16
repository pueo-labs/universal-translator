# First Contact: Scientific Foundations, Algorithms & Contamination Controls

Reviewed 2026-12-15. Deep research and engineering design backing the product and acceptance spec in [first-contact.md](first-contact.md). Grounded in strict scientific honesty: **local-first, Rust-first, model-replaceable, calibrated abstention, and explicit limits on what cannot be inferred from ungrounded signals.**

---

## 1. Interactive Grounded Acquisition & Active Experiment Design

### Cognitive & Pragmatic Foundations

- **Cross-Situational Word Learning (CSWL):** [Yu & Smith (2007)](https://pubmed.ncbi.nlm.nih.gov/17576281/) demonstrated how learners resolve Quine's *gavagai* referential ambiguity across co-occurring scenes; [Kachergis et al. (2013)](https://doi.org/10.1111/tops.12008) showed active entropy-driven selection outperforms passive observation on the same trial budget; [Frank, Goodman, & Tenenbaum (2009)](https://doi.org/10.1111/j.1467-9280.2009.02335.x) formalized joint Bayesian inference over speaker intention and lexicon mappings, keeping uncertainty calibrated when multiple interpretations fit.
- **Partner-Scoped Conventions:** [Hawkins, Frank, & Goodman (2020)](https://arxiv.org/abs/1912.07199) showed how two strangers converge on compact partner-specific conventions in iterated referential games — motivating First Contact's rule that session vocabularies remain **partner-scoped** rather than polluting a global dictionary.
- **Multi-Turn Collaborative Pragmatics:** [Collaborative Rational Speech Acts (CRSA, Estienne et al., EMNLP 2025)](https://arxiv.org/abs/2507.14063) extends single-turn RSA ([Goodman & Frank, 2016](https://doi.org/10.1016/j.tics.2016.08.005)) to track both referent uncertainty and the partner's evolving belief state across collaborative turns.

### Sequential Bayesian Optimal Experiment Design (BOED) & Expected Information Gain (EIG)

The core "Grace & Rocky" move in [first-contact.md](first-contact.md) — proposing the single demonstration or question that best separates competing interpretations — maps directly onto **Sequential BOED** ([Rainforth et al., *Statistical Science* 2024](https://arxiv.org/abs/2302.14545)). Given posterior $p(\theta \mid \mathcal{D}_t)$ over latent language hypotheses $\theta$ (lexicons + compositional rules) and candidate exchange $d \in \mathcal{A}$ with predicted partner response $y$, pick:

$$\arg\max_{d \in \mathcal{A}} \; \mathrm{EIG}(d \mid \mathcal{D}_t) = H[p(\theta \mid \mathcal{D}_t)] - \mathbb{E}_{y \sim p(y \mid d, \mathcal{D}_t)}\!\left[H[p(\theta \mid \mathcal{D}_t, d, y)]\right]$$

Recent 2024–2025 hybrid work — **[BED-LLM](https://arxiv.org/abs/2508.21184)** (Choudhury, Rainforth et al., 2025), **[Active Preference/Rule Inference](https://arxiv.org/abs/2312.12009)** (Piriyakulkij et al., 2024), and **[Grand et al., 2024/2025](https://arxiv.org/abs/2510.20886)** — proves *why* raw LLMs get lost in interactive elicitation (asking redundant/confirming questions instead of discriminating ones), and why keeping an **explicit probabilistic belief state + EIG selector** while using an optional LLM strictly as a replaceable *proposal adapter* outperforms pure LLM prompting.

**Emergent minimal-pair discovery:** Without hardcoding "change object, keep action," exact EIG automatically discovers minimal-pair experiments. After observing `s1 s2` for `(give, cup)`, `give` and `cup` are confounded across Action-Object vs. Object-Action word order; EIG automatically proposes `(give, cube)` because rival hypotheses predict different overlapping token positions, resolving both lexical identity and word order in one turn.

### Why Pure LLM In-Context Learning Cannot Be the Source of Truth

Benchmarks testing LLMs on unseen low-resource grammars — **[MTOB (Kalamang, ICLR 2024)](https://arxiv.org/abs/2309.16575)**, **[LingOly (NeurIPS 2024)](https://arxiv.org/abs/2406.06196)**, and **[LingOly-TOO (2025)](https://arxiv.org/abs/2503.02972)** — show frontier LLMs still trail a single human learner on the same grammar book (44.7–45.8 vs. 51.6–57.0 chrF on MTOB), collapse sharply under orthographic obfuscation (`LingOly-TOO`), hallucinate fluent answers when evidence is underdetermined, and cannot separate partner-confirmed commitments from guesses across restarts.

**Architectural decision:** Build First Contact around a **deterministic pure-Rust Bayesian/symbolic core** (`crates/ut-first-contact`: exact posterior + EIG planner + formal `EquivalenceClass` abstention implemented today; optional native-Rust **[Stitch](https://github.com/mlb2251/stitch)** MDL library compression from [Bowers et al., POPL 2023](https://arxiv.org/abs/2211.16605) / [LILO, ICLR 2024](https://arxiv.org/abs/2310.19791) remains a Phase 2 expansion). Plug an optional local LLM in strictly behind a swappable `InferenceAdapter` trait.

---

## 2. Model-Independent Session Schema & Formal Calibrated Abstention

Represent every First Contact session as an append-only, content-addressed **event-sourced bundle** (currently serialized as a portable JSON `SessionBundle` with SHA-256 signal hashes and CLDF/ELAN export in `crates/ut-first-contact`; SQLite/JSONL indexing for multi-GB audio/video media assets is planned for Phase 2) so swapping models or restarting processes can **never** mutate evidence or promote a model guess into a confirmed fact:

- **`ConsentManifest`:** Participant consent scope, local-only lock, retention and export permissions.
- **`ExchangeEvent[]` (immutable ground truth):** Direction (`Inbound` | `OutboundExperimental` | `SharedDemo`), modality-specific anchors (glyph IDs, audio `[ms_start, ms_end]`, image bbox, video `[frame_start, frame_end]`), segmentation provenance (`HumanManual` vs. `AutoAdapter`), grounded `world_context`, `partner_feedback` (`Accepted`/`Rejected`/`Corrected { replaces_event_id }`/`TaskSucceeded`).
- **`PartnerCommitment[]`:** Explicitly verified mappings/corrections kept strictly separate from derived model inference.
- **`InferenceState` (derived, replaceable cache tagged with `adapter_id`):**
  - `Hypothesis[]` with `EpistemicStatus` (`UnconfirmedModelGuess` | `SupportedNotUnique` | `PartnerConfirmed` | `Contradicted` | `Reopened`), MDL prior, exact log-likelihood, supporting/counterexample event IDs, and **`depends_on` DAG** (enabling selective reopening on partner correction — zero collateral invalidation of unrelated words!).
  - **`EquivalenceClass[]` (formal abstention mechanism):** Groups rival hypotheses that induce identical likelihoods on all observed events. **Hard product invariant:** Whenever top posterior mass lies in an equivalence class of size $>1$ (or below commit threshold $\tau_{\text{commit}}$), the engine is *forbidden* from breaking ties arbitrarily; it must emit `Abstain(EquivalenceClass)` alongside the highest-EIG experiment that splits the class (or explicitly state `"unidentifiable under current action space"` when $\max_d \mathrm{EIG}(d) = 0$).

---

## 3. Pure-Rust Offline Synthetic Proof (`ut-first-contact` — Phase 1 Implemented)

Implements [first-contact.md](first-contact.md)'s *"First proof, offline and cheap"* with **zero LLM, zero network, and < 5 ms per turn on CPU**:

- **Environment & Sealed Scripted Partner:** Small ontology (6 objects × 4 actions, holding out 25% of `(action, object)` combinations during training) rendered in two modalities over the exact same cognitive core: (1) procedurally generated vector glyphs, and (2) pure-Rust synthesized WAV tone/tap clips with manual `[ms_start, ms_end]` boundaries. Secret grammar sampled per seed covers word order (`AO`/`OA`) and bijective vocabulary mappings today; optional affixation, unsegmented concatenation, and partner-slip noise ($\epsilon = 0.05$) are tracked for Phase 2 stress testing.
- **Mandatory stress fixtures:** Confounded co-occurrence scenes, a **mid-session contradictory partner correction** (testing 1-turn recovery + 0% collateral invalidation), and a **mathematically indistinguishable signal pair** (exact isomorphism control requiring 100% abstention).
- **Controlled 3-policy sweep (≥ 100 seeded languages, identical interaction budget):**
  1. *Lookup / Memorization* (0% on held-out combinations).
  2. *Passive Observation* (same Bayesian engine, random scenes).
  3. *Active BOED (Max-EIG)* (same Bayesian engine, active query selection).
- **Scorecard:** Held-out inbound & outbound task completion, median examples to ≥90% accuracy, Wrong Confident Interpretations (WCI → ~0%), Exact-Isomorphism Abstention Rate (must be 100%), turns-to-recover after contradiction, and restart + `InferenceAdapter` swap invariance.

---

## 4. Field Linguistics Interoperability, Zero-Resource Speech & Sign Ethics

### Open Interoperability (Zero Proprietary Lock-In)

- **[CLDF (Cross-Linguistic Data Formats, CSVW)](https://cldf.clld.org/):** Standard UTF-8 CSV + JSON-LD tables for wordlists, dictionaries, and interlinear glossed examples (`csv` + `serde_json` in Rust; git-diffable and immediately usable by linguists).
- **[ELAN EAF](https://archive.mpi.nl/tla/elan):** Time-aligned multimodal XML tiers (`TIME_SLOT` + `ALIGNABLE_ANNOTATION`) matching First Contact's manual `[ms_start, ms_end]` clipping.
- **SIL FLEx (`FlexText`/`LIFT`), [Leipzig Glossing Rules](https://www.eva.mpg.de/lingua/resources/glossing-rules.php), and Aikuma re-speaking** (slow repetition + oral translation for unwritten languages without assuming literacy).

### Zero-Resource Speech: Why Manual Marking Beats Automation Early

Recent unsupervised boundary-discovery benchmarks — **ZeroSpeech**, Kamper's **[DPDP](https://arxiv.org/abs/2202.11929)**, **[VG-HuBERT](https://arxiv.org/abs/2203.15081)** (~64% syllable F1), and **[SD-HuBERT](https://arxiv.org/abs/2310.10803)** (~67–72% syllable F1 on clean studio English) — confirm two hard limits:
1. Syllables are not morphemes/words, and accuracy drops sharply on noisy field recordings or agglutinative/polysynthetic speech.
2. Unsupervised acoustic clustering requires *hours* of speech, whereas First Contact begins with **1–50 short exchanges**.

**Design rule:** Start with manual waveform clipping (Wave 3 playback) + optional pure-Rust DSP motif suggestions (energy/pitch VAD + DTW/MFCC similarity highlights requiring human confirmation). Require any future neural segmenter to beat manual cues and simple DSP baselines before adding a dependency.

### Sign Language Linguistics & Community Data Sovereignty

- Signed languages are full natural languages with five simultaneous phonological channels (**handshape, location, movement, palm orientation, non-manual markers**) plus **3D spatial grammar** and classifier systems. As documented by [Yin et al. (ACL 2021)](https://arxiv.org/abs/2105.05222) and [Desai et al. (2024)](https://arxiv.org/abs/2403.02563), generic gesture classifiers and linear English gloss-only pipelines erase non-manual and spatial grammar.
- Separate ad hoc cooperative pointing/pantomime cleanly from community signed languages. Any future signed-language lane must store **multi-track video annotations** (manual + non-manual + spatial tiers), enforce **[CARE Principles for Indigenous Data Governance](https://doi.org/10.5334/dsj-2020-043)** (*Collective benefit, Authority to control, Responsibility, Ethics*) via mandatory local `ConsentManifest` controls, and be co-designed with Deaf/signing communities.

---

## 5. Historical Computational Decipherment & Contamination Rigor

### Lessons from Recent Work (2019–2026)

- **Related-language cognate alignment:** [Luo et al. (ACL 2019)](https://arxiv.org/abs/1906.06718) and [(TACL 2021)](https://arxiv.org/abs/2010.11054) recovered Ugaritic and Linear B cognates using minimum-cost flow and IPA phonetic priors — *requiring* a hypothesized close genetic relative.
- **Computational epigraphy workbench ([Ithaca, *Nature* 2022](https://doi.org/10.1038/s41586-022-04448-z) → [Aeneas, *Nature* July 2025](https://doi.org/10.1038/s41586-025-09292-5)):** DeepMind's Aeneas restores damaged Latin inscriptions multimodally (text + photos) and retrieves historical parallels. Crucially, **historians + Aeneas beat both AI alone and historians alone** — validating Universal Translator's design as an *evidence-citing workbench*, not an autonomous decipherment oracle.
- **Why statistical patterns do NOT prove language or recover meaning:** [Richard Sproat (*Language* 2014)](https://doi.org/10.1353/lan.2014.0031) refuted claims that Indus script bigram entropy proved spoken language by showing non-linguistic symbol systems (heraldry, deity emblems, weather icons) match those entropies. Likewise, [Linear A / SigLA](https://sigla.phis.me/) (~1,400 brief texts, no bilingual anchor) and the [Voynich Manuscript](https://doi.org/10.1146/annurev-linguistics-011619-030623) lack external semantic anchors; any fluent "translation" without independent evidence is hallucination.

### Five-Layer Contamination & Memorization Control Protocol

Because Rosetta Stone, Linear B, and published linguistic olympiad puzzles are saturated in LLM pre-training corpora, every Historical Track evaluation must enforce:
1. **Frozen archaeological site / tablet / decree splits** (never random line splits) with sealed keys outside retrieval/prompts.
2. **No-Evidence Control ($\Delta_{\text{ev}} = S_{\text{full}} - S_{\text{none}}$):** Remove parallel anchors/corpora; if $S_{\text{none}} > \text{chance}$, log explicit memorization leakage.
3. **Cryptographic Bijective Glyph Relabeling (LingOly-TOO pattern):** Remap every glyph to unseen tokens via a fresh random bijection $\pi$ preserving structure while stripping surface Unicode recall.
4. **Procedural Synthetic Conlang & Script Generator:** Seeded zero-contamination generator varying word order, segmentation, affixation, homophony, and noise — primary proof of genuine learning.
5. **Negative & Exact-Isomorphism Controls:** Non-linguistic entropy-matched Markov sequences (must emit 0 confident semantic claims) + two distinct keys $K_1 \neq K_2$ that are observationally isomorphic on $\mathcal{D}_{\text{obs}}$ (must emit an `EquivalenceClass` and abstain).

---

## 6. Bioacoustics & Unfamiliar Signal Systems (Hard Scientific Boundary)

Recent milestones — **[Project CETI](https://doi.org/10.1038/s41467-024-47221-8)** (sperm whale coda rhythm/tempo/rubato/ornamentation combinatorial structure; [Beguš et al., 2025](https://doi.org/10.1162/OPMI.a.252)) and **Earth Species Project** (**[AVES](https://arxiv.org/abs/2210.14493)**, **[NatureLM-audio](https://arxiv.org/abs/2411.07186)** for species/call-type/scene classification) — advance acoustic *structure discovery*, **not semantic translation**.

By **Quine's indeterminacy of translation** and **[Bender & Koller's Octopus Test (ACL 2020)](https://doi.org/10.18653/v1/2020.acl-main.463)**, surface form statistics alone (Zipf/Heaps/entropy/clustering; [Kershenbaum et al., 2016](https://doi.org/10.1111/brv.12160)) are invariant under arbitrary semantic permutations. Without extralinguistic grounding (shared physical referents, contingent feedback, or bilingual anchors), semantic recovery is mathematically ill-posed.

| Universal Translator First Contact CAN Claim | Universal Translator First Contact MUST NEVER Claim |
|---|---|
| Interactive grounded vocabulary & compositional rule acquisition with a consenting, responsive partner | "Translating" an isolated unknown recording, animal vocalization, or undeciphered script without grounding |
| Reporting repeated motifs, alignments, and sequence regularities as *uninterpreted observations* | Treating Zipf slope, entropy, or neural clustering as proof of "language" or meaning |
| Surfacing competing hypotheses, formal `EquivalenceClass` abstention, and highest-EIG disambiguating experiments | Breaking ties arbitrarily to present a confident guess when hypotheses are indistinguishable |
| Anchored historical parallel retrieval & hypothesis testing under 5-layer contamination controls | Claiming AI "solved Linear A / Voynich / Indus script" without independent archaeological proof |
| Recording observed task contingencies (signal $X$ paired with action $Y$) | Inferring internal intent, emotion, identity, or consent from a signal alone |

---

## References

- CSWL, Pragmatics & BOED: Yu & Smith (2007, https://pubmed.ncbi.nlm.nih.gov/17576281/), Frank et al. (2009, https://doi.org/10.1111/j.1467-9280.2009.02335.x), Kachergis et al. (2013, https://doi.org/10.1111/tops.12008), Hawkins et al. (2020, https://arxiv.org/abs/1912.07199), CRSA (EMNLP 2025, https://arxiv.org/abs/2507.14063), Rainforth et al. (2024, https://arxiv.org/abs/2302.14545), BED-LLM (2025, https://arxiv.org/abs/2508.21184), Grand et al. (2025, https://arxiv.org/abs/2510.20886)
- Neuro-Symbolic & LLM Benchmarks: Stitch (https://github.com/mlb2251/stitch), LILO (https://arxiv.org/abs/2310.19791), MTOB (https://arxiv.org/abs/2309.16575), LingOly (https://arxiv.org/abs/2406.06196), LingOly-TOO (https://arxiv.org/abs/2503.02972)
- Fieldwork, Zero-Resource Speech & Sign Ethics: CLDF (https://cldf.clld.org/), ELAN (https://archive.mpi.nl/tla/elan), DPDP (https://arxiv.org/abs/2202.11929), SD-HuBERT (https://arxiv.org/abs/2310.10803), Yin et al. (https://arxiv.org/abs/2105.05222), Desai et al. (https://arxiv.org/abs/2403.02563), CARE Principles (https://doi.org/10.5334/dsj-2020-043)
- Decipherment & Bioacoustics: Luo et al. (https://arxiv.org/abs/1906.06718), Aeneas (*Nature* 2025, https://doi.org/10.1038/s41586-025-09292-5), Sproat (2014, https://doi.org/10.1353/lan.2014.0031), SigLA (https://sigla.phis.me/), Project CETI (https://doi.org/10.1038/s41467-024-47221-8), NatureLM-audio (https://arxiv.org/abs/2411.07186), Bender & Koller (2020, https://doi.org/10.18653/v1/2020.acl-main.463)
