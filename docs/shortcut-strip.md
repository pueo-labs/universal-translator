# Translate a selection from anywhere

On Windows, select text in another application and press **Ctrl+Alt+T** while Universal Translator is running. A small window shows the translation. Click the translation to edit it. **Copy**, **Open in app** and **Replace** use the edited wording. Editing the preview leaves the original selection alone. Closing the strip or starting a new selection discards the edit. A message explaining a refusal stays read-only.

**Replace** still needs a separate click and a fresh check of the original window and selected text. Blank edits, embedded NUL characters and replacements over 20,000 UTF-16 units are refused.

It builds on the reader described in [selection.md](selection.md) and belongs to the "Deliberate selection" work in [delivery-waves.md](delivery-waves.md).

## How to use it

1. Start Universal Translator. Its window can stay in the background or be minimized. The app must be running: there is no tray icon and no background service yet, so closing the main window ends the shortcut too.
2. Select text in another application.
3. Press Ctrl+Alt+T.
4. A small window, the strip, opens at the bottom centre of the primary screen and stays above other windows. It says "Translating…" and then shows the translation.

The translation uses the settings the main window has at that moment: target language, tone, model, project and glossary. The source language is detected, unless you chose one in the main window.

The strip has one small line that names the languages, for example "English to German", the translation in large text, at most one warning line, and four buttons:

- **Copy** puts the translation on the clipboard.
- **Replace** (accessible name **Replace selection**) explicitly opts in to replace only the active target selection via `WindowsReplaceHost` (`EM_GETSEL` + undoable `EM_REPLACESEL`, zero clipboard access) after verifying the target HWND, foreground window, focus, password/elevation gates, unlocked project state, and exact live selection equality. It is never armed automatically and falls back safely to **Copy** or **Open in app** on any refusal (such as focus loss, selection change, read-only/non-Edit control, or locked Windows screen).
- **Open in app** brings the main window forward on the Translate view with the selected text and the translation filled in. It replaces the draft that was there and submits nothing.
- **Close** closes the strip. **Esc** does the same.

A long translation scrolls inside the strip. You can also select part of it there.

If you close the strip while it is translating, the translation is stopped and its result is thrown away. A press while a selection is being read or translated is ignored. A press while a result is shown starts again with the new selection. Each strip run increments a monotonic `Flow` run number, matching the main composer's `RequestSeq` (`apps/desktop/src/composer.rs`) stale-completion guard so cancelled or superseded background responses never overwrite newer UI state.

One job runs at a time. While the strip translates, the main window is busy, and Esc in the main window stops the translation. If the main window is already working on something, the strip says so and does not read anything.

## When there is no translation

The strip then shows one plain sentence instead, and Copy is not available.

| Case | What the strip says |
| --- | --- |
| The selection could not be taken | The reader's own sentence, the same as the main window shows. All cases are listed in [selection.md](selection.md#what-it-refuses), for example "That is a password field. Password fields are never read." or "No text is selected there. Select some text, then try again." |
| No translation model is set up | "No translation model is set up yet. Open the app to set one up." Nothing is translated. |
| The language could not be detected | "The language of the selection could not be identified. Choose Open in app and pick the source language." |
| The translation failed | The error, as the main window words it. |
| The main window is busy | "The app is working on something else. Try again when it has finished." |

In the middle three cases the text was read, so Open in app is available and brings the text into the main window without a translation.

If the app was started with `--backend fake`, the small line starts with "Demo" and the text is sample output, not a translation. The app does not choose that backend by itself.

## What it never does

- It does not read the clipboard, and it does not send Ctrl+C or any other key to the other application. The selection is read through Windows UI Automation by the same code as the **Use selection from last window** button.
- It writes to the clipboard only when you press Copy. If you select text inside the strip and press Ctrl+C yourself, that is also your own copy.
- It writes nothing to the other application automatically. Target replacement runs **only** when you click **Replace**, never touches the clipboard, uses `EM_GETSEL` + undoable `EM_REPLACESEL` (`WindowsReplaceHost`) after live foreground/focus/selection verification, and refuses non-Edit controls or changed focus/selection.
- It reads nothing that the reader refuses: password fields, fields that do not say whether they hold a password, applications that run as administrator, selections over 20,000 characters and the other cases in [selection.md](selection.md). No refusal was loosened for the shortcut.
- It installs no keyboard hook and does not watch what you type. Windows is asked to report that one key combination. One press causes one read.
- It does not log or print the selected or translated text.

## How the window is found

At the press, the app notes which window is in front and reads from that window only. The strip opens after the read has finished, so that the other window keeps the keyboard while it is read. This is why nothing appears for a moment after the press when an application answers slowly.

If the window in front is Universal Translator itself, the strip says "That is this application. Select text in another application."

The strip takes the keyboard when it opens, so that Esc closes it. The window you were in loses the keyboard focus until you close the strip or click back.

## Turning it off

Start the app with `--no-shortcut`. The key combination is then not registered and the strip is never created.

The Help view says which state applies:

- the shortcut is on;
- it is off for this session, because of `--no-shortcut`;
- it is not available on this system;
- it could not be registered because another program is using Ctrl+Alt+T. Close that program and start the app again. The combination cannot be changed yet.

## Other systems

On macOS and Linux there is no global shortcut yet. The Help view says "The selection shortcut is not available on this system." The strip window and its rules are compiled and tested there, but nothing opens it.

## Test entries

`--strip-log <file>` makes the app add one line of JSON to the file for each change of the strip. A line carries the state, the small line, a character count and a SHA-256 digest of the translation, never the text. It exists for the script below.

```json
{"event":"shown","phase":"Shown","heading":"Demo · English to German","chars":86,"sha256":"…","notice":"","has_warning":false,"can_open":true,"visible":true}
{"event":"refusal","phase":"Refused","refusal":"password"}
```

`--render-strip <png>` draws the strip to a new file without opening a window and without the shortcut. `--text <text>` with `--backend <spec>` translates the text through the same call as the shortcut. `--refusal <code>` draws a refusal, `--working` the waiting state, `--warning <text>` adds a warning line, and `--theme light` or `--theme dark` picks the colours. Without `--backend` it draws the "no translation model" message.

## What was checked

All of this was run on 18 December 2026 on one Windows 11 machine with a debug build.

### Tests that run on every system

`cargo test --manifest-path apps/desktop/Cargo.toml strip` makes no system calls except where noted.

| Area | Checked |
| --- | --- |
| Order of events | Idle, reading, translating, shown. A refused read ends the run without translating. A failed translation ends it with a reason. A press while reading or translating is ignored. A press after a result or a refusal starts a new run. Closing during a translation asks for it to be stopped, and whatever that run delivers later is dropped, also after a new run has started. |
| Small line and warning | Both languages are named. "Demo" appears only for the `fake` backend, not for an empty or a real one. Several warnings become one line. |
| Placement | The arithmetic for bottom centre, with a second screen at another scale and a screen smaller than the strip. |
| Strip window, without a display | Every control has an accessible name in every state. There are four buttons (`Copy`, `Replace selection`, `Open in app`, `Close`); `Replace selection` stays unarmed (`replace_armed = false`) unless explicitly clicked, calls `replace_with_plan` on opt-in, and preserves `Copy` / `Open in app` on any guard refusal without touching the clipboard. Esc closes in every state. A refusal shows the reader's sentence, no translation and nothing of the result before it. While translating only Close works. |
| Open in app | The Translate view receives the text, the translation, the small line and the warning. Nothing is submitted. |
| Help | The four states have different sentences and the main window shows the one it is given. |
| Shortcut thread, Windows only | With a key combination nobody types (not Ctrl+Alt+T): a hot-key message reaches the caller, another identifier does not, dropping the registration ends the thread, a combination that is held is reported as taken, and it is free again afterwards. The press is simulated by posting the message. No key is sent. |

These tests ran on Windows only. See below for the other systems.

### On Windows by script

[`scripts/test-shortcut-strip.ps1`](../scripts/test-shortcut-strip.ps1) starts the app with the demo backend, opens small windows of its own with known text, brings one to the front and sends Ctrl+Alt+T. It needs PowerShell 7 and an interactive session. Unlike `test-selection.ps1` it sends keys and takes the keyboard focus for about a minute, so do not type while it runs. It sends keys only while one of its own windows or the strip is in front. It uses a database of its own in a temporary folder. It compares the clipboard's change counter and does not read the clipboard. With `-Copy` it also presses Copy, which replaces what is on your clipboard with the test sentence.

```powershell
pwsh -File scripts/test-shortcut-strip.ps1 -Exe <path to ut-desktop.exe> [-Copy]
```

The Wave K run (`#238`, December 26, 2026) expanded `scripts/test-shortcut-strip.ps1` to 15 cases (adding explicit opt-in `Replace` button checks). When Windows session 1 ran under a locked desktop (`FG_HWND=0` via `LogonUI.exe`), `2/15` non-foreground checks ran cleanly while `13/15` foreground-keystroke cases were safely refused due to `FG_HWND=0` (`12/12` passed earlier on an unlocked session in Wave G). An unlocked 15-case shortcut-strip sweep and non-Windows global selection shortcuts remain open under `#4`.

| Case | Expected and observed |
| --- | --- |
| Shortcut at start | Registered. The app reported "on". |
| Ctrl+Alt+T over a text box with 81 characters selected | The strip showed "Demo · English to German" and a translation of 86 characters whose digest matches the expected demo output. The text box, its selection and the clipboard counter were unchanged. |
| The strip window | Top-most, 720 by 170, centred, 96 pixels above the bottom of the primary screen, and in front. |
| Esc | Closed the strip. |
| A second press after closing | Showed a result again. |
| Caret only | `no-selection`, with the reader's sentence and no translation. Open in app was not offered. |
| Password box with all text selected | `password`, with the reader's sentence and no translation. |
| One digit selected | Not translated. The strip said the language could not be identified. |
| Open in app | The strip closed, the main window came to the front, and its source and result fields held the selection and the translation. The clipboard counter was unchanged. |
| Copy (`-Copy`) | The clipboard counter did not move before the press. After it the clipboard held the translation. |
| A second copy of the app | Reported the shortcut as taken. |
| `--no-shortcut` | The app reported "off", wrote nothing more after the key was sent, and no strip appeared. |
| App started with an empty backend | The text was read and not translated. The strip said "No translation model is set up yet. Open the app to set one up." and did not say "Demo". |

The buttons were pressed and the main window's fields were read through UI Automation, not with the mouse.

The script is only reliable on a computer that is left alone. Two earlier runs on the same machine failed part-way: the script's window lost its selection or was closed and the app exited while the script waited, which is what happens when someone else uses the keyboard or mouse during the run. The script now stops with a message in that case instead of reporting a wrong result. An earlier version of the script also sent a spare key to get its window to the front, and that key typed over the selection. It no longer sends that key.

### Pictures

`--render-strip` was used to draw a translation, a long translation, a warning line, the waiting state, a password refusal and the "no translation model" message, in light and in dark. The pictures were looked at. One fault was found and fixed: the scroll bar covered the end of long lines.

## What was not checked

- **The hot key tests on the build service.** The Windows build machine runs without an interactive desktop and cannot register a hot key, so the two hot key thread tests skip themselves there. They run on a developer's machine.
- **Real applications.** Only the script's own text boxes were read. Word, a browser, a terminal, a PDF reader and others were not tried. Their text interfaces differ and some will only ever give a refusal. See [selection.md](selection.md#what-was-not-tested).
- **An administrator's window.** The refusal is covered by the reader's rules tests only.
- **Focus in real use.** The script confirms that the strip came to the front and that Esc reached it, once per case, on one machine, with the script's own window in front before. It was not checked over a full-screen application, a game, a remote desktop session or a window that refuses to give up the front. If Windows does not let the strip come forward, Esc will not reach it until you click it. Close still works with the mouse.
- **Returning the keyboard.** After the strip closes, which window Windows puts in front was not checked.
- **Several monitors and high-DPI placement.** The machine had one primary screen in portrait. The strip was at the bottom centre of it. A second monitor, mixed scale factors, a taskbar at the top or the side and a taskbar taller than usual were not tried. The strip keeps a fixed distance of 96 pixels (at 100 percent scale) from the bottom of the screen. It does not ask Windows where the taskbar is.
- **The look of the real window.** The pictures come from the app's software renderer. The on-screen window without a frame was confirmed by position, size and top-most flag, not by a screenshot. Light and dark were looked at in the pictures only.
- **A real translation model through the shortcut.** Every shortcut run used the test backend. One real run went through `--render-strip`, which uses the same translation call: Qwen2.5 14B through Ollama on the processor took 61 seconds for two sentences and left out "from the post office". ![The strip with a German translation in dark colours](screenshots/shortcut-strip.png) Warnings from a real model and stopping a slow translation with Close were not exercised. The stop is covered by the order-of-events tests.
- **A press while busy, from the keyboard.** The demo backend answers too fast for a script to press again in time. Covered by the order-of-events tests.
- **Another program holding Ctrl+Alt+T.** A second copy of this app was used as that program. Programs that take the keys through a keyboard hook, and keyboard layouts where Ctrl+Alt acts as AltGr, were not tried.
- **Screen readers.** The names are tested. What Narrator or NVDA announce when the strip opens was not listened to.
- **macOS and Linux.** No build or test was run there for this change. The Windows-only parts are behind `cfg(windows)`, and the other branch of that code was compiled and tested once on Windows by switching the conditions by hand. CI is the real check.
- **Replacing the selection in browsers, Word, and non-Edit controls.** Guarded opt-in replacement (`WindowsReplaceHost`) works on standard/rich Edit controls (`EM_GETSEL` / `EM_REPLACESEL`) in an unlocked foreground session and safely refuses with `unsupported-os` or `focus-changed` otherwise; browser/Word UIA target replacement, unlocked 15-case strip sweep, and macOS/Linux selection shortcuts remain open under `#4`.

### Manual check

1. Start the app. Open Help and confirm it says the shortcut is on.
2. Minimize the app. In a text editor, select a sentence and press Ctrl+Alt+T.
3. Confirm that the strip opens at the bottom centre, shows the translation, and that the editor's text and your clipboard are unchanged.
4. Press Copy and paste somewhere. Press Esc and confirm that the strip closes.
5. Press Ctrl+Alt+T again and choose Open in app. Confirm that the main window comes forward with the text and the translation.
6. Repeat with nothing selected and with a password field. Each should show its reason and no translation.
7. Start the app with `--no-shortcut` and confirm that the key does nothing and that Help says the shortcut is off.
