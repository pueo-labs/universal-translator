# A correction you can check

On December 17, 2026, we ran the Windows desktop with a synthesized English recording, Parakeet, Silero and Index 9B Q4. The speaker said “The bank closes at noon.” The recognizer heard “bag” and the translator faithfully produced a sentence about a bag. No structural warning fired. This is why the original recording matters.

## Before correction

![Light theme showing the three recognized lines beside their German translations. The middle line reads The bag closes at noon.](screenshots/caption-original.png)

## After correction

![Dark theme showing the corrected bank caption and Die Bank schließt mittags. The status says one updated and two unchanged.](screenshots/caption-corrected.png)

The desktop test supplied the correction to row two through the same edit callback as the input field. It checked that every other translation and timestamp stayed unchanged. Both runs used real model outputs. The theme was selected separately for each screenshot.

| Source interval | English after review | Exported German |
| --- | --- | --- |
| 0.034 to 1.876 s | The ticket costs 12 euros. | Das Ticket kostet 12 Euro. |
| 2.594 to 3.988 s | The bank closes at noon. | Die Bank schließt mittags. |
| 4.578 to 5.780 s | Please go to gate 7. | Bitte gehen Sie zu Tor 7. |

The corrected bilingual WebVTT had the same bytes on Windows CPU and CUDA0 on an RTX 4090. Its SHA-256 was `f3ca42ffe478ef5f0858c5879905266967bc4d4c072d543ad85d134ef60d41f9`. This narrow regression says nothing about comparative speed or general translation quality.

## Try it

1. Follow [local setup](local-models.md). Open a recording in Media, or drop a short WAV into Translate and select **Timed captions**. Choose the language, Parakeet and **Transcribe**.
2. Choose **Translate captions**. Use **Play original** to check a line against the recording. Edit a word and choose **Update captions**. The translation for that line disappears while the change is pending.
3. Choose **Original**, **Translation** or **Both languages**. Export a new `.vtt` or `.srt`. Bilingual captions preserve the original intervals. Splitting long single-language subtitles stays inside the source interval.
4. **Save edits** keeps the source transcript as a separate JSON file. Drop the `.ut-transcript.json` file into Translate and choose **Review captions** to resume. Choose **Link recording** to hear the matching audio. Older files without a fingerprint still support text review.

The translated lines are held in memory for the open review. Reopening a transcript starts a fresh translation. Changing the model selection, project, language pair, style or glossary requires an updated preview. Caption review does not add a temporary transcript to the file job history. Use **Use text in Translate** for a lesson, a joke or a new translation.

### Reproduce the screenshots

With the local voice environment active, use an empty output folder and new filenames. The [evaluation script](../scripts/evaluate.py) builds `Journey.wav` from the saved PCM of the fare, finance and gate cases, each followed by 600 ms of silence. The sample uses 16 kHz mono speech synthesized with the English Lessac voice. The recognition error can vary with versions. Only supply the correction if the second caption actually needs it.

```sh
python scripts/evaluate.py --translator ./bin/translator --models "$UT_VOICE_MODELS" --backend index:q4 --split all --auto-segments --out trial
./bin/ut-desktop --recording trial/Journey.wav --asr parakeet --from en --to de --backend index:q4 --run --review-captions --theme light --render-screenshot before.png --export-captions before.vtt
./bin/ut-desktop --recording trial/Journey.wav --asr parakeet --from en --to de --backend index:q4 --run --review-captions --correct-caption "2=The bank closes at noon." --theme dark --render-screenshot after.png --export-captions after.vtt
```

### Limits and safeguards

- The local voice helper plays one interval of up to 30 seconds on request. The sample extraction test checked 3,200 samples against a synthetic waveform. We intercepted audio output to check levels and reject nonfinite, partial and oversized input. We did not use a physical microphone or speakers.
- The desktop and CLI share a 16 MiB transcript limit and validate timing, IDs, words, speaker labels and silence. A recording fingerprint checks that the chosen file still matches. It cannot authenticate someone else's transcript. A saved transcript can contain sensitive words and speaker names.
- The subtitle writer treats user and model text as data and escapes [WebVTT special characters](https://www.w3.org/TR/webvtt1/#webvtt-cue-text). The optional FFmpeg adapter limits both [protocols](https://ffmpeg.org/ffmpeg-protocols.html#Protocol-Options) and [input formats](https://ffmpeg.org/ffmpeg-formats.html#Format-Options) to exclude playlists. External decoders and models still need to come from a trusted installation.
- Continuous speech is harder. In an additional mixed-language test, two phrases with a 250 ms pause merged and a German line appeared unchanged under an English selection. This editor handles word corrections. It cannot yet split a merged turn manually or establish who's speaking. See the [previous timing experiments](preview-4.md) and [next tests](delivery-waves.md).

### A platform regression

In the first Linux x64 archive test, the initial translation worked and the second request lost its worker. Linux ties its [parent-death signal](https://man7.org/linux/man-pages/man2/PR_SET_PDEATHSIG.2const.html) to the thread that launched the process. The first desktop request had already returned. The worker now has a dedicated parent thread for the lifetime of its supervisor. The [regression test](../crates/ut-cli/tests/user_journeys.rs) ends the first requesting thread before submitting the correction. The Linux archive checks exercise the desktop callbacks as well.

## A separate document in Discover

**Compare file** checks a new transcription against an open packet without importing it. A proposed reading includes document and line citations. Conflicts retain all alternatives. Tokens with damage, no evidence or no known occurrence receive separate labels. Grammar notes alone do not supply a translation.

```sh
python scripts/evaluate.py --translator ./bin/translator --out offline
./bin/translator explore compare offline/training-0-None.json --file offline/separate-0.txt --json
```

The offline evaluation removes the complete query line from the training transcription before creating any packet. It puts the withheld combination, a new symbol and damaged writing in a separate document. Two symbol mappings each run with all four anchors and again with each anchor individually removed. All ten comparisons passed. Each left the packet byte-identical. Taking away a necessary citation suppressed the corresponding proposed reading. Removing an unrelated citation preserved it.

This is an exact-token test on a tiny invented vocabulary. It tests how existing evidence is used, without learning grammar, resolving word order or deciphering a real script. Duplicate files with the same whitespace-delimited token sequence are rejected. Related manuscripts still require independent grouping. See the [historical research plan](decipherment.md).
