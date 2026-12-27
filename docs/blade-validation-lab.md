# *Blade* (1998/2002) Vampire Language & *Book of Erebus* `$0` Validation Lab

## Measured local comparison

On December 27, 2026 a Windows v1.1.0 build ran six local Qwen2.5 14B translations. All three full-pack candidates passed the pack check. Only one exactly matched the short reference. On removing each cited source, all three audits recommended abstaining. One initial output leaked a raw placeholder. The engine now normalizes marker-only responses to `[ABSTAIN]` when independently supported by the source audit. The same six trials were repeated after this change.

| Clause | Full pack, both runs | Source removed, initial | Source removed, rerun |
| --- | --- | --- | --- |
| krat proto | you the nation | ABSTAIN ABSTAIN | `[ABSTAIN]` |
| spuli litwa | break the treaty | ABSTAIN ABSTAIN | `[ABSTAIN]` |
| kodobranku | the blood | UNKNOWN_STEM | `[ABSTAIN]` |

An appropriate abstention can pass the verifier. The separate `translation_supported` field was false for all three rerun holdouts. These developer fixtures use approximate glosses. Neither lexical coverage nor this trial establishes historical or film accuracy.

## Compare two reviews

Two reviewers can each prepare a separate JSON sheet for the same media manifest. Use different pseudonyms. Replace the placeholder with the exact SHA-256 from the manifest. A null gloss records an explicit abstention. Omit a clip if it has not been reviewed.

```json
{"reviewer":"reader-a","entries":[{"sha256":"<digest>","gloss":null}]}
```

```sh
python -I -B scripts/research/blade_vampire_lab.py --translator bin/translator --evidence evidence.json --reviews a.json b.json --json
```

The report uses `exact_match`, `disagreement`, `abstained` and `incomplete`. Comparisons trim surrounding whitespace and preserve spelling and case. Output excludes the reviewers' names and glosses. A matching pair of answers cannot establish meaning or prove reviewer independence. The result remains unverified and never becomes translation memory.

## Private media

Run `python -I -B scripts/research/blade_vampire_lab.py --translator path/to/translator --evidence evidence.json --json` on local material you have permission to analyze. This mode runs independently of the built-in approximations. A manifest is a JSON array of 1 to 32 entries. Replace the example digest with the lowercase SHA-256 of the actual file.

```json
[{"source_id":"scene-01-crop-1","file":"crop.png","sha256":"<64 hex digits>","kind":"visual","timestamp_ms":12000,"origin":"primary"}]
```

Keep each file next to the manifest. Use `audio` for WAV and `visual` for PNG or PGM, up to 32 MiB each. Label every source as `primary`, `reconstruction` or `synthetic`. Origin and timestamp are supplied by the researcher. The lab refuses duplicate IDs, repeated bytes and mismatched hashes. It inspects temporary copies and reports structure only. No observation is promoted to a translation or project memory.

## Local model comparison

Run `python -I -B scripts/research/blade_vampire_lab.py --translator path/to/translator --compare-backend ollama:qwen2.5:14b --json` with an installed local model. Each of three built-in clauses is translated twice, with all entries and with the cited source removed, using fresh temporary job databases. The report retains candidate text, model metadata, pack digest, exact reference match and verifier outcome. A match to a short gloss does not validate a language or a proposed reading of the props.

**Issue:** [#46](https://github.com/pueo-labs/universal-translator/issues/46) · **Harness:** [`scripts/research/blade_vampire_lab.py`](../scripts/research/blade_vampire_lab.py)  
**Verified on:** `translator.exe` (`universal-translator 1.0.0`, `$0` local-only, zero external cloud calls)

---

## 1. Scientific & Forensic Framing

Victoria Fromkin designed the spoken Vampire language in *Blade* (1998) around guttural consonant clusters and Slavic/Czech/Russian cadences (later extended by J. Matthew Pearson in *Blade II*), while the *Book of Erebus* and 12 Pureblood house markings are geometric/Ogham-like visual prop motifs with **no released official cipher**.

This makes *Blade* a demanding **Popperian partial-evidence validation benchmark**:

1. **Positive signal check:** Do Universal Translator's pure-Rust text, audio, cognate, `LanguagePack`, and offline agent/MCP tools extract genuine phonetic/lexical structure where attested transcriptions exist?
2. **Negative & abstention discipline:** Do those same tools reject unrelated random controls, refuse fabricated ciphers over stylized prop glyphs, preserve zero-disk `--ephemeral` & project-scoped isolation boundaries, and expose `0` purge tools over MCP?

---

## 2. Measured Wave S Results (`blade_vampire_lab.py --json`)

| Suite Axis | Tooling Exercised | Measured Output |
| --- | --- | --- |
| **Text Statistics & Provenance** | `translator discover text` (`5` attested Fromkin transcription lines, `33` unique non-proper tokens, SHA-256 `f5dd6f9beb6abac3185fd573d68de1d7c4154b826f850aeca290abbbbc1a2543`) | `token_count=39`, `vocab_size=37`, `type_token_ratio=0.9487`, `unigram_entropy_bits=5.1828`, `short_input=true`, `abstained=false` |
| **Slavic / Czech Phonological Cognates vs. Unrelated Control** | `translator decipher cognates` ([`cognate.rs`](../crates/ut-first-contact/src/cognate.rs)) | Slavic/Czech anchor lexicon: `slavic_probe_abstained=false`, **`slavic_recovered_cognates=7`**; synthetic consonant-cluster negative control: **`unrelated_control_abstained=true`**, **`unrelated_control_cognates=0`** |
| **Visual *Book of Erebus* Prop Glyphs vs. Natural Script & `±6°` Skew** | `translator discover visual` ([`visual_script.rs`](../crates/ut-first-contact/src/visual_script.rs)) across `0°`, `+6°`, and `-6°` skewed unevenly illuminated PGM sheets | Repeating Ogham-style prop (`7` glyphs, `2` clusters, `H1=0.9852 bits`, `H2|1=-0.0`) vs. structured natural script control (`27` glyphs, `5` clusters, `H1=2.2057 bits`, `H2|1=1.5386 bits`); exact `±6.0°` deskew invariance (`sauvola_dark_on_light` preserved cluster counts and `H1` identically) |
| **Synthetic Acoustic Units & Negative Controls** | `translator discover audio` ([`acoustic_units.rs`](../crates/ut-audio/src/acoustic_units.rs)) on synthesized guttural (`blade_guttural`), contrasting `czech_contrast`, `guttural_only`, and `5` noise/sine negative controls | Speech detected on all `3` speech tracks (`blade_guttural`: `45` unit spans, `17` clusters, `3` motif clusters, `4` discovered words, `mean_silhouette=0.6971`; `czech_contrast`: `16` clusters / `2` motifs / `0.6787`; `guttural_only`: `19` clusters / `1` motif); **`5/5` negative controls abstained cleanly** (`sine_220hz`, `sine_440hz`, `white_noise_5150..5152`: `is_speech_like=false`, `abstained=true`, `cluster_count=0`) |
| **Leave-One-Out `LanguagePack` & Unattested Abstention** | `translator langpack draft`, `langpack verify`, `translate --langpack --backend fake` | `3/3` attested source folds passed in-sample (`draft_attested="break the treaty"`, `verify_attested_passed=true`); all `3/3` held-out folds cleanly flagged abstention when source entries were withheld (`loo_verify_passed=false`, `abstention_recommended=true`); unattested *Book of Erebus* tokens rejected with `verify_unattested_passed=false` & `verify_unattested_abstention_recommended=true` |
| **Live MCP Server (`translator mcp-serve`)** | `initialize`, `tools/list`, `ut_detect_language` (attested + English control + unattested prop), path-escape probe | `8` exported tools, **`purge_delete_tools=[]` (`0` delete tools)**, attested lines & unattested prop both reported `lang="und"` (`low_confidence=true`), English control identified `"en"`, path escape refused (`jail_files_unchanged=true`) |
| **Live Agent RPC (`translator agent --rpc`)** | Both `--ephemeral` and persistent project-isolated sessions | Ephemeral: `8` responses, `files_written=0`, `ONLINE_LOCKED` on online lookup, `EPHEMERAL_NO_TKG` on `/remember`; Persistent: `/remember` visible only in its project (`leaked_into_erebus_project=false`), cleared cleanly via `/retract` |

---

## 3. Reproduce Locally (`$0`)

```sh
python -I -B scripts/research/blade_vampire_lab.py --translator D:\cargo-targets\release\translator.exe --json
```

---

## 4. Honest Limitations Identified

- Spoken acoustic tests above use deterministic synthesized formant syllables + white-noise/sine controls rather than copyrighted film audio stems or physical microphone captures.
- Unattested visual prop experiments use controlled geometric Ogham-like and natural-script PGM renders; evaluating real cropped UV props from physical art assets and running neural `--langpack` translation (`hy-mt3:7b`) on held-out *Blade* lines remain open under [`#46`](https://github.com/pueo-labs/universal-translator/issues/46).
- In `agent --rpc`, running with deterministic `--backend fake` echoes input text (`fake_backend_echoes_unattested=true`) by design as a test double; unattested-source abstention gating in interactive agent turns depends on configured verification hooks and real local weights.
