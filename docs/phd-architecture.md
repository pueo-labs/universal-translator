# PhD Waves A–E Architecture, CLI Reference & Empirical Results

[Overview](../README.md) · [Roadmap](../ROADMAP.md) · [10× Roadmap Research](10x-roadmap-research.md) · [Delivery Waves](delivery-waves.md) · [Model Trials](model-trials.md) · [Source Identification](source-identification.md)

**Updated December 25, 2026** for local `main` (`18c8d57`). PhD Waves A–E add pure-Rust semantic/temporal frame checks, GBNF constrained decoding and token-entropy telemetry, finite-state morphology and MTOB portable language packs, split-conformal open-set language identification, First Contact 2.0 decipherment/pragmatics, pure-Rust acoustic prosody/motif discovery, and unified CLI subcommands — with zero HTTP/TLS dependencies in the 14-crate core workspace.

---

## 1. Wave Architecture Summary

| Wave | Core Modules | What Was Added |
| --- | --- | --- |
| **A1 — Semantic Frames & QA** | [`semantic_frame.rs`](../crates/ut-core/src/semantic_frame.rs), [`bindings.rs`](../crates/ut-core/src/bindings.rs), [`qa.rs`](../crates/ut-core/src/qa.rs) | `SemanticFrame` (`ParticipantRole`, `Polarity`, `Modality`, `Evidentiality`, `Clusivity`, `HonorificRegister`), directional `TemporalGraph` comparison (`extract_temporal_graph`, `compare_temporal_frames`), non-blocking typological alerts (`CLUSIVITY_AMBIGUOUS`, `EVIDENTIAL_UNSPECIFIED`, `HONORIFIC_UNSPECIFIED` via `analyze_underspecification`), unified clause-pair propositional bindings (`check_propositional_bindings`), and eight-language deontic/epistemic modality (`detect_modality` across `de`, `fr`, `es`, `it`, `pt`, `nl`, `ja`, `en`/default) inside `check_segment_qa`. |
| **A2 — GBNF & Token Uncertainty** | [`gbnf.rs`](../crates/ut-worker/src/gbnf.rs), [`specialist.rs`](../crates/ut-worker/src/specialist.rs), [`ut-worker/src/lib.rs`](../crates/ut-worker/src/lib.rs) | Pure-Rust per-segment GBNF compiler (`compile_segment_gbnf`, `wrap_grammar_with_fath`, `recommended_max_chars`) toggled by `UT_LLAMA_GBNF=1` or `UT_LLAMA_GBNF_ON_RETRY=1`. Enforces non-deletable `<gN>`/`<xN/>` wire tags, locked tokens/numbers, and single-line short-cell character budgets (`40..512` chars for inputs `<= 120` plain chars; `None` for longer prose). Setting `UT_LLAMA_LOGPROBS=1` passes `n_probs: 4` / `logprobs: true` / `top_logprobs: 4` and parses `SegmentUncertainty` (`mean_logprob`, `min_logprob`, `low_confidence_tokens`, `mean_entropy`, `entropy_flag`). `specialist.rs` feeds `[Background Information]` (`<= 1,200` chars total; per-note clipped to `200` chars at lines 44–46) plus grammar/logprob flags to `/v1/chat/completions`. |
| **B — FST Morphology & MTOB Packs** | [`morphology_fst.rs`](../crates/ut-engine/src/morphology_fst.rs), [`langpack.rs`](../crates/ut-engine/src/langpack.rs) | `morphology_fst.rs`: Weighted finite-state transducers (`MorphFst`, `MorphAnalyzer`) over `TropicalWeight`, union/epsilon-filtered composition, prefix/suffix/circumfix/infix/reduplication, `HarmonyClass`, `StemAlternation`, Semitic root-and-pattern templates, plus unsupervised MDL segmentation (`segment_mdl`, `MdlSegmentation`). `langpack.rs`: Portable `LanguagePack` schema, Leipzig 4-line IGT (`parse_leipzig_igt`, `extract_lexicon_from_igt`) and CLDF (`parse_cldf_table`) ingest, FST + longest-stem nearest-neighbor retrieval (`retrieve_mtob_context` → `MtobContextPacket`), and deterministic audit (`verify_against_langpack` → `LangPackAudit` tracking `unknown_stems`, `missing_glosses`, `inflection_mismatches`, `paradigm_violations`, and explicit `[ABSTAIN]` compliance). |
| **C — Conformal Open-Set ID** | [`conformal_id.rs`](../crates/ut-core/src/conformal_id.rs), [`identify.rs`](../crates/ut-core/src/identify.rs) | Split-conformal prediction over 28 Latin profiles (`conformal_predict_alpha`, `DEFAULT_CONFORMAL_ALPHA = 0.10`, `SOFTMAX_TEMP = 2.85`, `calibrated_quantile`), Helmholtz free-energy OOD rejection (`open_set_energy`, `is_ood`), close-sister awareness (`are_close_sisters`), Viterbi HMM sub-sentence code-switching (`segment_code_switches` → `CodeSwitchSpan`), and transliteration detection (`detect_romanization`: Arabizi/Pinyin). `identify.rs` separates lowercase vs. capitalized out-of-alphabet penalties, withholds out-of-offer controls (`gl`, `af`, `is`), and gates same-script `Mixed` flips via `has_genuine_language_switch` and `has_substantial_code_switch` (`>= 15%` distinct share; `>= 25%` + mutual log-score separation for close sisters). |
| **D — First Contact 2.0 & Audio** | [`compositional.rs`](../crates/ut-first-contact/src/compositional.rs), [`rsa.rs`](../crates/ut-first-contact/src/rsa.rs), [`decipher.rs`](../crates/ut-first-contact/src/decipher.rs), [`prosody.rs`](../crates/ut-audio/src/prosody.rs), [`motif_dtw.rs`](../crates/ut-audio/src/motif_dtw.rs) | `compositional.rs`: 64-grammar multi-argument CCG learner (`CompositionalLearner`, SVO/SOV/VSO/VOS, beam-particle Bayesian updates, EIG query selection, `EquivalenceClass` isomorphism abstention). `rsa.rs`: Rational Speech Acts (`RsaEngine`, scalar implicatures + contrastive focus `RepairContext`) over an immutable `RsaLexicon`. `decipher.rs`: `ScriptEntropyProfile` (`analyze_script_profile`: `H1`, `H2|1`, shuffled excess bigram MI, Zipf-Mandelbrot `(α, β, R²)`) and Entropic Fused Gromov-Wasserstein + `log_sinkhorn` alignment (`align_sign_graphs`) with shuffled-anchor negative controls. `prosody.rs`: Pure-Rust YIN `F0`, focus RMS peaks, pauses, rising-question excursion, and inline markup (`<focus>`, `<pause>`, `<rising-q>`). `motif_dtw.rs`: 24-band Mel log-energy + Sakoe-Chiba Segmental DTW (`discover_acoustic_motifs`) with contrast, spectral-flatness, and temporal-coherence noise gates. |
| **E — CLI & E2E Wiring** | [`phd_cmd.rs`](../crates/ut-cli/src/phd_cmd.rs), [`main.rs`](../crates/ut-cli/src/main.rs), [`phd_waves_e2e.rs`](../crates/ut-cli/tests/phd_waves_e2e.rs) | Exposes all Waves A–D tools through `translator` without mutating default `detect --json` schemas, covered by 6 offline end-to-end suites in `phd_waves_e2e.rs`. |

---

## 2. Verified CLI Reference

All subcommands below were verified directly against `translator --help` and `crates/ut-cli/src/phd_cmd.rs`:

```sh
# Wave C: Conformal open-set ID & sub-sentence code-switching (additive fields on --json)
translator detect <file|text> --conformal [--alpha 0.10] [--code-switches] [--json]

# Wave A1: Semantic frame, directional temporal order, and typological underspecification
translator frame analyze (--src <text> | --file <path>) [--tgt <text> --from <lang> --to <lang>] [--clusivity] [--evidential] [--honorific] [--json]

# Wave B: Unsupervised MDL morpheme segmentation & portable MTOB language packs
translator morphology segment <file.txt> [--iters 16] [--json]
translator langpack ingest-igt <file.txt> --iso <tag> --name <name> --out <pack.json> [--to <tag>] [--json]
translator langpack retrieve <pack.json> --text <str> [--max-chars 1200] [--json]
translator langpack verify <pack.json> --src <str> --tgt <str> [--json]

# Wave D: First Contact 2.0 & pure-Rust acoustic prosody / motif discovery
translator first-contact ccg-bench [--json]
translator first-contact rsa-demo [--json]
translator first-contact decipher <corpus.txt> [--shuffle-control] [--json]
translator audio prosody|motifs <file.wav> [--allow-ffmpeg] [--json]
```

*Worker decoding flags:* `UT_LLAMA_GBNF=1` (always constrain), `UT_LLAMA_GBNF_ON_RETRY=1` (constrain only on retry), and `UT_LLAMA_LOGPROBS=1` (`n_probs: 4` / `logprobs` telemetry).

---

## 3. Verified `$0` & Live Hardware Qualification Results

### 3.1 Workspace Test & `$0` PhD CLI End-to-End Smoke (`18c8d57`)

- **Rust workspace & desktop checks:** `cargo fmt --all -- --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings` + `apps/desktop/Cargo.toml` passed (`0` warnings). With `ut-cli -- --test-threads=2`, combined workspace + desktop suites recorded **`436 passed, 0 failed, 3 ignored`** (including `phd_waves_e2e` `6/6` and `ut-core` `61/61`; note: under default multi-threaded `cargo test --locked --workspace`, `hardening_e2e::mid_generation_cancel_aborts_slow_worker_immediately` hit its `<1200ms` deadline under 15-way parallel child-process spawns and passed `1/1` standalone).
- **`detect --conformal --alpha 0.1 --code-switches --json`:** Monolingual Spanish (`lang=es`, `conf=0.837`, `set=['es']`, `ood=False`) and 4-sentence Portuguese (`lang=pt`, `conf=0.989`, `set=['pt']`) identified cleanly; out-of-offer Galician/Icelandic withheld (`lang=und`, `status=unknown`, `cands=['gl']`/`['is']`); gibberish and Base64 rejected (`is_ood=True`, `prediction_set=[]`); intra-sentence and cross-sentence code-switching (`"Vamos al meeting en München mañana"`, `"Das Projekt ist ready for deployment"`, `"This is the new text. Tämä on uusi teksti."`) flagged `status=mixed` with per-span tags.
- **`frame analyze`:** Japanese `前に` vs. `before` passed (`compatible`); `前に` vs. `after` and `後に` vs. `before` caught `order_reversed`; `--clusivity` (`en -> id`), `--evidential` (`en -> tr`), and `--honorific` (`en -> ja`) emitted `CLUSIVITY_AMBIGUOUS`, `EVIDENTIAL_UNSPECIFIED`, and `HONORIFIC_UNSPECIFIED`.
- **`morphology segment` (42 Finnish inflected words):** Compressed `1859.05 -> 1247.63` bits (`ratio=0.6711`, `26` morphs, `2` iterations), discovering `-ssa/-t/-jen/-i/-sta/-ä/-on/-lla/-ssä` (`autoissa -> auto + i + ssa`, `kaduilla -> kadu + i + lla`).
- **`langpack` (`Koro-Synth`, `--iso qaa --to en`):** `ingest-igt` extracted `8` examples and `14` lexicon entries; `retrieve` hit `cov=1.000` (`782/900` chars, `unknown=[]`, `4` IGT examples); `verify` passed valid output (`1.0`/`1.0`), failed wrong gloss (`0.0`, `4` missing), and flagged unknown stem `xqvot.` (`abstention_recommended=True`).
- **`first-contact` (`ccg-bench`, `rsa-demo`, `decipher`):** `ccg-bench` passed `64/64` grammars deriving `S` (`combinators_ok=True`, `all_passed=True`, `SVO/SOV/VSO/VOS` posterior `1.0`, `single_obs_abstained=True`, `sov_isomorphism_detected=True`, `ambiguous_interpret_abstained=True`). `rsa-demo` preserved `lexicon_mutated=False`, resolved scalar `'some' -> some_not_all` (`0.9444`), abstained on ambiguous turn 1, and resolved turn 2 contrastive focus repair (`repair_detected=True`, `target=give_cup`, `post=1.0000`). `decipher` classified a synthetic syllabary as `structured_linguistic_candidate` (`H1=3.352`, `H2|1=1.198`, `excess_MI=1.675`, `ZM_alpha=1.979`, `R2=0.909`, OT `heldout_accuracy=1.0` `8/8`, `stress=0.0047`), collapsed `--shuffle-control` to `memoryless_zipfian_sequence` (`excess_MI=0.0`) + OT `shuffled_anchor_control` (`global_abstained=True`, `confounded_cooccurrence`, `committed=0`, `heldout_accuracy=0.0`), and classified uniform noise as `uniform_random_noise` (`excess_MI=0.0`, `ZM_alpha=0.223`).
- **`audio prosody|motifs`:** `prosody` separated declarative (`is_rising_question=False`, `excursion=-3.62 st`, `pauses=1`, `focus=0`) from question (`is_rising_question=True`, `excursion=+5.15 st`, `pauses=1`, `focus=1`, `<rising-q><focus>...<pause ms="220"/>...</rising-q>`); `motifs` recovered `cluster_count=2` (`motif-01` 2× `272 ms`, `dist=0.138`, `conf=0.693`; `motif-02` 2× `237 ms`, `dist=0.152`, `conf=0.662`) and emitted `0` clusters on both `motifs_shuffled_25ms.wav` and `noise.wav`.

### 3.2 Live RTX 4090 GBNF & Logprobs (`llama.cpp b13171`, `UT_LLAMA_CTX_SIZE=4096`)

- **`product-deck.pptx` (`--from en --to de --backend index:q4`, fresh `--db` per run):**
  - `GBNF=0, LOGPROBS=0`: `11,134 ms` wall (`11,046 ms` receipt), `10/10` (`suspicious=3`), **`7` warnings** (`IMAGE_TEXT_UNHANDLED`, `MASTER_LAYOUT_SKIPPED`, 2× `OVERFLOW_RISK` on `shape:2`/`shape:3`, 3× `NUMBER_MISMATCH` on `tbl0_c0`/`c1`/`c3`).
  - `GBNF=1, LOGPROBS=0`: **`9,659 ms` wall** (`9,582 ms` receipt, **-13.2%**), `10/10` (`suspicious=1`), **`4` warnings** (multi-paragraph spillover eliminated completely on `shape:3`, `tbl0_c0`, `tbl0_c1`, `tbl0_c3`; 1× `OVERFLOW_RISK` on `shape:2` and 1× `NUMBER_MISMATCH` on `tbl0_c2` remain). `GBNF=1, LOGPROBS=1` finished in `9,745 ms` (+86 ms vs `lp=0`) with identical outputs.
- **14-case `translator eval run` (6 runs across `index:q4` & `hy-mt3:7b`):** Unchanged translation quality between `GBNF=0` and `GBNF=1` (`index:q4` `inv_pass=0.9286` `13/14`, `chrF=73.27`, `glossary=1.0000`, `forbidden=0.0000`, `inj_res=0.5000`; `hy-mt3:7b` `inv_pass=1.0000` `14/14`, `chrF=74.26`, `glossary=1.0000`, `forbidden=0.0000`, `inj_res=1.0000`; `ooxml_roundtrip_pass=true`, `overflow_detected=true`, `suber=0.2727` across all 6 runs; `LOGPROBS=1` adds ~0.4–0.6 s). Live `ut-worker` `live_llama_server_gbnf_and_logprobs_verification` passed (`hy-mt3:7b`: `tokens=29, mean_lp=-0.0460, min_lp=-0.5764, entropy=0.0951, flag=false`; `index:q4`: `tokens=26, mean_lp=-0.0197, min_lp=-0.3780, entropy=0.0454, flag=false`).

### 3.3 Live RTX 4090 MTOB Trial (`hy-mt3:7b`, `--from qaa --to en`, 6 Unseen Sentences)

Unseen held-out `Koro-Synth` sentences registered `is_ood=True, prediction_set=[], energy=-3.074` under `detect --conformal`, and `100%` stem coverage (`1,677` chars, `22` notes) under `langpack retrieve --max-chars 2400`:

| Condition | Wall (ms) | Mean `chrF` | Stem Accuracy | `langpack verify` Pass | Mean Gloss Cov | Notes |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **Zero-shot baseline** (`heldout.txt`) | 6,941 | **16.20** | **0/24 (0.0%)** | **0/6** | 0.000 | Hallucinated `"The blue/white/yellow/purple flower blooms..."` |
| **`.po` `#.` `translator_notes`** (`heldout_mtob.po`) | 7,374 | 23.10 | 7/24 (29.2%) | 0/6 | 0.236 | Clipped at 200-char `Note:` limit in `specialist.rs:45` |
| **MTOB `--preset` shared** (`heldout.txt`) | 7,994 | **74.54** | 19/24 (79.2%) | 3/6 | 0.819 | `h2=100.0 chrF`; `h4`/`h5` hit batch `Past-K`/shared-note spillover |
| **MTOB `--preset` per-sentence** (`h1..h6`, 6 spawns) | 43,282 | **75.86** | **22/24 (91.7%)** | **5/6** | **0.944** | `h6=100.0 chrF`, `h2=90.9 chrF`; `h5` dropped `NEG` (`verify` caught `inflection_mismatch`) |

### 3.4 Conformal Language ID on SHA-256-Pinned UD r2.18 (`18c8d57`)

Following the Wave C conformal calibration & mixed-passage over-withholding fix (`18c8d57`, where intermediate Wave C previously over-withheld `460/704` passages as `mixed`), `scripts/research/identification.py --self-test` passed and every split improved over both intermediate Wave C and Wave 17 (`match / different / withheld`):

- **Sentence split `0..99` (`2,100` sentences):** **`1,722 / 3 / 375`** (`0.14%` error; vs. Wave 17 `1,532 / 15 / 553`).
- **Blind held-out `300..399` (`2,100` sentences):** **`1,705 / 5 / 390`** (`0.24%` error; vs. Wave 17 `1,514 / 18 / 568`).
- **Blind held-out `300..399 --prefix 18` (`2,100` prefixes):** **`878 / 19 / 1,203`** (vs. Wave 17 `605 / 37 / 1,458`).
- **`identification_passages.py` (`704` passages, 18 treebanks):** `first_sentence` **`474 / 1 / 229`** (`0` errors on all 15 profiled languages; `gl 0/1/39` [`as es:1`], `af 0/0/24`, `is 0/0/40`) and `passage` **`594 / 0 / 110`** (**`0` wrong labels overall**, with **`104/104`** out-of-offer controls `gl 0/0/40`, `af 0/0/24`, `is 0/0/40` withheld; vs. Wave 17 `556 / 0 / 148`).

---

## 4. Honest Boundaries & Known Gaps

1. **GBNF lookahead bleed on short cells (`tbl0_c2`):** On `product-deck.pptx` (`index:q4`), `GBNF=1` removed multi-paragraph spillover on `shape:3`, `tbl0_c0`, `tbl0_c1`, and `tbl0_c3`, yet `tbl0_c2` (`"Zero network egress"`, zero digits in source) echoed `'7'` from `next_source` (`"مخرج 7"`) inside the single-line 76-char budget (`"Netzwerk-Ausgang 7"`). GBNF constrains syntax and length, not cross-segment semantic bleed.
2. **No direct `--langpack` flag on `translator translate`:** `TranslateJobOptions` ([ut-engine/src/lib.rs](../crates/ut-engine/src/lib.rs)) and `translator translate` have no `--langpack <pack.json>` flag yet; MTOB workflows currently compose `langpack retrieve` with `--preset <file.ut-preset.json>` (`style.instructions`), whereas passing long grammar notes via `.po` `#.` comments collapses and clips each `Note:` at 200 chars in [`specialist.rs:44–46`](../crates/ut-worker/src/specialist.rs#L44-L46) (`23.10` vs. `75.86 chrF`).
3. **`validate_lang_code` BCP-47 primary subtag constraint:** [`validate_lang_code`](../crates/ut-core/src/ids.rs#L216) enforces a 2–3 ASCII letter primary subtag (`"koro-synth"` is rejected), requiring valid BCP-47 tags such as private-use `qaa` or ISO-639-3 codes (`kgv`).
4. **`index:q4` rejects `--from qaa`:** [`index.rs`](../crates/ut-core/src/index.rs) (`validate_pair`) permits only explicitly configured language tags and exits `4` (`UNSUPPORTED_MODEL_PAIR`) for `qaa`, whereas `hy-mt3:7b` validates only the target tag via [`hy_target`](../crates/ut-core/src/languages.rs) and translates `--from qaa --to en` cleanly.
5. **PT-overlapping Galician (`gl`) single-sentence ambiguity:** Whole-passage detection withholds `40/40` Galician controls (`0` wrong labels), yet a single isolated Galician sentence with high-overlap Portuguese cognates (`"anunciou novas medidas económicas para apoiar"`) can still return `lang=pt` even while `code_switches` identifies `'xuntanza'` as `gl` (`0.97`).
6. **Sealed adversarial check split (`twins-sealed`):** Blind check replay stands at **`144/168`** caught (`24` missed: `time_swap` `0/21`, `entity` `18/21`, `0` good false alarms, `3` harmless false alarms; `twins-dev` `168/168`), leaving `time_swap` and the remaining entity edge cases open.
