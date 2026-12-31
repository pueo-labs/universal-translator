# Using Universal Translator

[Overview](../README.md) · [Real translation and timings](local-validation.md) · [Validation](preview-validation.md) · [Roadmap](../ROADMAP.md)

This guide follows **Universal Translator v1.4.0**. Preview 14 had an earlier layout with a **Menu** button; read [its guide](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.14/docs/guide.md) for that build.

## Make it yours

Leave the source on automatic to [check a passage](source-identification.md). If several names appear, select one or add a sentence. You can also explore an unfamiliar sample without translating it.

The app follows your device's appearance. Open **Help** in the sidebar and choose **Light** or **Dark** from **Theme** to override it, or **System** to follow the device again. This setting applies across the desktop and survives a restart. For a one-time override, launch `ut-desktop --theme dark`. See the [light screenshot](screenshots/quick-text.png) and [dark screenshot](screenshots/quick-text-dark.png).

Choose a language by name, or select **Detect language** for the original. For a regional tag outside the list, choose **Other code** and enter a language code such as `fr-BE`. The menu lists language choices. Each model has its own supported pairs. CLI commands and preset files use language codes.

**Larger text** increases both editors' type size. **Settings** includes the model, project, glossary and timing details for the last successful request.

## One place to start

Launching `ut-desktop` opens the **Home** (`Alt+0`) agentic companion workspace with an animated `CompanionOrb`, chat transcript, scoped TKG memory and branching session tree drawer (`/tree`, `/fork`, `/compact`), Privacy/Paranoid controls, and direct handoffs into every focused tool below. See [Agentic Harness, TKG & Companion Presence](agent-harness.md) for slash commands, `translator tui`, and `translator agent --rpc`. Opening a focused workflow directly from CLI flags (such as `--sample` or `--attach`) preserves direct entry into Translate and the other tool tabs.

![The Translate view with the original on the left, the translation on the right and the sidebar of modes](screenshots/composer.png)

Drop a file, use **Attach** or press Ctrl+O. Type or paste text. Ctrl+Enter submits, Esc stops the worker and Ctrl+N starts a new draft. The original stays on the left and the translation appears on the right. The sidebar lists the modes, the text translations from this run of the app and the other views. **Recent** is kept in memory only and is empty after a restart. The button at the top left hides the sidebar. The layout follows [what other translators do](translation-product-landscape.md#interface-patterns-in-other-translators).

A pasted HTTPS link or Windows internet shortcut stays in the editor. **Load page** sends a request to that site and shows the resulting text for review. Use a public HTTPS domain on port 443 with a direct UTF-8 HTML or plain text response. The app uses the system curl with a pinned public IPv4 address. It does not follow redirects, execute JavaScript or load subresources. The page limit is 1 MiB, with 40 KiB of extracted text. Treat page text as untrusted. A site can see the address you requested, including its query, and your network address.

Open **Comedy** from the sidebar and choose **Open set** to try the included [Japanese dialogue](examples/office-lights.utset). Expand **Brief details** to record venue, relationship, persona, language level, protected facts, comic target, and boundaries (`brief_details`), and use **Check script** to run offline beat, duration, reading-trap, callback, and brief-guard checks before recording (draft edits automatically save to `.utset.autosave` outside `--ephemeral` mode). You can also choose **Translate**, **Make a joke**, [**Comedy**](comedy.md) or **Tutor** below the two panes. See [model setup, voice and chat commands](local-models.md), [trial results](model-trials.md) and [historical script research](decipherment.md). Try the [bank picture](eval/bank.png) with Index and the vision projector. For a recording, check the [recognized words](screenshots/voice-input.png) before translating.

[Canadian French joke example](screenshots/quebec.png) · [Language lesson](screenshots/tutor.png)

The pictures of the other views on this page were taken in Preview 14 and show its header with the Menu button.

## Choose a workflow

| Task | Where to start | What to check |
| --- | --- | --- |
| Translate a phrase | **Translate** (`Alt+4`) opens with an editable source and result. Paste or type, select the target, then use Ctrl+Enter. | **Try sample** inserts a train message. The app starts on a model it finds on the computer and remembers the one you choose. With none installed, **Translate** stays off and a notice offers **Set up a model** and **Look again**. Choose **Settings** for another model and terminology. Esc cancels active work, and monotonic `RequestSeq` guards drop stale background results. |
| Identify a passage | **Identify** lists script evidence and offers individual passages when the text changes script or language. | Set the source explicitly for short or ambiguous text. Check the original and target before translating. |
| Hold a two-way conversation | **Interpret** (`Alt+9`) has fields for **What they said** and **What you want to say**, optional **Session terms**, and **Correct** on any turn. | Choose both languages before you reply. Each turn shows the words and the translation. **Session terms** stay strictly in memory (never saved to project TM); nothing is saved to disk without **Save**. See [Interpret](interpret.md). |
| Translate a selection in another application | On Windows, click **Use selection** (`Use selection from last window`) or press **Ctrl+Alt+T** while the app is running. | A small window (`TranslationStrip`) opens at the bottom center with **Copy**, explicit opt-in **Replace** (`Replace selection`), **Open in app**, and **Close** (`Esc`). Password fields, elevated windows, and focus/selection changes are refused. Start with `--no-shortcut` to turn it off. See [Selection](selection.md) and [Shortcut Strip](shortcut-strip.md). |
| Work on a document | **Documents** (`Alt+1`) can inspect a document before loading weights. Choose the output language and translate a separate copy. | **Review** (`Alt+2`) opens the saved revision. Check each warning at its location. **Approve here** affects this document. **Approve and save to project** also adds to approved memory. |
| Resume a job or delete a project | Open **History** (`Alt+5`) for saved jobs, **Resume**, **Retry Save**, and **Preview & delete project (\<id\>)**. | **Resume** and **Retry Save** recover failed, interrupted, or destination-locked jobs without deleting data. **Preview & delete project (\<id\>)** is strictly separate: it computes exact removed/retained database counts and a target-bound `scope_fingerprint` before irreversible SQLite removal, leaving original files on disk intact. |
| Translate captions | Open a recording in **Captions and media** (`Alt+3`), choose a local recognizer and edit the timestamped text. | Parakeet is chosen when its files are installed. Otherwise choose Whisper.cpp and give the path to its model. Export original, translated or bilingual captions separately. |
| Review a still or clip | Open **Captions and media** (`Alt+3`). Choose **Look and replay**, then **Open track…**, the annotation JSON and matching original. | Select a line by region or list. Use **Show original** to compare, **Update line** to correct one block (or **Update occurrence (N)** to update every block of that physical sign together), and **Export results…** for a new text or caption file. |
| Explore unfamiliar text | From Translate, use **Explore**, or add local transcriptions / click offline **Inspect image** (`.png`/`.pgm`/`.json`) or **Inspect audio** (`.wav`) in **Unknown language** (`Alt+7`). | Check each token against the cited document and line. **Inspect image** / **Inspect audio** are read-only and never write to disk or alter an active text packet; blank or pure-sine controls cleanly surface abstention reasons. For CLI multimodal discovery, cognate decipherment, and `$0` scaffold drafting, run `translator discover text\|audio\|visual\|bench\|stress-bench`, `translator decipher cognates`, and `translator langpack draft`. |
| Record an agreement | Choose **Unknown language** (`Alt+7`) then **First Contact**. Enter two tokens with a demonstrated action and object. | A demonstration and a confirmed interpretation are separate. **Skip** adds no evidence, and status hints surface `suggest_next_question` (`Next question: try ...`). Correct a numbered observation or retract a particular agreement. Changes stay in this encounter. |

## Desktop Screen Map & Feature Boundary Audit

The table below maps every desktop screen in `apps/desktop` (`ut-desktop`) against implemented local behavior, optional local add-ons, and intentionally out-of-scope features (`#6`).

| Screen / Surface (Shortcut) | Implemented in `apps/desktop` (`ut-desktop`) | Optional Local Add-On | Intentionally Out-of-Scope |
| --- | --- | --- | --- |
| **Home** (`Alt+0`) | Default chat-first workspace (`agent.rs`), six-state `CompanionOrb`, scoped bitemporal TKG & session tree drawers (`/remember`, `/retract`, `/fork`, `/compact`), Privacy/Paranoid (`Paranoid zero-logging (ephemeral)`) toggle, three-tier Online (`offline` / `ask` / `allowlist`) + CaMeL taint approval card (`Deny` / `Allow once`), quick launchers to all views. | Local Ollama chat models (`ollama:<model>`) or `llama-server-gguf` packs; local PNG/WebP/JPG custom avatar (`Choose image…`). | Cloud API keys, telemetry/analytics, unprompted web lookups on tainted documents, automatic persistence in ephemeral mode. |
| **Translate** (`Alt+4`, `Translate` / `Make a joke` / `Tutor`) | Two-pane draft & translation composer, **Try sample**, **Attach** (drag/drop or Ctrl+O), **Load page** (explicit public HTTPS fetch, no redirects/JS), **Identify** mixed-script passage splitter, **Explore** handoff, **Use selection** (`Use selection from last window` on Windows), monotonic `RequestSeq` stale guard, project lock (`Lock project`), preset/glossary/tone pickers. | Local Ollama, imported GGUF via `llama-server` (`UT_LLAMA_SERVER`), vision projector for images, `scripts/local_voice.py` (`Speak 5s`, `Listen`, `Read aloud`, `Whisper.cpp` / `Parakeet`). | Automatic background translation, silent clipboard snooping, automatic cloud fallback, unapproved creative-text writes to project TM. |
| **Comedy** (`Alt+4`, task `Comedy`) | Structured `ComedyBrief` (**Brief details**: venue, relationship, persona, language level, protected facts, comic target, boundaries), **Keep exact text**, formats (`Three angles`, `Adapt a joke`, `Dialogue`, `One minute`, `Five-part set`), **Check script** (36 reading traps, pauses, callbacks, brief guard), **Compare drafts**, **Open set** / **Save set** (`.utset` with `brief_details`), crash-recovery `.utset.autosave` (disabled in ephemeral mode). | Local Ollama chat model for drafting; `scripts/local_voice.py` + `pyopenjtalk-plus` (`Rehearse`, **Dialogue rehearsal** `Both parts` / `I speak A` / `I speak B`, **Export rehearsal** WAV + WebVTT + `cues.json`). | Real-time crowd microphone listening, remote joke/voice synthesis APIs, imitation of living performers, auto-promoting creative lines to project TM. |
| **Documents** (`Alt+1`) & **Review** (`Alt+2`) | Zero-model `Inspect`, local OOXML/Markdown/HTML/localization/caption translation, exact warning locator **Jump →**, side-by-side Review filtering (`All`, `Drafts`, `Warnings`, provenance badges), **Nearby sentences**, inline tag warning, per-segment **Retry** / **Polish** / **Undo polish**, **Check glossary**, **Approve here** vs. **Approve and save to project**, **XLIFF** / **Export copy** (blocked while unsaved drafts exist). | Local GGUF or Ollama translation routes; optional `UT_LLAMA_GBNF=1` / `UT_LLAMA_LOGPROBS=1`. | Editable PDF round-trip rewriting, silently dropping inline `<gN>` tags, overwriting source files in place. |
| **Captions and media** (`Alt+3`) | **Audio and subtitles**: cue editing, **Use suggestion**, **Undo suggestion** (non-mutating preview with **Cancel** / **Confirm undo**), **Timing**, **Split** / **Undo split**, **Practice** (`Ask tutor`, **Reveal translation**), **Save transcript…**, **Export subtitles…** (SRT/VTT). **Look and replay**: **Open track…**, **Show original**, **Seek (ms)**, **Update line**, **Update occurrence (N)**, **Export results…**. | `scripts/local_voice.py` + `Parakeet` / `Silero VAD` / `Whisper.cpp` local transcription, optional `FFmpeg` container decode, local chat tutor & Piper **Read aloud** / **Play original**. | Automatic live video OCR inside desktop, continuous microphone surveillance, silent modification of original media files. |
| **History** (`Alt+5`) | Lists saved jobs and states (`Completed`, `Partial`, `Ready to save`, `Failed`, `Interrupted`, `Cancelled`). Recovery actions per job: **Review**, **Resume**, **Retry Save** (non-destructive collision handling). Separate destructive button **Preview & delete project (\<id\>)** (`build_purge_preview_dialog` + `execute_guarded_purge`) showing DB path, exact removed/retained counts, consequences, and `scope_fingerprint` before deletion. | CLI parity via `translator jobs list\|resume\|retry-save` and `translator jobs purge <id> (--preview \| --confirm-token <sha256> \| --confirm-interactive)`. | Automatic purge during recovery, unconfirmed deletion, MCP purge/delete tools, deleting original input/output documents on disk. |
| **Models** (`Alt+6`) | **Import GGUF…** with declared pairs & version, **Verify models** (SHA-256), **Use model**, **Remove all versions**, **Look for models**, **Check device** (`doctor` capability & sandbox audit). | External `llama-server` executable (`UT_LLAMA_SERVER`), local Ollama server on `127.0.0.1`, GGUF packs (`index:q4`, `index:q6`, `hy-mt3:7b`). | Downloading model weights on startup or auto-installing Python/runtimes. |
| **Unknown language** (`Alt+7`) | **Explore text**: cited document/line anchor packet (`Add text file…`, `Open packet…`, `Worksheet…`, `Import…`, `Compare file…`, `Split`, `Cite`, `Undo`) plus offline read-only **Inspect image** (`.png`/`.pgm`/`.json` — skew, binarization mode, script class, word/glyph/cluster counts, entropy, bounded `glyph_transcript`) and **Inspect audio** (`.wav` — speech-like gate, clusters, motifs, `tone_inventory_size`, `is_tonal_candidate`, discovered words, bounded `pseudo_transcript`). **Word patterns**: Swahili study (`Try Swahili plurals`, `Allow exceptions`, `Predict`). **First Contact**: partner-scoped session (`Observe`, `Skip`, `Interpret`, `Correct`, `Confirm`, `Retract`, `CLDF…`, `ELAN…`, `Synthetic test`, plus `suggest_next_question` status hint `"Next question: try ..."`). | CLI `translator discover text\|audio\|visual\|bench\|stress-bench`, `translator decipher cognates`, `translator langpack draft`, `first-contact ccg-bench\|rsa-demo\|decipher\|phase2-bench\|robust-bench`, `morphology segment`, `langpack`, and `audio prosody\|motifs`. | Automatic promotion of tentative readings or partner agreements to global language packs, encrypting session JSONs automatically. |
| **Interpret** (`Alt+9`) & **Help** (`Alt+8`) | **Interpret**: two-way turn log (`They said` / `You said`), **Session terms** (in-memory only, never saved to TM), inline **Correct** -> **Update** / **Cancel** preserving original turn direction, **Save** (explicit UTF-8 text export), **Clear**. **Help**: keyboard map, **Theme** (`System` / `Light` / `Dark`), shortcut availability status. | `scripts/local_voice.py` (**Listen 5s** mic recording, **Read aloud** playback). | Always-on streaming conversation diarization, automatic saving of Interpret turns to disk. |
| **Selection Strip** (Windows `Ctrl+Alt+T`) | Read-only Windows UIA capture (`SelectionBackend::WindowsUia`), bottom-center `TranslationStrip` with **Copy**, explicit opt-in **Replace** (`Replace selection` -> `WindowsReplaceHost` `EM_GETSEL` / undoable `EM_REPLACESEL`), **Open in app**, **Close** (`Esc`), refusal on passwords/admin/focus-change/selection-change. | Global Windows hotkey registration (`Ctrl+Alt+T`); `--no-shortcut` disables. | Silent clipboard monitoring/mutation, automatic replacement without explicit click, global selection shortcuts on macOS/Linux (reported honestly as unavailable). |

### Try a conversation or image

In **Audio and subtitles**, edit the words after each timestamp. Keep the timestamps, line order and [inaudible] markers intact. **Keep timing** exports one caption per spoken or inaudible interval. **Split long lines** can divide a long translation within its interval. **Bilingual** keeps both languages together for each turn. Review long lines and reading speed before sharing.

Run `translator fixtures generate demo` once in a new folder. From **Captions and media** select **Look and replay**, then open `demo/turns.json` followed by `demo/interview-sample.wav`. Choose **English** for speaker A and **German** for B. **Demo all** runs without weights. The recording is synthetic and the turns are scripted. Seek to 400 ms for a gap or 430 ms for the reply. Select the reply, edit its source and choose **Update line**. A changed language pair or model requires updating the whole track. The original stays intact.

For visual text, create a Windows OCR annotation file using the [image procedure](preview-validation.md) and open it with the original PNG. The preview accepts still PNGs up to 32 MiB, 16 megapixels and 8,192 pixels per edge. Use **Choose glossary** for terminology in a still or a visual caption track. Conversation replay reverses direction with the speaker and ignores one-way glossaries. Save results before closing a track. Time selection uses annotations. It does not play or recognize video.

### Keep evidence separate

**Identify** can split mixed-language text into passages. Choose **Use passage**, set a source when needed and translate it without replacing the full input. Choose **Use all text** to leave passage mode. **Explore** carries the original text and identification into Discover. In the CLI, `translator detect study.txt --to ja --explore packet.json --no-export` creates a local session with export disabled. It accepts UTF-8 text up to 128 KiB. Keep restricted packets private. They contain the original text.

For a set of parallel examples, run `translator explore import packet.json --file examples.json`. The input is a JSON array. Each entry has a one-based `document` and `line`, the document's `sha256`, a `signal` on that line, a `meaning` and a `kind` of `name`, `parallel`, `glossary` or `grammar`. Check the source digest with `translator explore report packet.json --json`. A bad citation rejects the batch. Retract one entry with `translator explore undo packet.json --anchor-id 2`.

First Contact keeps partner agreements in a separate session. Retract one with `translator first-contact retract session.json --signal lu`. Each correction leaves the old observation in the history. A saved session can contain sensitive evidence. Export permissions govern the app's export command and provide no file encryption.

Try [the cup experiment](count-contrast.md) to choose between two interpretations of a possible plural. It reads a small study file and leaves saved agreements alone.

### Format and model limits

Editable formats include Word, PowerPoint and Excel OOXML files, Markdown, HTML, plain text, SubRip, WebVTT, PO, Apple string catalogs, Android strings, Fluent, ICU MessageFormat and Flutter ARB. XLIFF 2.2 supports review exchange. The Office engine keeps formula and markup protections. Images can contain untranslated text and long translations can overflow. Check the result in the intended editor.

Fixed text on a PowerPoint slide master or layout, such as a footer that repeats on every slide, is left alone by default. The result lists each such line as a warning. Add `--translate-master-text` to translate and review those lines too.

PDF support is structural inspection only. WAV, FLAC, MP3, M4A and Vorbis use the Rust decoder. Some other containers require an explicitly enabled FFmpeg installation. A scripted replay is separate from automatic recognition.

The command line, native Slint desktop, C API and agent tools share the Rust engine. The engine has no HTTP or TLS crate dependency. Optional local runtimes are separate programs and can have their own network behavior. A runtime policy label cannot establish OS isolation. See [the Linux check](../scripts/test-offline.sh) and [the security notes](evaluation-and-security.md).

For recorded speech, open **Captions and media**, choose **Audio and subtitles** and a recording, then **Parakeet** and **Transcribe**. Select **Play original** on a line to check it. Edit the words and choose **Translate captions** or **Update captions**. Choose **Original**, **Translation** or **Both languages** and export a new VTT or SRT. Save a transcript to keep your edits. Drop it into Translate to resume and link the same recording to listen. See the [worked example](preview-5.md).

When a cue lists an alternate reading, choose **Use suggestion** to apply it and **Undo suggestion** to preview removing just that suggestion later (**Cancel** leaves the edit untouched; if a later manual text edit or cue split overlaps the field, undo refuses safely with a conflict notice). Choose **Timing** to adjust cue start/end timestamps independently of wording suggestions. When one line contains two phrases, choose **Split**. Check both phrases and the estimated time from the start of the recording. **Back to captions** cancels. **Split caption** applies the break. Listen to each part. **Undo split** restores the previous timing and translation until you edit, save or change settings. Update captions and save a new transcript. Select **Practice** on a translated line to try your own wording, reveal the model’s answer or ask a configured local tutor. Returning clears the attempt and keeps your draft. [See the result](preview-6.md).

[Speech setup](local-models.md) lists the two model files and shows how to choose an inference device. For unfamiliar writing, [compare competing splits](preview-4.md) before citing a possible meaning.

## CLI usage

Build with `cargo build --release --locked -p ut-cli`. Run `translator` from the release directory or put its directory on PATH. Start with a new `demo` folder. Use `translator inspect --help` or `translator translate --help` for command syntax.

```text
translator doctor --json
translator fixtures generate ./demo
translator comedy check docs/examples/office-lights.utset --json
translator comedy check script.txt --brief brief.json --audience "Tokyo office peers" --protected-fact "10分間動かないと電気が消える" --json
translator comedy diff before.txt after.txt --setup "手を振る" --json
translator discover text ./demo/solari-corpus.txt --json
translator discover audio ./demo/solari-sample.wav --json
translator discover visual docs/eval/bank.png --json
translator discover bench --seeds 4 --export-artifacts ./demo/solari --json
translator discover stress-bench --seeds 4 --export-artifacts ./demo/vaelor --json
translator decipher cognates ./demo/vaelor/vaelor-unknown-words.txt --known ./demo/vaelor/old-vaeloric-known.json --export-pack ./demo/vaelor-cognate-pack.json --json
translator langpack draft ./demo/vaelor/vaelor-pack.json "<vaelor text>" --to en --json
translator inspect "./demo/quarterly-plan.docx" --json
translator pdf extract "./demo/report.pdf" --json
translator pdf overlay "./demo/report.pdf" --from en --to de --backend fake --out "./demo/report.overlay.html"
translator pdf ocr-track "./demo/scanned.pdf" --out "./demo/scanned.ocr-track.json" --json
translator detect "./demo/quarterly-plan.docx" --to de --conformal --code-switches --json
translator translate "./demo/quarterly-plan.docx" --from en --to de --formality formal --out "./demo/quarterly-plan.demo.docx" --backend fake --receipt
translator eval quick --text "Review the budget of 125 euros." --from en --to de --backend fake --json
translator replay ./demo/turns.json --file ./demo/interview-sample.wav --from en --to de --backend fake --json
translator preset init "./demo/client-de.ut-preset.json" --name "Client Formal DE" --project demo --from en --to de --formality formal --glossary "./demo/glossary.csv"
translator transcribe "./demo/interview-sample.wav" --asr fake --out "./demo/interview.ut-transcript.json"
translator translate "./demo/interview.ut-transcript.json" --to ja --out "./demo/interview.ja.vtt"
translator translate "./demo/captions.vtt" --to ja --subtitle-mode resegment-turns --out "./demo/captions.ja.vtt"
translator jobs list --json
translator jobs resume <job_id> --json
translator jobs retry-save <job_id> --collision next-available --json
translator jobs purge <project_id> --preview --json
translator jobs purge <project_id> --confirm-token <scope_fingerprint> --json
translator jobs purge <project_id> --confirm-interactive
translator review list rev:<job_id>
translator review impact rev:<job_id> --glossary "./demo/glossary.csv" --formality formal
translator review export-doc rev:<job_id> --out "./demo/quarterly-plan.reviewed.de.docx"
translator eval run --backend fake:glossary --compare fake
translator agent --ephemeral --from en --to de -p "/check Mara paid 50 euros and Nora paid 80 euros. || Mara zahlte 80 Euro und Nora zahlte 50 Euro."
translator agent --ephemeral --from en --to de -p "/repair Pay 50 euros by Friday. || Zahlen Sie 99 Euro bis Freitag." --backend fake --json
translator agent --ephemeral --from en --to de -p "/remember Platform | preferred_de | Gleis"
translator agent --ephemeral --from en --to de -p "/discourse Platform 4 closes. || Gleis 4 schließt. ;; Go to Platform 4. || Gehen Sie zu Plattform 4."
translator tui --name Kana --avatar ocean --allow-online ask
translator eval checks --file docs/eval/twins-dev.json
translator live-captions ./demo/passes.json --sweep --json
translator live-captions ./demo/passes.json --syntax-compare --to ja --n 2 --json
translator audio session-bench --json
translator first-contact contrast --bayesian --json
translator first-contact robust-bench --seeds 16 --json
translator first-contact phase2-bench --json
translator first-contact benchmark --seeds 50 --budget 10
translator completions bash   # or zsh | fish | powershell
```

Quick Text checks numbered formatting spans such as `<g1>Gate 7</g1>` and placeholders such as `<x2/>`. Keep tags balanced and unique within each line. If the model drops a tag or swaps two tagged amounts, the request stops before saving. Check the meaning of the remaining text yourself.

For real text use `--backend ollama:<installed-model>` or `--backend pack:<id>@<version>` with a local GGUF and llama-cli. For actual transcription choose `--asr whisper-cli:<local-model.bin>`. The default speech recognizer is also a demo. `--from auto` returns `SOURCE_UNCERTAIN` for insufficient or mixed evidence. Inspect the spans and set `--from` to override it. A `partial` receipt means some content still needs attention, even if the command succeeded.

New outputs default to refusing collisions. `--collision next-available` keeps both copies. For a staged output run `translator jobs retry-save <job_id> --collision next-available`. Resume interrupted work with `translator jobs resume <job_id>`. The original must still match the recorded digest. Project deletion is strictly separate from job recovery: bare `translator jobs purge <project_id>` refuses with exit `2` without modifying or creating a database; inspect exact database/project scope read-only first (`translator jobs purge <project_id> --preview --json`) and then pass the target-bound `--confirm-token <scope_fingerprint>` (or TTY `--confirm-interactive`), leaving original documents on disk untouched. MCP (`translator mcp-serve`) exposes zero purge or delete tools.

Use `--help` at any command level to see usage without changing your files. To translate text that begins with a flag, put it after `--`, as in `translator text --from en --to de -- "--help"`. Removing a model pack deletes **all versions** of that pack. Check `translator models list` first.

Launch the native desktop with `cargo run --locked --manifest-path apps/desktop/Cargo.toml`.

### Keyed JSON localization catalogs (opt-in)

Arbitrary `.json` files stay refused with `UNSUPPORTED_FORMAT` by default so configuration and data files are never translated accidentally. To translate a keyed UI localization catalog, opt in explicitly with `--format json-catalog` (or `--format localization-json`):

```sh
translator inspect messages.json --format json-catalog --json
translator translate messages.json --format json-catalog --context context.json --from en --to ja --backend fake --out ja.json --json
translator review list rev:<job_id> --changed-only --json
translator review approve rev:<job_id> /save.changed --text "<approved translation>"
translator review export-doc rev:<job_id> --out ja-reviewed.json --json
```

Documented scope:
- Root must be a valid RFC 8259 JSON object (`{...}`) with zero duplicate keys at any nesting depth.
- Nested objects are traversed in exact source key order and identified in review by collision-free RFC 6901 JSON Pointers (`/goal.start`, `/nav/save`).
- Empty strings, whitespace-only strings, entries marked `"translatable": false`, and unrelated values (numbers, booleans, nulls, arrays) remain byte-for-byte identical.
- Protected placeholder families include `{name}`, `{0}`, `{}`, `{val:?}`, `{{var}}`, `{{{raw}}}`, `%{var}`, `${var}`, printf specifiers (`%s`, `%1$s`, `%(key)s`, `%@`, `%%`), `$1`..`$9`, `$NAME$`, inline HTML/indexed tags (`<b>`, `<br/>`, `<a href="...">`, `<0>`), and complex ICU `plural`/`select`/`selectordinal` messages.
- An optional `--context <context.json>` maps key pointers or flat key names to `{ "role": "button|status|warning", "note": "...", "max_chars": 24, "translatable": true }`. Exceeding `max_chars` emits an `OVERFLOW_RISK` warning.
- Duplicate keys, placeholder drift, or invalid JSON output are hard refusals that never write a corrupt output file. Source files are never overwritten in place.
- Combine `--revise-from rev:<prev_job_id>` with `translator review list rev:<new_job_id> --changed-only` to keep unchanged approved keys locked and review only changed or newly added entries.

## Earlier desktop examples

These examples show the previous desktop layout. The native Slint app used local Gemma translations and saved review data in SQLite.

| Files & Local OOXML Inspection | Side-by-Side Review, Provenance & Invariant Polish |
| :---: | :---: |
| ![Files tab inspecting quarterly-plan.docx locally with formality, presets, and exact OOXML warning locators](screenshots/desktop-files.png) | ![Review tab showing RTX 4090 German translations, APPROVED TM / POLISH DIFF / FRESH MT badges, preserved base revision banner, and XLIFF 2.2 inline tag editor](screenshots/desktop-review.png) |

<details>
<summary>First Contact Workbench (Offline 40-Seed BOED/EIG Proof & 5-Layer Contamination Controls)</summary>

![First Contact workbench showing 100% held-out BOED/EIG accuracy, 0.00% wrong-confident rate, and 100% isomorphism abstention](screenshots/desktop-first-contact.png)

</details>

Use `--json` for machine-readable results. Exit codes are `0` success, `1` runtime error, `2` usage, `3` missing model, `4` unsupported or blocked input, `5` collision or lock, `6` blocking QA, and `130` cancellation. [Windows preview instructions](preview-validation.md) cover a local unsigned build and checksum verification. Signed installers are planned for Wave 7.

## Compare two models

[Run the folder workflow](local-comparison.md) for two independent local drafts and optional return translations. Open `review.html` in each completed run to compare the original with both options. Filter to disputed lines or expand a return translation. Save your revision as a separate copy. Use [paired media](paired-media.md) for a single passage accompanied by a PNG, WAV or both. Add `--watch 30` to pick up new files every 30 seconds between jobs. The desktop and ordinary CLI keep their existing single-route behavior.

## Check a saved translation

Run `translator review check original.txt translation.txt --from en --to ko --json` to [compare two text files](translation-checks.md) without loading a model. Read the warnings even when the command succeeds.

## Review a document

![A translated PowerPoint open in Review, with the original, German translation and passage navigator](screenshots/review-7.png)

Index 9B Q4 translated this generated itinerary on a Windows PC with an RTX 4090. The screenshot shows the unedited result. Short table labels can still miss context. In this run *Platform* became *Plattform* where a railway timetable calls for *Gleis*.

Open a document from **History** or choose **Latest** in Review. Filter by **Warnings** to revisit passages with original warnings. The total can include warnings without an editable location. Keep formatting tags in the translation. Use **Drafts** to find pending edits for this document. Edits survive navigation in this window. Approve or discard each one before export. Closing with pending edits prompts for confirmation.

**Approve here** records the correction in this revision. **Approve and save to project** also updates translation memory. If another window has saved a newer version, copy your text and reload to compare before discarding your draft. For automation, pass the active revision from `review list` to `review approve` using `--if-current`. A partial export reports inaccessible and skipped content.

For large jobs see [resumable batches and evidence studies](language-lab.md).

## Documentation

| Document | What it covers |
|---|---|
| [Agentic Harness, TKG & Companion Presence](agent-harness.md) | Pi-inspired Rust harness, scoped bitemporal SQLite TKG, six-state `CompanionOrb`, Privacy/Paranoid zero-logging, CaMeL online gating, `translator tui`, and `translator agent`. |
| [Product Vision](../VISION.md) | Target user experience, "DeepL-class quality locally" bar, and explicit non-goals. |
| [Roadmap](../ROADMAP.md) | Current priorities, open issues, evidence and [previous milestones](roadmap-history.md). |
| [Field methods and professional translation](field-and-translation-methods.md) | How to gather examples, test an interpretation, adapt a joke and review a translation in context. [Repeat the local experiments](field-experiments.md). |
| [Architecture & Language Stack](architecture-and-stack.md) | Why Rust wins for the core, 14-crate workspace firewall, Slint 1.19 + `ut-ffi` C-ABI native architecture, worker isolation, SQLite WAL parity, and mobile realities. |
| [PhD Waves A–Q Architecture](phd-architecture.md) | Semantic frames, GBNF/logprobs, FST/MDL morphology, `--langpack` MTOB packs & `langpack draft` compositional scaffold, conformal open-set ID, multimodal unknown-language discovery (`Solari` & `Vaelor`/`Old Vaeloric` stress lab), real-image Sauvola/deskew + tonal CMVN acoustic discovery, historical cognate/sound-law inference (`decipher cognates`), Desktop `Inspect image`/`Inspect audio`, First Contact 2.0 & `robust-bench`, `SpeechSessionGuard`, `ComedyBrief`, `WindowsReplaceHost`, and `#44` deletion-preview safety. |
| [Document Round-Trip & Fidelity](document-roundtrip.md) | Surgical OOXML byte-span patching (`zip` + `roxmltree` + `quick-xml`), DOCX/PPTX/XLSX traps, XLIFF 2.2 inline tag protection, untrusted-file security, overflow checks, and Wave 4/6 format tiers. |
| [Local Models & Inference Runtimes](models-and-inference.md) | 2025–2026 Apache-2.0 MT models vs. license traps, managed `llama.cpp` sidecar vs. `mistral.rs`/`ort`/FFI, quantization & Gated DeltaNet caching hazards, hardware tiers, and constrained decoding. |
| [Index-Translate Evaluation Plan](index-translate-evaluation.md) | Focused source review and trial plan for Index-Translate (`#2`). |
| [Audio, Subtitles & Speech](audio-and-subtitles.md) | Pure-Rust audio ingestion vs. opt-in FFmpeg, VAD & hallucination suppression, cascaded ASR→MT, diarization, script-aware subtitle CPS/CPL + SubER, and Wave 6/8 neural speech gates. |
| [Terminology, Memory & QA](terminology-memory-and-qa.md) | Prescriptive glossary vs. provenance-gated TM vs. style/preset profiles, TBX/TMX/SRX/XLIFF 2.2/ICU MF2, 4-tier revision alignment ("fix one thing without starting over"), morphological matching, deterministic QA, and invariant-locked Polish. |
| [Evaluation & Security](evaluation-and-security.md) | WMT24–26 cESA human eval, neural metric blind spots, document-cluster bootstrap stats, adversarial prompt-injection defenses, C/C++ inference CVEs, and compile-time + Wave 7 OS zero-egress enforcement. |
| [RTX 4090, Office 16, & FFI Benchmarks](benchmarks-rtx4090.md) | Reproducible local RTX 4090 14-case leaderboard (`gemma4:26b`, `gemma4:e2b`, `qwen2.5:14b`), `B=10,000` bootstrap CIs, real Word/PowerPoint/Excel 16 COM proofs, multi-codec audio tests, and live `.NET 10` → `ut_ffi.dll` verification. |
| [Native OS Bindings (`ut-ffi`)](../bindings/README.md) | Panic-safe C-ABI header plus thin zero-wrapper Swift (macOS/iOS), Kotlin (Android), and C# (.NET/WinUI 3) bindings sharing one Rust engine. |
| [First Contact Spec](first-contact.md) | Unknown-language interactive workbench goals, offline proof, and historical decipherment track. |
| [First Contact Research](first-contact-research.md) | CSWL & Sequential BOED/EIG algorithms, event-sourced `EquivalenceClass` abstention schema, CLDF/ELAN fieldwork standards, sign-language ethics, 5-layer decipherment contamination controls, and bioacoustic limits. |
| [Translation Product Landscape](translation-product-landscape.md) | DeepL capability map, competitor lessons, and intentional non-goals. |
| [Portable Agent Skill](../skills/universal-translator/SKILL.md) | Safe CLI inspection, translation, receipt auditing, presets, review, and offline eval instructions for host AI agents. |
| [License](../LICENSE) | Apache License 2.0. |

Existing tools inform parts of the design (Nemalo for source-bound reading, Scribe for local transcription workflows, Retonr for fidelity-gated re-expression) and none is a runtime dependency.
