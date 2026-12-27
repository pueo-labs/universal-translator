# Interpret a conversation

With the voice helper ready, **Repeat** on a turn reads that turn's current translation in its original target language, even after a speaker swap. **Correct** opens its source text. If another turn arrives while you edit, the draft stays on the same turn. Choose **Update** to translate the correction. A **Corrected** note appears in the conversation and in a saved transcript. Cancel leaves the previous translation intact. No audio starts automatically.

The **Interpret** view is for two people who do not share a language and take turns. One side types or speaks a sentence, and the view shows it in the other person's language. This page says what it does, what it keeps, where its limits are and what was run.

## Session terms and privacy

In **Session terms**, enter names or pairs separated by commas. Write a pair in the order of the language pickers. With English on the left and German on the right, `Mara, ticket=Eintrittskarte` asks for the German term on the first side and the English term on the reply. A speaker swap reverses the displayed pairs. A correction follows its original languages. A model can still mistranslate a term, so check the result.

**Clear** clears the turns and open correction while keeping the two typing fields and terms. For a new conversation choose **End session**, then **Discard session**. That also clears the two drafts and session terms. **Keep session** cancels the action. Saved files and external model histories are unaffected.

## What the view does

There are two languages at the top: **their language** on the left and **your language** on the right. Below them is the conversation, with the newest turn first and in larger type. At the bottom are two fields, one for each side.

Each turn shows who spoke and in which language, the words as they were entered, and the translation. A turn can also carry a note in plain words when the translation check found something to look at, for example a number that differs.

## How to use it

1. Choose both languages. Their language can be left on automatic detection, but only for their side.
2. When the other person speaks or writes, type their words in **What they said** and press Enter. The translation into your language appears at the top.
3. To answer, type in **What you want to say** and press Enter. The translation into their language appears at the top, ready to show them.
4. **Stop**, or the Esc key, ends a turn that is still running. No turn is added and your words stay in the field.
5. **Save** writes the conversation to a text file you choose. **Clear** removes all turns from the view.

The view refuses a turn, and says why in the line under the fields, in these cases:

| Case | What happens |
| --- | --- |
| The field is empty | Nothing is translated. |
| You reply while their language is on automatic | It asks you to choose their language. A reply needs a language to go into. |
| Both languages are the same | It asks for two different languages. |
| Their language is on automatic and the words cannot be identified, or look like your own language | It asks you to choose their language. |
| The translation fails | No turn is added. The words stay in the field so you can try again. |

A glossary chosen elsewhere in the app is used for their words into your language. It is not applied in the other direction.

With the demo backend the "translation" is sample output, not a translation. Every such turn carries a note that says so.

## Voice

Voice is optional. The buttons are shown only when the voice helper is set up.

- **Listen 5s** on either side records five seconds from the microphone, recognises the words and translates them as that side's turn. Check the recognised words shown above the translation. If the translation fails, the recognised words are put in the field so you can correct them and send them again.
- **Read aloud** speaks the newest translation.

## What stays on the computer

- Turns are kept in the window only. Nothing is written to disk unless you choose **Save**. Closing the app or choosing **Clear** discards them.
- Turns are not added to the recent translations list.
- The saved file is plain UTF-8 text. It holds what the view shows and nothing else: for each turn, oldest first, who spoke and in which language, the words, the translation, and the note if there was one.
- Translation runs through the model selected in the app, in the same way as the Translate view.

## Limits

- It works turn by turn. It does not listen continuously, and it does not detect who is speaking. You choose the side each time.
- A recording is always five seconds. Longer sentences must be typed or said in parts.
- The typed words in a field must be sent or deleted before recording on that side.
- Read aloud works for English, German and French only. For other languages the view says so and reads nothing.
- Recognition can mishear. The translation is only as good as the recognised words and the selected model.
- The view keeps the newest 200 turns. Older turns are dropped, so save first if you need them.
- Changing the languages does not change turns that are already there.

## What was checked

Run on 18 December 2026 on Windows 11 with a debug build.

- `cargo test --locked` in `apps/desktop`. The tests for this view cover: which language each side translates into; the refusals for empty words, a reply with their language on automatic, and two identical languages; that nothing happens while another task is running; that a finished turn goes first and clears only its own field; that a failed or stopped turn adds nothing and keeps the words; that words which were heard are put back in the field after a failure; the 200-turn limit; Clear; the wording of notes; the layout of the saved text; and that every control in the view has an accessible name, with and without turns and with the voice buttons shown. These tests use a headless window and hand the view a finished result. They do not start a translation worker.
- A headless render with the demo backend, which does run the worker: one turn from each side, a turn with their language on automatic and a German sentence, and two long sentences. Each produced the expected turns, and the pictures were read to confirm that nothing overlaps or is cut off. A reply with their language on automatic and a turn with two identical languages were refused with the messages above.

- A headless render with a real model: Qwen2.5 14B through Ollama on the processor, one turn from each side between English and German. Both turns were added. The German for "platform" in the first turn was "Plattform", where a railway station would say "Gleis" or "Bahnsteig". See the [picture](screenshots/interpret.png).

Not checked:

- Translation quality. See the one real-model turn pair above; nothing was scored.
- **Listen 5s** and **Read aloud**. The voice helper was not set up on the test machine, so no recording, recognition or playback was run, and the voice buttons were not seen in a rendered picture.
- **Save** through the real file dialog, and pressing **Stop** during a running turn. The saved text and the stopped state are covered by the tests above only.
- macOS and Linux. Nothing here was run on them.
- A screen reader.
