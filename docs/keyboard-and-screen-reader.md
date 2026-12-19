# Keyboard and screen-reader checks

A screen reader announces the name a control exposes. A text field with no name is announced as "edit" and nothing else. This page records which names and keys are checked, how, and which checks still need a person.

## What changed after Preview 14

Twenty-two text fields and lists had no name. They include the file path, tone, project, model, correction, Whisper model path, and the Discover fields for tokens, actions and agreed meanings. Each now has a name that matches its visible label.

Keyboard shortcuts did nothing in a new window until something was clicked. The window now gives focus to its shortcut handler when it opens, so Alt and a digit, Esc and Ctrl+Enter work from the first key.

## Checked on every commit

Nineteen tests drive the real window through its accessibility tree on Windows, macOS and Linux. They need no display server beyond the test backend and no model.

| Test | What it establishes |
| --- | --- |
| Every control in every view has a name | Buttons, text fields, lists, checkboxes and switches in all nine views expose a name |
| A hidden sidebar and a busy window keep their names | The same holds with the sidebar hidden, with text in the editor and while a job runs |
| Alt and a digit opens each view | Alt+1 to Alt+9 select the nine views from a new window |
| Escape cancels a running job and leaves the sidebar alone | Esc stops the worker and does not hide the sidebar |
| Control Enter submits only when there is text | Ctrl+Enter does nothing on an empty draft |
| A named button runs its default action | Invoking a control by name through the tree has the same effect as a click |
| Tab then Enter reaches the sidebar, header and composer buttons | Focus moves with Tab through the sidebar, the header and the editor, and Enter activates the focused button |
| A recent translation is a named button that puts its text back | An entry under Recent has a name and restores its text, translation and languages |

Run them with `cargo test --manifest-path apps/desktop/Cargo.toml a11y`.

## Checked on Windows by script

[`scripts/test-accessibility.ps1`](../scripts/test-accessibility.ps1) starts the built app with a temporary profile and reads what Windows UI Automation exposes, which is what Narrator and NVDA read. It covers each view at display scales 1.0, 1.5 and 2.0.

```powershell
powershell -NoProfile -File scripts/test-accessibility.ps1 -Exe .\bin\ut-desktop.exe
```

On 18 December 2026 on Windows 11, all 27 combinations of nine views and three scales reported no unnamed control and no control outside the window.

The script also tries a Tab walk by posting keys to the app's own window. Windows lets only the foreground window take keyboard focus. Started from a background terminal, the script reports that Tab was not exercised. It does not send keys to the whole desktop to work around this. Run it from a terminal and leave the app in front to include the walk.

## Still needs a person

- **Speech.** No test listens to a screen reader. NVDA and Narrator on Windows, VoiceOver on macOS and Orca on Linux each need a pass through translate, review and recover.
- **Order.** The tests show that Tab moves and that names exist. They cannot judge whether the order makes sense to a listener.
- **Text scaling and contrast.** The script checks that controls stay inside the window at three display scales. It does not check clipped text, system text size or contrast.
- **A clean computer.** The first-launch check in [delivery waves](delivery-waves.md#first-launch-and-recovery) still needs a disposable installation.

Report a control that is announced without a name, or a view a key cannot reach, in [issue #11](https://github.com/pueo-labs/universal-translator/issues/11).
