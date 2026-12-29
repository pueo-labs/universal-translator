# Would you perform this in Japanese?

## Blind listening study

Render three PCM WAVs from the same incident, using simple prompting, Preview 15 and the current workflow. Keep the language, voice, sample rate, channel count and sample width consistent. Use distinct recordings, each at most 64 MiB. Record the room, brief and delivery conditions separately.

```sh
python -I -B scripts/listening_study.py prepare room-a --simple simple.wav --preview15 earlier.wav --current current.wav --listeners 6
python -I -B scripts/listening_study.py score room-a
```

The [study tool](../scripts/listening_study.py) creates a new directory and balances all six playback orders for every complete group of six. Give each listener only their own randomly named subdirectory. Keep `private-key.json` with the facilitator until ratings are locked. WAV metadata is stripped. Spoken clues and recognizable voices can still reveal a condition.

### Listen and return ratings

Open `listen.html` in the listener's extracted folder. Keep the three WAV files beside it. Choose **English** or **日本語**, play each clip and rate the items. **Skip** leaves an item unanswered. Change clips to review earlier entries. **Save ratings** on the third clip downloads a JSON file. Return that file to the facilitator. The page sends nothing over the network. Closing it discards any unsaved entries.

Collect the JSON files for one room in a separate directory. Keep the original listener folders and private key intact. A facilitator can also enter CSV answers for listeners who prefer paper. Use one format per listener.

```sh
python -I -B scripts/listening_study.py score room-a --returns room-a-answers
```

The scorer checks the packet identifier, playback order and original audio digests. It rejects unknown packets, duplicate responses and conflicting CSV and JSON answers. These checks catch mix-ups. They cannot prove who listened. `received` counts returned JSON files and nonblank CSV sheets. For each item, `current_minus_baseline` compares ratings from the same person only when both scores exist. A positive difference means a higher score, which is undesirable for discomfort and repair time. The count may differ by item. Review each room separately.

### Facilitator checklist

1. Give the same context to each listener. Play 1, 2 and 3 in order. In `ratings.csv`, score meaning preserved, surprise, willingness to perform, delivery and discomfort independently from 1 (low) to 5 (high). Higher discomfort is worse.
2. Time any repair in whole seconds. Use zero for an observed attempt requiring no changes. Leave unobserved values blank and record failures or objections in notes. Keep the original clip names.
3. Return each sheet to its original folder. Score after the session. Inspect counts, medians, ranges, missing answers and notes. Compare live delivery separately in another room with a fresh directory and independent listeners.

Generated fixture tests exercise assignment and scoring only. The study has no listener ratings until someone fills in the sheets.

[Priority 1, issue #13](https://github.com/pueo-labs/universal-translator/issues/13) · [Roadmap](../ROADMAP.md) · Updated December 27, 2026 (`v1.1.0`)

Bring a situation, an existing joke or a rough set. Leave with a version you can actually say to a particular audience, a recording to rehearse against and a way to change one line after a show. The first test is an English-speaking performer addressing peers in Japanese. A Japanese-speaking writer starting from Japanese gets the same tools without a translation step.

**Preview 15 baseline.** [Make a joke](local-models.md#humor-and-language-practice) already takes ordinary material. The [worker](../crates/ut-worker/src/assistant.rs) asks for three drafts, then one short answer. Each call is capped at 640 generated tokens. [Desktop](../apps/desktop/src/assistant.rs) supports revision. [Read aloud](../scripts/local_voice.py) has English, German and French voices. The initial pilot below used a separate script. Preview 16 adds Comedy and Japanese rehearsal.

## Try the development build

Choose **Comedy** in the sidebar. To try it without generating text, choose **Open set** and select [office-lights.utset](examples/office-lights.utset) in the extracted archive under `docs/examples`. You can also launch `bin/ut-desktop --open-set docs/examples/office-lights.utset` from the archive root. Opening a set loads text without starting inference or speech.

To write an original draft, choose **New set** if a script is open. Pick Japanese and an installed local Ollama chat model. Type a situation, attach a document or use a picture with a vision model. Open **Brief details** to record structured `ComedyBrief` fields (`venue`, `relationship`, `persona`, `language_level`, `protected_facts`, `comic_target`, and `boundaries`, persisted as `brief_details` inside `.utset` snapshots), or fill **Audience** and **Keep exact text** directly. The literal check verifies kept words and protected facts across `{display|reading}` markup without guessing unstated contradictions.

Choose **Three angles** to explore ideas. Put the chosen angle into the follow-up, switch to **Adapt a joke**, **Dialogue**, **One minute** or **Five-part set**, then request a new version. The set uses a private outline and five separate requests for eight lines each. It checks repeated endings and retries an incomplete or rejected section once. Durations are targets. Keep an eye on the timer after rendering.

Edit in the right pane. **Check script** runs the offline `guard_comedy_script` / `check_script` parser and validator (counting beats and moras, estimating spoken duration from text length and cues, spotting 36 unannotated homograph reading traps such as `十分`, `一日`, `何`, `明日`, `今日`, `市場`, `大人`, `間`, flagging stage directions, duplicate lines, `MISSING_PRE_PUNCHLINE_PAUSE`, or `CUMULATIVE_BREATH_OVERLOAD`, checking `{display|reading}` against **Keep exact text** and `brief_details` protected facts, validating register/format/boundaries/pun-fallback markers, and computing pause ratios + `pace_summary` alongside broken setup/callback links across `diff` edits). Editing a Comedy draft marks it dirty and atomically saves recovery state to `.utset.autosave` outside `--ephemeral` paranoid mode so starting **New set** or closing the window prompts before discarding unsaved edits and crash recovery restores edits automatically on reopen; **Save** and **Save set** clear both the dirty state and `.utset.autosave`. **Save set** creates a new local `.utset` with the text, room, `brief_details`, feedback, format, exact phrase and language pair. Choose **Open set** from an empty Comedy draft to resume. Reattach pictures or documents for a new model run. **Compare drafts** switches between the current and previous scripts after a rewrite. Only one previous script is held in memory. Save each version you want to keep before starting another draft. Manual edits leave other lines intact. Check callbacks yourself.

### Listen and revise

[Configure the helper](local-models.md) with an isolated Python 3.12 environment. For Japanese install `pyopenjtalk-plus==0.4.1.post11`, `numpy==2.5.5` and `sudachidict-core==20261015` there. Playback also requires sounddevice. Point `UT_VOICE_MODELS` to an existing directory even if you only use the bundled Japanese voice. For a source build set `UT_VOICE_SCRIPT` to the absolute path of `scripts/local_voice.py`. Nothing is installed by the app. Optional ONNX prediction for 何 was unavailable in this test. Listen for reading errors.

Use **Rehearse** after reviewing the draft. **Export rehearsal** asks for a new folder name. It writes a 16 kHz mono PCM16 WAV, the editable script, WebVTT and a JSON cue sheet (`cues.json`) with sample boundaries and per-cue `voice_profile` metadata. For Dialogue, choose **Both parts**, **I speak A**, or **I speak B** in **Dialogue rehearsal** and press **Rehearse**. `scripts/local_voice.py` differentiates `Role::A` (`0.0` semitones, `1.0x` speed) vs `Role::B` (default `-3.0` semitones, `1.06x` speed via `--role-b-semitones` / `--role-b-speed`, or optional `.htsvoice` files via `--ja-voice-a` / `--ja-voice-b`), and **Export rehearsal** caches `(role, reading)` pairs separately. In practice mode (`--practice A` or `--practice B`), the helper replaces your chosen role's lines with silence of the same length while keeping the partner's cues audible. Speaker prefixes are visible in captions and silent in the recording. Other text is spoken, so remove stage notes. Put the pause first, followed by an optional role and the words. A line without a cue gets 180 ms of extra silence except at the start. The allowed range is 0 to 5,000 ms.

```text
A: {10分|じゅっぷん}ごとに手を振る係を雇ったんだ。
[600] B: スイッチ買えよ。
```

### Use the CLI

Validate a script or `.utset` file offline (with optional `ComedyBrief` guard flags `--brief`, `--audience`, `--protected-fact`, and `--pun-source`), compare revisions beat-by-beat, compare pacing takes (`--compare-takes`), or diff two saved rehearsal folders without a model or Python audio packages:

```sh
translator comedy check docs/examples/office-lights.utset --json
translator comedy check docs/examples/craftsman-year-end.utset --json
translator comedy check script.txt --brief brief.json --audience "Tokyo office peers" --protected-fact "10分間動かないと電気が消える" --pun-source "hang up" --keep "10分間動かないと電気が消える" --setup "手を振る" --target-seconds 60 --json
translator comedy diff before.txt after.txt --setup "手を振る" --dialogue --json
translator comedy repair docs/examples/craftsman-year-end.utset --beat-id beat-10 --text "[600] おかげさまで、今年も穏やかに過ごせました。皆さん、どうぞよいお年を。" --json
python -I -B scripts/local_voice.py --check-script < script.txt
python -I -B scripts/local_voice.py --compare-takes script.txt --lang ja --take-a-speed 1.0 --take-b-speed 1.15
python -I -B scripts/local_voice.py --diff first second
```

See [short-film-localization.md](short-film-localization.md) for the synthetic 45-75s short-film storyboard fixture, deadpan contrast controls, and frozen development/held-out contrast splits.

Run this PowerShell example in a clean folder with UTF-8 output and a configured helper. Choose a fresh filename or directory for each export. To try another ending, edit the last line in `script.txt` between the two renders. The second command with `--reuse` uses the earlier local audio for unchanged `(role, reading)` pairs (and invalidates Role B automatically if `--role-b-semitones` or `--ja-voice-b` changes). Only use a trusted take with the desired voice. Leave out `--reuse` when changing voices or dictionaries.

```powershell
$OutputEncoding = [Text.UTF8Encoding]::new($false)
translator comedy "Our office lights switch off after ten minutes unless someone waves. New staff mistake the wave for a friendly welcome." --from en --to ja --backend ollama:qwen2.5:14b --audience "Tokyo office peers, new hire, target the system" --keep "10分間動かないと電気が消える" --format set --out script.txt
Get-Content script.txt -Raw -Encoding utf8 | & $env:UT_VOICE_PYTHON -I -B $env:UT_VOICE_SCRIPT --models $env:UT_VOICE_MODELS --lang ja --bundle first
Get-Content script.txt -Raw -Encoding utf8 | & $env:UT_VOICE_PYTHON -I -B $env:UT_VOICE_SCRIPT --models $env:UT_VOICE_MODELS --lang ja --bundle second --reuse first
Get-Content script.txt -Raw -Encoding utf8 | & $env:UT_VOICE_PYTHON -I -B $env:UT_VOICE_SCRIPT --models $env:UT_VOICE_MODELS --lang ja --rehearse --practice A --speak partner-only.wav
```

**Development measurements.** On this Windows machine, Qwen2.5 14B and the Japanese helper rendered an eight-line story in 57.06 seconds, six dialogue turns in 33.81 seconds and a 40-line set in 259.895 seconds. A different last line and pause gave 257.83 seconds. All 39 other lines retained identical PCM hashes. These are audio lengths, not inference times. The exact number alone survived a draft that reversed the effect of waving. Pinning the full Japanese condition made it appear literally. In Wave K `v1.0.0` qualification (`#238`) with `pyopenjtalk-plus 0.4.1.post11` (`48000` Hz), a 6-beat A/B Japanese take rendered `15.48s` (`247,680` frames at 16 kHz; `Role::A` `0.0st/1.0x` vs `Role::B` `-3.0st/1.06x`), identical text `"スイッチ押す係です。"` produced distinct audio hashes (`a8e8f517064a90df` vs `0f814cf6374a6308`), `--compare-takes` (`1.0` vs `1.15`) measured `15,480 -> 13,755ms` (`-1,725ms`, pause ratio `0.1421 -> 0.1599`), `--reuse` + `--diff` after 1 beat edit hit `exact_pcm_reused=5, changed_or_new_pcm=1` (`unchanged=5, reworded=1, delta_ms=-490`), `--practice A`/`B` matched exact silent partner slices (`PRACTICE_A_B_EXACT_MATCH: True`), and missing-voice `-I -B` exited `2` leaving zero bundle and untouched script SHA-256. No native audience rating, live performance, installed independent Japanese neural voices, or automatic semantic guarantee is implied.

## What makes the work hard

A punchline often makes two interpretations possible, then makes you abandon the one you chose. Consider a new hire who waves back at a friendly colleague. Ten minutes later it happens again. When the new hire waves first, the lights come on. The arms did exactly what we saw. What changes is **who the greeting was for**. Put the sensor in the first sentence and the audience never gets to make the mistake.

A translation can preserve every event and destroy that sequence. A pun adds another constraint. The surrounding story and the immediately preceding words can favor different meanings of the same sound. [He, Peng and Liang](https://aclanthology.org/N19-1172/) studied that contrast in English pun generation. If the sounds separate in Japanese, try a different ambiguity or a visual misunderstanding. Show the performer what was traded away. Keep a literal gloss available offstage.

Three observations shape the design.

- **Keep the speaker recognizable.** [Naomi Watanabe](https://theiroha.com/blogs/entertainment/making-america-laugh-naomi-watanabe/) describes rewriting, memorizing and rehearsing new English lines at her own conversational level. [Meshida](https://otakuusamagazine.com/japanese-standup-comedian-meshida-on-translating-manga-and-what-hentai-really-means/) contrasts his internet company with a traditional workplace. Ask what happened in this office. Nationality alone tells us very little about this room.
- **Separate writing from timing.** In [50 M-1 routines](https://www.jstage.jst.go.jp/article/mathling/35/3/35_54/_article/-char/en), higher evaluations were associated with a quicker corrective turn after a comic deviation. That measures sequence. A [Japanese conversation experiment](https://www.jcss.gr.jp/meetings/jcss2018/proceedings/pdf/JCSS2018_sP2-5.pdf) found learners preferred earlier reactions than native speakers. That concerns elapsed time. A correction can be the very next line and still benefit from a silent look. Test both.
- **Make extra model calls earn their cost.** In [SemEval 2026](https://aclanthology.org/2026.semeval-1.454/), a simply prompted baseline tied for first across subtasks in human comparisons. Those were short tasks in English, Spanish and Chinese, with a caption task too. Japanese stage performance remains an open question. Compare against one good prompt before adding more stages.

## A performer's workflow

| Stage | What the performer does | What Universal Translator should offer |
| --- | --- | --- |
| 1. Describe the room | “Tokyo office party, peers, conversational Japanese, one minute. I am the overeager new hire. Make fun of the system. Leave real colleagues out.” | Let someone paste a note, select a document passage, confirm a picture description or use a reviewed transcript. Start with editable assumptions. Ask only when the answer changes the material. |
| 2. Find the premise | Decide which facts are essential and what may be invented. | Pin the sensor, ten minutes and waving. Mark the new hire and duty roster as inventions. For an existing joke, mark who knows what, the expected ending, reveal and target. For a story with no joke, offer tensions first. |
| 3. Pitch angles | Pick an interpretation worth trying. | Show three short pitches with different mechanisms. A mistaken greeting, a staffing plan for the lights, or an efficiency award for the employee who moves most. Drop pitches that still work unchanged if the sensor becomes a coffee pot. |
| 4. Rewrite for the room | Decide whether the original assumption is shared. Read the line out loud. | Try keeping the reference, replacing only the unfamiliar assumption, or writing a fresh line for the same effect. Write directly in the target language. Offer a private gloss, pronunciation and a shorter version the performer can say in one breath. |
| 5. Build the set | Place a quick opening laugh, develop the strongest idea, connect bits and finish on a return to the opener. | Draft a beat at a time. Show where a listener learns each fact. Keep two optional follow-up lines and a short exit. Let the performer lock a successful passage. |
| 6. Rehearse | Listen without seeing the words. Mark the precise moment of confusion, dead air or an early reveal. | Loop two adjacent lines. Change a reading, breath, pause or cue independently. Offer a slow practice version and a stage-speed take. Show rendered duration with a separate allowance for laughter. |
| 7. Try the room | Have someone retell what they heard before explaining the joke. Try again with a different audience. | Keep private, optional notes per performance. If listeners guessed early, move the clue. If they missed the word, change its reading or diction. If they understood and did not laugh, change the angle. Preserve the old take. |

### Same material, different jobs

These original drafts are listening candidates. Their reception is untested.

**Quick line for peers**. うちの会社、みんなが仕事に集中すると、まず照明が帰ります。
“When everyone at our company gets down to work, the lights are the first to clock out.” This version needs a follow-up about the sensor for a room unfamiliar with the office.

**Solo story for outsiders.** Hide the sensor until the first wave switches on the light. Let the narrator solve a petty problem with a duty roster. The manager requests automation. The obvious solution is the old switch. At the end a new employee waves back, just like the narrator. The apparent welcome becomes an assignment. The [rehearsal script](#repeat-the-audio-test) below plays this version.

**Optional two-person exchange.** A *boke* introduces a skewed premise. A *tsukkomi* calls it out for the audience. Here two peers speak everyday Japanese. Let the performer choose another register or regional variety. Do not automatically add a Kansai accent or turn every Japanese set into manzai.

| Role | Spoken line | Private gloss |
| --- | --- | --- |
| A | うちの照明、十分間動かないと消えるんだよ。 | Our lights go out after ten minutes without movement. |
| B | うん。 | Right. |
| A | だから一人、手を振る係を雇った。 | So we hired someone to wave. |
| B | スイッチ買えよ。 | Buy a switch. |

For a formal client event, test the narrator volunteering for the job and saying 「私の担当は、照明のご機嫌取りです」 (“My job is keeping the lights happy”). The imperative between friends may feel misplaced there. Test register with peers from each room. A gloss or a model cannot settle that judgment.

### From one bit to a full set

For a five-minute booking, start with a 20-second greeting, 65 seconds on the mistaken wave, 10 seconds to introduce the roster, 75 seconds of increasingly elaborate coverage, a 10-second bridge to the manager, 60 seconds on automation and 30 seconds for the new hire's return. That leaves 30 seconds for reactions. These are planning numbers. Rebudget using the actual audio. Cut a follow-up before speeding up the reveal.

Maintain a list of what must be established before each return. If the performer cuts the first wave, flag the final greeting. Offer to restore the setup, replace the closer or drop both. If the audience is quiet, skip the extra roster jokes. If laughter continues, let the performer hold the next cue. [Pope, Stewart and Chew](https://www.isca-archive.org/lw_2018/pope18_lw.html) studied relative laughter timing across performances. A fixed delay for every joke would miss that variation.

## Design goals and remaining engineering work

1. **Preserve the short path.** Keep `translator joke` and the existing [request protocol](../crates/ut-model-ipc/src/protocol.rs) compatible. Add a Comedy view with Quick joke, Adapt, Dialogue and Set. The `translator comedy` command takes the same material, language, audience and backend plus format and an optional exact phrase. Treat pasted material and model output as data. Never send creative text to approved terminology, translation memory or automatic playback.
2. **Make edits local.** Add a versioned project record for the brief, source spans, protected facts, invented details, roles, beat order and takes. Each beat needs a stable ID, revision, speaker, display text, spoken reading, cue, pause, dependencies and approval state. Save after each accepted edit. Keep stage directions and glosses in separate fields that cannot enter speech. Check a returned draft for missing beats, duplicate endings, changed facts and an ending that refers to a deleted setup. Flag uncertain meaning for a person.
3. **Generate in bounded passes.** Give the writer the approved outline, persona, preceding transition, protected facts, what the audience knows and the next reveal to withhold. Request one bit. Validate structured fields and retry only the failed bit. A final continuity pass proposes edits and cannot silently rewrite locked lines. Keep the original, alternatives and revision feedback. Measure time to the first usable line, total time and rejected drafts.
4. **Extend the [local voice helper](../scripts/local_voice.py).** Discover explicitly configured capabilities by language and voice. Start with the [Open JTalk](https://open-jtalk.sourceforge.net/) baseline below. Compare an optional installed [VOICEVOX Engine](https://github.com/VOICEVOX/voicevox_engine) via local `/audio_query`, editable accent phrases and `/synthesis`. Inspect kana, mora length, pitch accent, speech rate and silence before rendering. Check [voice-specific conditions](https://voicevox.hiroshiba.jp/qa/) before export. No background downloads, remote fallback or imitation of a real performer.
5. **Render the approved script.** Cache each line by spoken text, role, voice and model version, dictionary and prosody within the project. Assemble pauses separately. Detect leading and trailing quiet for the timing display. Rerender edited lines, invalidate stale takes, and compare alternatives at matched loudness. A canceled job must never play an old result. If Japanese is missing, preserve text and explain how to configure a voice. For dialogue, verify role assignment and allow solo rehearsal with the other part audible.
6. **Deliver and recover.** Export a readable script, optional rehearsal cues, timed captions and a WAV from the same revision. Include voice notices. Verify cue times against decoded frames, reopen after interruption and leave a prior export intact on failure. Exercise keyboard-only editing, screen reader labels, stop, unavailable audio device and offline restart. Real-time crowd listening is out of scope. Let the performer mark reactions manually.

## What happened on this machine

Windows, source `2cbb7f3`, local Ollama `qwen2.5:14b` (ID `7cdf5a0187d5`). One run per condition. These observations expose failure modes. They do not rank models or establish whether anyone laughed.

```powershell
$material = 'Our office installed motion sensor lights. During quiet work everyone has to wave every ten minutes.'
foreach ($style in 'dry one-liner','four-line dialogue between two coworkers with escalating absurdity') {
    cargo run -q --locked -p ut-cli -- joke $material --from en --to ja --audience "Tokyo office coworkers, standard conversational Japanese, $style" --backend ollama:qwen2.5:14b --json
}
```

| Trial | Observation | Next check |
| --- | --- | --- |
| Current one-liner | Began with 「十分に一度手を振らないと電球が落ちるって？」 and went on to explain that the bulb does not fall. | Remove the explanation and test whether the listener understands the sensor. |
| Current dialogue | Four turns. A missing pen and a waving robot appeared. The ten-minute interval disappeared. | Pin the interval. Ask listeners which details were real. |
| One request for a solo set outside the app | 24 nonempty lines, two repeated pairs of lines, no ten-minute interval. The model reported a normal stop. Reading each line separately took **145.44 seconds** of audio for a 60-second request. | Check content and rendered time even on successful completion. |
| Manually rewritten solo script below | 15 beats. **67.995 s** and **68.595 s**. Both still exceed 60 seconds. | Check the need for each line. |
| One-minute cut | Removed the sensor explanation and manager exchange. **55.680 s**, with 4.320 s left for reactions. | Have a listener retell why the lights went on and who has the next shift. |

### Repeat the set baseline

Run in a clean folder with the identified local model already installed. This calls Ollama directly to isolate a single writing request. Output can vary across runtimes. Save the raw reply for comparison.

```powershell
$prompt = 'Our office installed motion sensor lights. During quiet work everyone has to wave every ten minutes. Write an original solo comedy set in conversational standard Japanese for office peers in Tokyo. Target 60 seconds. Narrator is a diligent employee. Target the system. Keep ten minutes. Open with the wave mistaken for a greeting, escalate to a rotating duty roster, close by calling back the greeting with a different meaning. No stereotypes. Only spoken Japanese, one beat per line, no directions.'
$body = @{model='qwen2.5:14b'; stream=$false; options=@{temperature=0.6; seed=42; num_predict=1200}; prompt=$prompt} | ConvertTo-Json
$r = Invoke-RestMethod -Uri http://127.0.0.1:11434/api/generate -Method Post -ContentType 'application/json' -Body $body
$r.response | Set-Content set.txt -Encoding utf8
$r.done_reason
```

### Repeat the audio test

Use an empty working directory for outputs. The script overwrites its four WAV names. Use Python 3.12 in an isolated environment with [pyopenjtalk-plus](https://pypi.org/project/pyopenjtalk-plus/) 0.4.1.post11, numpy 2.5.5 and sudachidict-core 20261015. Save the following as `pilot.py` and run `python -X utf8 pilot.py`. The optional `set.txt` is the raw model reply above. The edited script works on its own. The bundled HTS voice Mei is from the MMDAgent Project Team, copyright 2009-2013 Nagoya Institute of Technology, Department of Computer Science, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/). We synthesized individual lines and inserted silence.

The front end produced **juubun** (“sufficient”) for 十分 in 十分に一度. The explicit reading じゅっぷん produced the intended ten minutes. Appending 間 to that kana yielded *ma* in isolation. Use じゅっぷんかん for the duration. Keep 一〇分 or 10分 on the page if preferred. Test the complete spoken sentence again after each edit.

The two files use the same 48 kHz mono PCM16 samples with 150 or 750 ms added before the final line. The assertions verify the exact 28,800-frame insertion. Synthesized lines may contain silence of their own. The added pause is not a measurement of the total audible gap.

```python
from collections import Counter
from pathlib import Path
import wave

import numpy as np
import pyopenjtalk as jt

# Extra silence before each line, in milliseconds. Only the last gap varies.
beats = [
    (0, "入社して初めての日、向かいの席の人が、僕に手を振ってくれたんです。"),
    (180, "いい会社だなあ。僕も手を振り返しました。"),
    (320, "じゅっぷん後、また手を振ってくれる。"),
    (260, "その次は、僕のほうから手を振ってみたんです。"),
    (200, "そしたら、天井の電気がつきました。"),
    (650, "あの人、僕にじゃなくて、センサーに手を振ってたんです。"),
    (250, "うちの照明、じゅっぷんかん、誰も動かないと消えるんですよ。"),
    (200, "集中すればするほど、会社から人がいなくなる。"),
    (500, "で、僕、当番表を作りました。九時は僕。九時じゅっぷんは田中さん。"),
    (200, "課長が言うんです。これ、自動化できないか。"),
    (300, "できますよ。スイッチに戻せば。"),
    (650, "今日、新人が来たんです。向かいの席に。"),
    (180, "僕が手を振ったら、うれしそうに手を振り返してくれて。"),
    (260, "ああ、初日の僕だ。今度こそ、ちゃんと教えてあげました。"),
    (150, "次、君の番ね。"),
]


def render(lines):
    audio = []
    for line in lines:
        samples, rate = jt.tts(line)
        assert rate == 48000 and np.isfinite(samples).all() and np.any(samples)
        audio.append(samples)
    return audio


def save(name, clips, gaps):
    assert len(clips) == len(gaps)
    data = np.concatenate([
        np.concatenate([np.zeros(ms * 48), clip])
        for ms, clip in zip(gaps, clips, strict=True)
    ])
    pcm = np.rint(data * (29000 / np.max(np.abs(data)))).astype("<i2")
    with wave.open(name, "wb") as out:
        out.setparams((1, 2, 48000, 0, "NONE", "NONE"))
        out.writeframes(pcm.tobytes())
    with wave.open(name, "rb") as check:
        assert check.getnframes() == len(pcm)
        assert check.readframes(len(pcm)) == pcm.tobytes()
    print(name, len(pcm), round(len(pcm) / 48000, 3))
    return pcm


print(jt.g2p("十分に一度"), jt.g2p("じゅっぷんに一度"))
print(jt.g2p("じゅっぷん間"), jt.g2p("じゅっぷんかん"))
raw = Path("set.txt")
if raw.exists():
    lines = [s.strip() for s in raw.read_text(encoding="utf-8-sig").splitlines() if s.strip()]
    print(len(lines), Counter(lines).most_common(1))
    save("raw.wav", render(lines), [0] * len(lines))

clips = render([line for _, line in beats])
gaps = [gap for gap, _ in beats]
a = save("short.wav", clips, gaps)
gaps[-1] = 750
b = save("long.wav", clips, gaps)
split = len(a) - len(clips[-1])
assert len(b) - len(a) == 28800
assert np.array_equal(a[:split], b[:split]) and not b[split:split + 28800].any()
assert np.array_equal(a[split:], b[split + 28800:])

# Cut the redundant explanation and the two-line manager exchange.
keep = [i for i in range(len(beats)) if i not in (5, 9, 10)]
cut = save("minute.wav", [clips[i] for i in keep], [gaps[i] for i in keep])
assert len(cut) <= 56 * 48000
```

## How to decide what ships

**Development.** Use the lights example to debug. Then freeze 24 new briefs across ordinary incidents, source jokes involving sound, visual misunderstandings and audience-sensitive stories. Include Japanese originals and English sources. Keep all variants of a story together. Include a homophone that disappears in speech or translation, a name with two readings and a room where the speaker is the boss. Reserve fresh material for retesting after changes.

**Text test.** Compare a single direct prompt, current Make a joke and the proposed workflow for short jokes on the same installed model. For sets, compare direct generation and structured writing at equal time budgets. A literal translation of an existing joke is a useful additional control. Randomize order, hide system identity and allow ties or neither. Ask “What happened?”, “Who was the joke on?”, “What did you expect?” and “Would you say this here?” before showing any explanation. Record factual drift, naturalness, surprise, amusement, discomfort and editing minutes separately.

**Listening test.** Recruit Japanese-speaking listeners familiar with the intended setting and a separate group from a different setting. Start with at least six per group for a pilot. Split first exposure across versions so hearing the answer once does not spoil the comparison. Then let each listener compare both deliveries for timing. Compare a human read of the same words with the synthetic version. Mark the exact misunderstood word or interruption. A Japanese-speaking performer should try the full set in two rooms, including a run where the expected laugh never comes.

**Proposed release decision.** Require zero lost protected facts, stale cues, spoken stage directions or broken callbacks in the acceptance fixtures. Require the selected recording to fit the booking, including its planned reaction allowance. Demonstrate a one-minute bit and a five-minute set. For each intended room report wins, ties, losses, neither, and uncertainty by brief. Require a preference advantage over the strongest baseline on fresh material without increased discomfort or repair time. Expand an inconclusive pilot before claiming improvement. Keep linguistic, performance and engineering verdicts separate. Run offline recovery, lint, CI and at least 80% workspace line coverage.
