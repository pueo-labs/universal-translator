# Use a selection from another window

On Windows the Translate view has a button named **Use selection from last window** (`Use selection`), and the **Ctrl+Alt+T** strip adds an explicit opt-in **Replace** button (`WindowsReplaceHost`). This page says what reading and guarded replacement do, what they refuse, what was run and what was not.

It belongs to the "Deliberate selection" work in [delivery-waves.md](delivery-waves.md). Read-only capture (`read_window_capture` -> `PreviewCapture`) is always strictly separate from opt-in insertion (`InsertPlan` / `PreviewInsertPhase::InsertArmed` -> `verify_before_insert` -> `execute_guarded_insert`).

## What the button does

1. Select text in another application.
2. Switch to Universal Translator and press the button. It is shown while the source field is empty, so it never replaces something you typed.
3. The selected text appears in the source field. A status line names the program it came from and the number of characters, for example "Took 35 characters from editor. Nothing was changed there."
4. Check the text, then press Translate yourself. Nothing is translated automatically.

If the text cannot be taken, the source field stays as it was and the status line gives the reason.

## What it never does

- It never writes automatically to the other application. Live replacement runs only after an explicit opt-in arming step (`InsertPlan` / strip **Replace** button or test CLI `--replace-selection-from`), and even then only via `WindowsReplaceHost` (`EM_GETSEL` + undoable `EM_REPLACESEL` with `WPARAM(1)`) after verifying exact target window/control identity, foreground status, focus, password/elevation gates, unlocked project state, and unchanged selection text.
- It never touches the clipboard on either read or guarded replacement (`clipboard_touched: false`). It does not send Ctrl+C or any simulated keystroke.
- It installs no keyboard hook and watches nothing in the background. One press causes one read.
- It does not log or print the text. The status line and test reports carry a program name, a character count and, in test JSONs, a SHA-256 digest (`InsertGuardError` codes: `focus-changed`, `selection-changed`, `window-gone`, `password-field`, `elevated-window`, `project-locked`, `cancelled`, `unsupported-os`).

The read uses Windows UI Automation, the interface screen readers use. It runs on a short-lived thread so that a slow application cannot freeze the window. That thread ends when the read ends.

## How the other window is found

When you press the button, our window is in front. Windows keeps its top-level windows in front-to-back order. The window you used just before is the next ordinary window below ours in that order. The app reads that order once, at the press. It skips its own windows, hidden and minimized windows, tool windows, the desktop and the taskbar.

This needs no hook, no timer and no record of where you have been. It can pick the wrong window in two cases. A window set to stay on top sits above ours and is not considered. If you minimized the window you were using, the one below it is taken instead. The status line names the program, so a wrong pick is visible before you translate.

Inside that window the app looks for the control with keyboard focus. A window that is no longer in front often reports none. In that case the app looks for the one text control in the window that holds a selection. It compares where each selection starts and ends. It reads no text during this search and does not ask password fields about their selection at all.

## What it refuses

Every check below runs before any text is read, except the last three.

| Case | Status line | Why |
| --- | --- | --- |
| Password field | "That is a password field. Password fields are never read." | Uses the control's password flag. Classic edit controls are also checked for the password style. |
| Password flag not stated | "The field did not say whether it holds a password. It is not read." | Unknown is treated as a password. |
| Application runs as administrator | "That application runs as administrator. It is not read." | We do not read across that boundary. If the level cannot be checked, the answer is the same refusal. |
| Our own window | "That is this application." | There is nothing to bring in. |
| No text interface | "That application does not share its selection." | Some applications and older controls do not offer one. Paste instead. |
| Nothing selected, a caret only, or only spaces | "No text is selected there." | |
| Several separate ranges selected | "More than one piece of text is selected there. None was taken." | No range is read. |
| Several fields with a selection | "More than one field in that window has selected text. None was taken." | The app does not guess. |
| No other window, or the window has closed | "No other window was found." or "That window has closed." | |
| Longer than 20,000 characters | "The selection is too long. Nothing was taken." | The text is not shortened. The limit counts UTF-16 units, so some symbols and emoji count as two. |
| The window or control changed during the read | "The window changed while it was read. The text was discarded." | The process, window, control identifier, control type and class name are compared before and after. |
| Windows reports an error | "The selection could not be read." | No partial text is used. |

The app never needs these to succeed. Paste still works everywhere.

## Other systems

`SelectionBackend` defines explicit capabilities across `WindowsUia`, `MacOsAccessibility`, and `LinuxWaylandX11`. On macOS and Linux, both **Use selection** and guarded replacement remain unavailable (`Read refusal: unavailable`, `Insert error: unsupported-os`), and the rules compile and pass unit tests without platform bindings.

## Test entries

The desktop program accepts three headless single-shot test entries without opening a window:

- `--read-selection-from <handle>` reads one selection and prints JSON (`accepted`, `chars`, `sha256`, `source` or `refusal`).
- `--verify-insert-from <handle> [--expected-text <str>] [--project-locked] [--cancel]` runs `verify_insert_window` non-destructively (`allowed`, `error`, `mutated_target: false`, `clipboard_touched: false`).
- `--replace-selection-from <handle> --expected <str> --replacement <str> [--project-locked] [--cancel]` runs `replace_insert_window` (`WindowsReplaceHost`, `EM_GETSEL` + undoable `EM_REPLACESEL`) through all `execute_guarded_insert` preconditions and prints JSON (`allowed`, `error`, `mutated_target`, `clipboard_touched: false`).

```json
{"accepted":true,"chars":35,"sha256":"…","source":"pwsh"}
{"accepted":false,"refusal":"password","message":"That is a password field. Password fields are never read."}
{"allowed":false,"error":"focus-changed","message":"The active window or field changed before inserting. Nothing was changed there.","mutated_target":false,"clipboard_touched":false}
```

It prints a count and a digest, never the text. It cannot read a password field or an administrator's window, because it goes through the same checks. It exists for the script below. A program that can start it could already ask Windows the same questions itself.

## What was run

### On every commit, on Windows, macOS and Linux

`cargo test --manifest-path apps/desktop/Cargo.toml selection` runs the rules with made-up inputs. It makes no system calls.

| Area | Checked |
| --- | --- |
| Accept | One range is returned as it is. Windows line ends become plain line ends. |
| Refuse before reading | Password, unknown password flag, administrator, unknown level, own window and no text interface. A stand-in for the system confirms that text is never requested in these cases. |
| Refuse after reading | No range, a caret, only spaces, several ranges, over the limit, and each of the five identity fields changing or the control disappearing. |
| Limit | 20,000 units accepted, 20,001 refused, counted in UTF-16 units. |
| Report | The JSON and the status line do not contain the text. |
| Window | The button has a name and is offered only on Windows. A read in progress blocks a second one. An accepted result fills the source field and submits nothing. A refusal leaves the source field alone and shows its reason. |

### On Windows by script and Notepad

[`scripts/test-selection.ps1`](../scripts/test-selection.ps1) opens small windows of its own (`ShowWindow(..., SW_SHOWNOACTIVATE)`) and runs `--read-selection-from`, `--verify-insert-from`, and `--replace-selection-from` (`29` cases total: cases `1..25` non-foreground read + verify-insert guards, plus cases `26..29` foreground live replace on a duplicate-occurrence WinForms `TextBox`). It needs PowerShell 7, sends no keys, never touches the clipboard, and verifies field contents and selection bounds afterward.

```powershell
pwsh -File scripts/test-selection.ps1 -Exe <path to ut-desktop.exe>
```

In Wave K (`v1.0.0`, `#238`, December 26, 2026) on Windows 11 while desktop session 1 had `FG_HWND=0` (locked screen):

- **Cases `1..25` (`test-selection.ps1`):** `25/25` non-foreground read and guarded-verify cases passed (`fixture_unchanged=True`, `clipboard_unchanged=True`); cases `26..29` stopped honestly at `L419` (`Could not focus duplicate-occurrence fixture for live replace tests`) because `SetForegroundWindow` cannot activate a window on a locked desktop (`FG_HWND=0`).
- **Windows 11 Notepad (`RichEditD2DPT`, `HWND=6229832`):** Empty selection refused (`no-selection`), selected text accepted (`accepted=true`, `chars=35`), and both `--verify-insert-from` and `--replace-selection-from` safely refused under `FG_HWND=0` (`allowed=false`, `error="focus-changed"`, `mutated_target=false`, `clipboard_touched=false`, `doc_unchanged=True`). Unlocked live Edit/TextBox/Notepad replacement must be verified in an unlocked interactive session.

Historical Preview/Wave baseline (18 December 2026, initial 18 cases):

| Case | Expected and observed |
| --- | --- |
| Selection in a text box, by the field's handle | Accepted, 35 characters, digest matches |
| The same selection, found from the window's handle | Accepted, 35 characters, digest matches |
| Caret only, by field and by window | `no-selection` both times |
| Password text box with all text selected, by field and by window | `password` both times |
| Masked text box, by field | `password` |
| Ordinary selection in a window that also has a password field with a selection | Accepted, the ordinary text only, digest matches |
| Two ordinary fields with a selection each | `several-controls` |
| Selection of exactly 20,000 characters | Accepted, digest matches |
| Selection of 20,001 characters | `too-long` |
| Window with a button and no text field | `no-text-support` |
| Edit control of the oldest kind, created without visual styles, by field and by window | `no-text-support` both times. It offered no text interface. |
| The same kind with the password style, by field | `password` |
| The same password control, by window | `no-text-support`. Nothing in the window offered text. |
| Window closed before the read | `window-gone` |
| A number that is not a window | `window-gone` |

The fixture windows were not in front during these reads. That matches the state of the other window when the real button is pressed.

Under Windows PowerShell 5.1 the script's text boxes are built on an older layer that offers no text interface. The app answered `no-text-support` for them and still answered `password` for the password boxes. The script therefore asks for PowerShell 7.

## What was not tested

- **Pressing the real button.** The script calls the test entry with a handle. Finding the previous window from the window order has no automated test. A script cannot press the button without sending input, and a read from the window in front would read a real application. Check it by hand.
- **Real applications and unlocked live replacement.** Windows 11 Notepad (`RichEditD2DPT`) passed read and safe `focus-changed` refusal under a locked desktop (`FG_HWND=0`), while unlocked foreground live-replace (`26..29` and Notepad UI insert), browser, Word, terminal, PDF, and macOS/Linux Accessibility targets remain open under `#4`.
- **An administrator's window.** The refusal is covered by the rules tests only.
- **Several separate ranges.** No fixture control could hold them. Covered by the rules tests only.
- **A window that changes during the read.** Covered by the rules tests only. The script covers a window that closed before the read.
- **A screen reader running at the same time**, and reading while another program holds the application busy. Each question to the other application gives up after a few seconds, and this was not measured.
- **macOS and Linux.** Only the cross-OS `SelectionBackend` capability and guard unit tests run (`MacOsAccessibility` and `LinuxWaylandX11` refuse honestly).
- **Live replacement outside unlocked classic Edit / WinForms controls.** Guarded opt-in replacement (`WindowsReplaceHost` via `EM_GETSEL` + undoable `EM_REPLACESEL`) is built and unit/guard-tested (`25/25` non-fg pass in Wave K), while unlocked live replacement (`26..29`), browser/Word UIA targets, and macOS/Linux Accessibility insertion remain open under `#4`.

### Manual check

1. Open a plain text editor, type a sentence and select part of it.
2. Switch to Universal Translator, open Translate with an empty source field and press **Use selection from last window**.
3. Confirm that the source field holds exactly the selected text and that the status line names the editor.
4. Confirm that the editor's text and your clipboard are unchanged.
5. Repeat with nothing selected, with a password field in a sign-in form, and with an editor started as administrator. Each should give its refusal and leave the source field empty.
