# *Blade* (1998/2002) Vampire Language & *Book of Erebus* `$0` Validation Lab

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
