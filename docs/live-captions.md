# Live captions: when a word may be shown

Status: a commit policy and a replay command. No recogniser is connected to it yet.

## The problem

A streaming recogniser reads the audio again as it grows. A later reading can change an earlier word. If a caption shows a word and the recogniser then changes it, the reader saw a wrong word. If speech output played it, the listener heard a wrong word and it cannot be unsaid.

## The policy

The policy is LocalAgreement-n, described by Liu et al. (2020) and used in whisper-streaming by Macháček et al. (2023). The code is in [live_captions.rs](../crates/ut-engine/src/live_captions.rs).

The input is a list of passes for one utterance. Each pass has a time `at_ms` and the words read so far, with start and end times. The policy keeps two lists.

- **Committed.** A word is committed when the last `n` passes agree on it and on every word before it. The default `n` is 2. Words are compared after trimming punctuation and folding case. The spelling of the latest pass is kept.
- **Pending.** The rest of the latest pass. It can still change.

`finish()` ends the utterance and commits the pending words as they stand.

Committed words are grouped into cues. A cue closes at sentence-final punctuation, before it would pass 42 characters, or when the next word starts more than 700 ms after the last one. Each cue has an id such as `c-0001` and a revision that starts at 1.

## What is guaranteed

- A committed word is never changed or removed.
- A cue id never changes. A revision number only goes up.
- A closed cue changes only when a person corrects it.

The guarantee covers committed text only. It says nothing about pending words, which do change. It also does not say that a committed word is right. Two passes can agree on a wrong word. The `late_disagreements` count shows how often a later pass contradicted committed text and was ignored.

When passes disagree at the first uncommitted position, the readings are kept. The reading that reaches agreement is committed. The other readings are stored as `alternatives` with the source `earlier pass`, on the committed word and on the transcript unit made from its cue. Up to four alternatives are kept per unit.

## Corrections and speech output

A person can correct a closed cue. `correct(cue_id, new_text)` raises the revision and keeps the old text as a superseded revision.

Speech output is append-only, so the playback ledger follows three rules.

- A superseded revision that was never spoken is dropped. Only the current text is spoken.
- A cue that was spoken and then corrected yields one spoken item of kind `correction` with the new text.
- Nothing already spoken is spoken again.

The ledger counts cues, revisions, dropped unspoken revisions, spoken corrections and `superseded_played`. The last one counts spoken revisions that a correction later replaced. It stays 0 unless a person corrects a cue that was already spoken.

## What it costs

The cost is delay. A word waits until `n` passes have agreed on it.

The numbers below come from one scripted example with six words and a pass every 500 ms. They are not measurements on speech. The speaker says "Take the bag to the bank." The first pass reads "Take the bank". The later passes read "bag". Commit delay is the commit time minus the end time of the word.

| `n` | Committed text | Median delay | Max delay | Pending words changed | Later readings that contradicted committed text |
| --- | --- | --- | --- | --- | --- |
| 1 | Take the bank to the bank. | 450 ms | 700 ms | 0 of 0 shown | 3 |
| 2 | Take the bag to the bank. | 1075 ms | 1200 ms | 1 of 7 shown | 0 |
| 3 | Take the bag to the bank. | 1450 ms | 1650 ms | 1 of 7 shown | 0 |

With `n` = 1 the wrong word is committed in the first pass and stays. With `n` = 2 it is never committed and "bank" is kept as an alternative for "bag". In this example the delay grows by about one pass interval for each step of `n`. The example has only four passes, so at `n` = 3 the last four words are committed by the end of the utterance and not by agreement.

## Replay and sweep a file of passes

```
translator live-captions <passes.json> [--n 1..4 | --sweep | --syntax-compare [--to <lang>] [--n 1..4] | --playback [--n 1..4]] [--json]
```

`--sweep` evaluates `agreement_n = 1..=4` on one pass stream via `sweep_passes` / `sweep_file` (`AgreementSweepRow`), computing `p95_commit_delay_ms`, `late_disagreements`, deterministic `Playback` counts, Macháček / Arivazhagan Normalized Erasure (`pending_erased / committed_words.max(1)`), and 3-objective Pareto optimality over `(p95_commit_delay_ms, late_disagreements, normalized_erasure)`. On the four-pass example above:

```text
 n p50_ms p95_ms max_ms erased norm_erase late cues   rev pareto
 1    600    950    950      0     0.0000    3    1     1 yes
 2   1150   1450   1450      1     0.1667    0    1     1 yes
 3   1475   1650   1650      1     0.1667    0    1     1 no
 4   1550   2150   2150      1     0.1667    0    1     1 no
```

A synthetic unit test (`multi_speaker_turn_segmented_repair_across_agreement_sweep`) also exercises two turns separated by a 900 ms silence gap with multi-pass date (`Thursday` → `Tuesday.`), name (`Kai` → `Kaya`), and amount (`400` → `500`) repairs across `n = 1..=4`.

The file looks like this.

```json
{"schema_version":1,"passes":[
  {"at_ms":1000,"words":[{"text":"Take","start_ms":100,"end_ms":350},{"text":"the","start_ms":350,"end_ms":500},{"text":"bank","start_ms":500,"end_ms":900,"confidence":0.4}]},
  {"at_ms":1500,"words":[{"text":"Take","start_ms":100,"end_ms":350},{"text":"the","start_ms":350,"end_ms":500},{"text":"bag","start_ms":500,"end_ms":850}]}
]}
```

The command prints each cue with its revision, any alternatives, and the metrics. `--json` prints the cues, the committed words and the metrics as one object.

### Scripted corrections and guarded playback ledger (`--playback`)

A replay file may also declare optional `"corrections"` (`cue_id`, `text`, optional 1-based `at_pass`) and `"events"` (`speak_next`, `finish_playback`, `asr_pass`, `stop` with optional `at_pass`), or pass `--playback` on any passes file to run `Playback` and `SpeechSessionGuard` deterministically from the CLI:

- Pre-playback corrections drop obsolete unspoken revisions silently (`dropped_unplayed` increments; `superseded_played` stays `0`).
- Post-playback corrections emit an explicit `correction` spoken item (`spoken_corrections` increments).
- `asr_pass` events evaluate self-echo suppression (`suppressed_echo_count`) and user barge-in interruption (`barge_in_count`).
- `stop` (`cancelled`, `device_lost`, `closed`) halts active playback and blocks subsequent speech (`post_stop_spoken_count == 0`).

Limits: the file is under 4 MiB, with up to 4,096 passes, 2,048 words per pass, 1,024 scripted corrections, and 4,096 session events. Each `at_ms` is later than the one before. A word has no spaces, is at most 128 bytes, ends after it starts and ends no later than `at_ms`. Word start times do not go backwards within a pass. `confidence` is optional and lies between 0 and 1. Unknown fields, out-of-range `at_pass` indices, and invalid corrections are refused with exit code 4 and the code `INVALID_PASSES`.

## What is not done

- No real live physical microphone capture or speaker-to-mic acoustic echo cancellation is driven through the CLI yet. The input is a recorded or scripted list of passes and events.
- No live speech was measured in the CLI replay command. The delays above are from scripted examples.
- The desktop app does not drive live microphone streaming through this command yet.
- Overlapping speakers are out of scope. One utterance has one stream of words.
- Passes are aligned by word position from the start of the utterance. If a later pass inserts or drops a word before the commit point, the words after it are misaligned. A recogniser that trims its audio buffer needs alignment by time, which is not built.
- A committed word keeps its time order. If a later pass moves a word to start before the previous committed word ended, its start is moved to that end.

See [audio-and-subtitles.md](audio-and-subtitles.md) for file transcription and subtitles.
