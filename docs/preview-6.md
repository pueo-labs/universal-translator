# Preview 6 in use

These examples used the Windows desktop on an RTX 4090 with synthetic speech. Screenshots came from the app's software renderer. The [previous trial](preview-5.md) describes the original recognition errors.

## Separate two announcements

Parakeet combined “The bank closes at noon” and “Please go to gate 7” into one caption. It also heard “bag” for “bank”. I corrected that word before choosing **Split**. The editor proposed a break after “noon”.

![The desktop shows the original, two proposed phrases and an adjustable time](screenshots/split-caption.png)

The recording had four speech captions. The new pair fit exactly inside the fourth interval, from 6.274 through 9.388 seconds. The suggested boundary was 8.004 seconds. The app uses matching word times when available, otherwise a proportion of the text length. This example used the estimate. Check it against the recording before publishing.

| Interval | Corrected English | Index 9B Q4 output |
| --- | --- | --- |
| 6.274 to 8.004 s | The bank closes at noon. | Die Bank schließt mittags. |
| 8.004 to 9.388 s | Please go to gate 7. | Bitte gehen Sie zu Tor 7. |

Only these two captions needed translation. The three earlier captions retained their times and translations. The test also checked undo and a second split. The output still needs review. A different line in the batch produced the awkward “Bitte bitte Mara” and used “Station” for a station without travel context.

## Practice a single line

![German practice with a learner attempt, a separate model translation and feedback from the local tutor](screenshots/practice-caption.png)

I deliberately tried “Die Bank schließt bei Mittag.” The local Qwen 3.6 27B tutor suggested “um zwölf Uhr” or “mittags” and invited another attempt. The source and the learner's own wording go to the tutor only on **Ask tutor**. This action disables tutor tools and excludes the recording, other captions and composer draft. The reference is a model suggestion. Other translations can be equally good.

## Reproduce

1. Follow [local model setup](local-models.md). For a real recording select an installed recognizer in **Media**. Use a short recording with two consecutive sentences. You can also open an existing transcript.
2. Translate and correct any recognition errors. Choose **Split** on a line that contains both sentences. Adjust the words and split time. Update captions and save the new transcript or bilingual subtitles under a new name.
3. Select **Practice** on one of the translations. Enter an attempt and reveal the reference. To request feedback, configure `UT_CHAT_BACKEND` or use the [Windows launcher options](windows.md). Return to the list to discard the exercise.

The [Windows package test](../scripts/test-windows-preview.ps1) uses a separate profile, a scripted transcript and demo translations to exercise the controls without a model. It checks a wrong checksum, a repeat installation, an unrelated shortcut, corrections, split, undo, practice, return and export. The model results above are separate local runs. The speech tests use generated audio and do not assess microphone capture, speaker playback or spontaneous conversation.
