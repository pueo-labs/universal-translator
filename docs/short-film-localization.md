# Context-Aware Short-Film Localization (English <-> Japanese)

This workflow validates a 45 to 75 second humorous, affectionate short-film script offline by linking source English lines, neutral placeholder visual shot metadata, Japanese spoken narration and captions, reveal windows, and targeted single-beat repair continuity inside the existing `.utset` v1 project format ([Issue #48](https://github.com/pueo-labs/universal-translator/issues/48)).

## Reuse of `.utset` and existing commands

No parallel project format is introduced. A standard `.utset` v1 file may embed an optional `"storyboard"` block containing stable `beat_id` values, shot IDs, synthetic shot SHA-256 digests, visual scale labels (`ordinary`, `absurd_hyperbole`, `warm_closing`, `title_card`), narrator stance (`understated_deadpan`, `matter_of_fact`, `affectionate_warm`, `bragging`, `serious_factual`), explicit localization mode (`adapt_humor` vs `translate_faithful`), reveal windows, optional offstage English glosses, and protected facts.

Existing `.utset` files without a `"storyboard"` block (such as [office-lights.utset](examples/office-lights.utset)) keep the same project format and remain valid inputs to ordinary script checks.

## Synthetic fictional fixture

[craftsman-year-end.utset](examples/craftsman-year-end.utset) is a frozen 10-beat (~60.8 s) synthetic fixture featuring entirely fictional adult characters (Kenji and Haruko) and neutral placeholder shot descriptions. No private media, real names, real voices, or simulated native listener opinions are included.

The closing Japanese greeting (`おかげさまで、今年も元気に過ごせました。皆さん、どうぞよいお年を。`) is recorded as an independently reviewable candidate rather than a universal translation.

## CLI verification and targeted repair

Validate the synthetic short-film storyboard, WebVTT caption reading load, typography, reveal timing, and embedded `ComedyBrief` offline:

```sh
translator comedy check docs/examples/craftsman-year-end.utset --json
```

Apply a non-destructive single-beat repair by `beat_id`, verify that untouched beats keep identical IDs, timings, digests, voice continuity, and byte-identical earlier WebVTT cues, and optionally export the repaired `.utset` and WebVTT captions:

```sh
translator comedy repair docs/examples/craftsman-year-end.utset \
  --beat-id beat-10 \
  --text "[600] おかげさまで、今年も穏やかに過ごせました。皆さん、どうぞよいお年を。" \
  --out repaired.utset \
  --vtt-out repaired.vtt \
  --json
```

Compare two `.utset` revisions (catching unguarded wholesale rewrites that mutate untouched beats or drift earlier cues):

```sh
translator comedy diff docs/examples/craftsman-year-end.utset repaired.utset --json
```

## Frozen development and held-out contrast splits

Two frozen English-to-Japanese text/shot contrast splits exercise 12 original development cases and 12 disjoint held-out cases across nine phenomena (`visual_irony_deadpan`, `humble_self_praise`, `untranslatable_wordplay`, `setup_callback`, `affectionate_teasing`, `ending_greeting`, `code_switching`, `audience_register`, and `title_caption_reading`) covering both `voiceover` and `dialogue` delivery:

- Development split: [short-film-contrasts-dev.json](eval/short-film-contrasts-dev.json) and [short-film-contrasts-dev-baseline.json](eval/short-film-contrasts-dev-baseline.json)
- Independent held-out split: [short-film-contrasts-heldout.json](eval/short-film-contrasts-heldout.json) and [short-film-contrasts-heldout-baseline.json](eval/short-film-contrasts-heldout-baseline.json)

Run either split deterministically offline:

```sh
translator eval short-film --file docs/eval/short-film-contrasts-dev.json --baseline docs/eval/short-film-contrasts-dev-baseline.json --json
translator eval short-film --file docs/eval/short-film-contrasts-heldout.json --baseline docs/eval/short-film-contrasts-heldout-baseline.json --json
```

Each case scores:

- `good`: context-aware localized beats (expected 0 alarms)
- `harmful`: planted failure such as broken deadpan boasting, unintended past-effort implication ("tried harder"), literal gym slogans, premature punchline exposure before the visual reveal window, invented hyperbole under `translate_faithful` / `serious_factual` mode, untranslated pun leaks, register mismatch, or Japanese reading/typography errors
- `harmless`: natural paraphrase preserving meaning, contrast, timing, and protected facts (expected 0 alarms)
- Counterfactual visual and timing controls: `no_context_control` (omitted visual context), `swapped_visual_control` (ordinary visuals paired with a deadpan visual-reveal beat), and `premature_timing_control` (identical words delivered before `reveal_window_ms`)

The ordinary script guard (also used by short-film validation and revision diffs) reports `READING_NUMERIC_CONTRADICTION` for a known disagreement inside an explicit `{display|reading}` annotation, such as `{10分|ごふん}` (caption: ten minutes; requested spoken reading: five minutes). The deliberately finite comparison covers exact ASCII or full-width decimal minute labels 1 to 59, without mixed widths or leading zeroes, against complete hiragana minute readings formed from an enumerated tens and unit vocabulary. It includes the documented alternative readings for four, eight and ten-minute multiples but does not claim to recognize every legitimate pronunciation. The [Japan Foundation's Irodori vocabulary list](https://yg.jpf.go.jp/wp-content/uploads/2021/06/wordlist_X.pdf#page=46) and [minute-counter lesson](https://www.kyozai.jpf.go.jp/kyozai/material/BTS00009/ja/render.do) document the counter forms and variants; its [Irodori lesson 13](https://md.jpf.go.jp/userfiles/file/2022/Nihongo/IRODORI%20PDF/17.-%20X_L13_es.pdf#page=8) and [Marugoto grammar guide](https://md.jpf.go.jp/userfiles/file/2018/Lengua%20Japonesa/Gramatica/A1-JP_rev.pdf#page=38) provide additional examples. It does not infer the intent of homographs such as 十分, other counters, multi-unit or approximate duration phrases, partial annotations, unknown readings, or actual synthesized speech. No warning is not proof of equivalence. This is a review diagnostic, not an automatic rewrite or new translation model.

Caption timing reports both Netflix Japanese 4.0 CPS as an informational reference point (`exceeds_netflix_ja_cps_ref`) and phone-layout readability bounds without treating external style guides as universal rules.

## Qualification boundaries (what remains open)

Every JSON report carries an explicit `qualification_boundaries` block stating:

- `automated_offline_checks_only: true`
- `native_japanese_reviewer_verified: false`
- `live_audio_voice_rendered: false`
- `blinded_viewing_study_collected: false`
- `synthetic_fictional_fixture_only: true`

Automated offline validation checks structural grounding, protected facts, reveal timing, caption readability, and single-beat repair continuity. It does not substitute for voluntary native Japanese listener/viewer review, live local Japanese voice synthesis (`scripts/local_voice.py` with `pyopenjtalk-plus` or an installed local voice), or a counterbalanced blinded viewing and listening study (`scripts/listening_study.py`).
