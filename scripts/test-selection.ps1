<#
.SYNOPSIS
Check that the desktop app reads a selection through Windows and refuses the
cases it must refuse.

.DESCRIPTION
Opens small windows of its own with known text. For each case it starts the
desktop app with --read-selection-from and the handle of one of those windows
or fields. The app prints a count and a SHA-256 digest of what it read, or the
reason it read nothing. It never prints the text.

The windows are shown without taking focus. No keys are sent. The clipboard is
not used. No other application is read. Each field is compared before and
after to confirm that nothing was written to it.

Run it in an interactive Windows session with PowerShell 7. See
docs/selection.md.
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Out
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class UtSelectionWindow {
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int command);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint process);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    public static void Front(IntPtr h) {
        uint process;
        uint other = GetWindowThreadProcessId(GetForegroundWindow(), out process);
        uint me = GetCurrentThreadId();
        bool joined = other != 0 && other != me && AttachThreadInput(me, other, true);
        BringWindowToTop(h);
        SetForegroundWindow(h);
        if (joined) AttachThreadInput(me, other, false);
    }
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr CreateWindowExW(int ex, string cls, string text, int style, int x, int y, int w, int h,
        IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageW(IntPtr h, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageW(IntPtr h, uint message, out int w, out int l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowTextW(IntPtr h, System.Text.StringBuilder text, int max);

    // An edit control of the oldest kind, created without visual styles.
    public static IntPtr Edit(IntPtr parent, string text, int start, int end, bool password, int top) {
        int style = 0x50800080 | (password ? 0x20 : 0);   // child, visible, border, scrolls sideways
        IntPtr h = CreateWindowExW(0, "EDIT", text, style, 10, top, 420, 24, parent, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
        if (h == IntPtr.Zero) throw new InvalidOperationException("The edit control was not created.");
        SendMessageW(h, 0x00B1, (IntPtr)start, (IntPtr)end);   // EM_SETSEL
        return h;
    }
    public static string State(IntPtr h) {
        var text = new System.Text.StringBuilder(32768);
        GetWindowTextW(h, text, text.Capacity);
        int start, end;
        SendMessageW(h, 0x00B0, out start, out end);   // EM_GETSEL
        return text + "|" + start + "|" + end;
    }
}
'@

# Windows PowerShell 5.1 builds its text boxes on an older layer that offers
# no text interface, so the app can only answer no-text-support for them.
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'Run this script with PowerShell 7 (pwsh).' }
$exePath = (Resolve-Path -LiteralPath $Exe).Path
# Built from character codes so the file reads the same in every code page.
$known = 'Der Zug f' + [char]0xE4 + 'hrt um 09:30 von Gleis 4.'
$before = 'Not selected. '
$after = ' Also not selected.'
$secret = 'fixture-only-not-a-real-password'
$limit = 20000

function Get-Digest([string]$text) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        return -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text)) | ForEach-Object { $_.ToString('x2') })
    } finally { $sha.Dispose() }
}

function New-Box([string]$text, [int]$start, [int]$length) {
    $box = New-Object System.Windows.Forms.TextBox
    $box.Width = 420
    $box.MaxLength = 0
    $box.Text = $text
    $box.Select($start, $length)
    return $box
}

# A window that is shown without becoming the active window.
function Show-Fixture([System.Windows.Forms.Control[]]$boxes = @()) {
    $form = New-Object System.Windows.Forms.Form
    $form.Text = 'Selection test fixture'
    $form.ShowInTaskbar = $false
    $form.StartPosition = 'Manual'
    $form.Location = New-Object System.Drawing.Point(40, 40)
    $form.ClientSize = New-Object System.Drawing.Size(440, (20 + 34 * [Math]::Max(1, $boxes.Count)))
    $top = 10
    foreach ($box in $boxes) {
        $box.Location = New-Object System.Drawing.Point(10, $top)
        $top += 34
        $form.Controls.Add($box)
    }
    $handle = $form.Handle
    foreach ($box in $boxes) { $null = $box.Handle }
    [UtSelectionWindow]::ShowWindow($handle, 4) | Out-Null   # SW_SHOWNOACTIVATE
    [System.Windows.Forms.Application]::DoEvents()
    return $form
}

# Run one read. The fixture answers the app's questions on this thread, so
# keep handling messages while the app runs.
function Read-Selection([IntPtr]$handle) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exePath
    $info.Arguments = '--read-selection-from ' + $handle.ToInt64()
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($info)
    try {
        $reader = $process.StandardOutput.ReadToEndAsync()
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while (-not $process.HasExited) {
            if ($clock.Elapsed.TotalSeconds -gt 60) { $process.Kill(); throw 'The app did not answer within 60 seconds.' }
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 10
        }
        $text = $reader.Result
        if ($process.ExitCode -ne 0) { throw "The app exited with code $($process.ExitCode)." }
        return $text | ConvertFrom-Json
    } finally { $process.Dispose() }
}

$results = New-Object System.Collections.Generic.List[object]

function Get-State([object[]]$watch) {
    return @($watch | ForEach-Object {
            if ($_ -is [IntPtr]) { [UtSelectionWindow]::State($_) }
            else { '{0}|{1}|{2}' -f $_.Text, $_.SelectionStart, $_.SelectionLength }
        }) -join "`n"
}

function Add-Case([string]$name, [string]$expect, [IntPtr]$handle, [object[]]$watch, [string]$text) {
    $row = [ordered]@{ case = $name; expected = $expect; got = ''; chars = $null; ran = $false; fixture_unchanged = $null; clipboard_unchanged = $null; pass = $false; note = '' }
    try {
        $state = Get-State $watch
        $clipboard = [UtSelectionWindow]::GetClipboardSequenceNumber()
        $answer = Read-Selection $handle
        $row.ran = $true
        if ($answer.accepted) {
            $row.got = 'accepted'
            $row.chars = $answer.chars
            $ok = $expect -eq 'accepted' -and $answer.chars -eq $text.Length -and $answer.sha256 -eq (Get-Digest $text)
            if ($expect -eq 'accepted' -and -not $ok) { $row.note = 'The count or the digest does not match the selected text.' }
        } else {
            $row.got = $answer.refusal
            $ok = $expect -eq $answer.refusal
        }
        $row.fixture_unchanged = ($state -ceq (Get-State $watch))
        $row.clipboard_unchanged = ([UtSelectionWindow]::GetClipboardSequenceNumber() -eq $clipboard)
        $row.pass = [bool]($ok -and $row.fixture_unchanged -and $row.clipboard_unchanged)
    } catch {
        $row.note = $_.Exception.Message
    }
    $results.Add([pscustomobject]$row)
}

function Verify-Insert([IntPtr]$handle, [string]$expectedText, [bool]$projectLocked, [bool]$cancelled) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exePath
    $info.ArgumentList.Add('--verify-insert-from')
    $info.ArgumentList.Add($handle.ToInt64().ToString())
    $info.ArgumentList.Add('--expected-text')
    $info.ArgumentList.Add($expectedText)
    if ($projectLocked) { $info.ArgumentList.Add('--project-locked') }
    if ($cancelled) { $info.ArgumentList.Add('--cancel') }
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($info)
    try {
        $reader = $process.StandardOutput.ReadToEndAsync()
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while (-not $process.HasExited) {
            if ($clock.Elapsed.TotalSeconds -gt 60) { $process.Kill(); throw 'The app did not answer within 60 seconds.' }
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 10
        }
        $text = $reader.Result
        if ($process.ExitCode -ne 0) { throw "The app exited with code $($process.ExitCode)." }
        return $text | ConvertFrom-Json
    } finally { $process.Dispose() }
}

function Add-VerifyCase([string]$name, [string]$expect, [IntPtr]$handle, [object[]]$watch, [string]$expectedText, [bool]$projectLocked = $false, [bool]$cancelled = $false) {
    $row = [ordered]@{ case = $name; expected = $expect; got = ''; chars = $null; ran = $false; fixture_unchanged = $null; clipboard_unchanged = $null; pass = $false; note = '' }
    try {
        $state = Get-State $watch
        $clipboard = [UtSelectionWindow]::GetClipboardSequenceNumber()
        $answer = Verify-Insert $handle $expectedText $projectLocked $cancelled
        $row.ran = $true
        $row.got = if ($answer.allowed) { 'allowed' } else { [string]$answer.error }
        $ok = (-not $answer.allowed) -and ($answer.error -eq $expect) -and (-not $answer.mutated_target) -and (-not $answer.clipboard_touched)
        $row.fixture_unchanged = ($state -ceq (Get-State $watch))
        $row.clipboard_unchanged = ([UtSelectionWindow]::GetClipboardSequenceNumber() -eq $clipboard)
        $row.pass = [bool]($ok -and $row.fixture_unchanged -and $row.clipboard_unchanged)
    } catch {
        $row.note = $_.Exception.Message
    }
    $results.Add([pscustomobject]$row)
}

function Replace-Selection([IntPtr]$handle, [string]$expectedText, [string]$replacementText, [bool]$projectLocked, [bool]$cancelled) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exePath
    $info.ArgumentList.Add('--replace-selection-from')
    $info.ArgumentList.Add($handle.ToInt64().ToString())
    $info.ArgumentList.Add('--expected')
    $info.ArgumentList.Add($expectedText)
    $info.ArgumentList.Add('--replacement')
    $info.ArgumentList.Add($replacementText)
    if ($projectLocked) { $info.ArgumentList.Add('--project-locked') }
    if ($cancelled) { $info.ArgumentList.Add('--cancel') }
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.CreateNoWindow = $true
    $process = [System.Diagnostics.Process]::Start($info)
    try {
        $reader = $process.StandardOutput.ReadToEndAsync()
        $clock = [Diagnostics.Stopwatch]::StartNew()
        while (-not $process.HasExited) {
            if ($clock.Elapsed.TotalSeconds -gt 60) { $process.Kill(); throw 'The app did not answer within 60 seconds.' }
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds 10
        }
        $text = $reader.Result
        if ($process.ExitCode -ne 0) { throw "The app exited with code $($process.ExitCode)." }
        return $text | ConvertFrom-Json
    } finally { $process.Dispose() }
}

function Set-FrontControl([System.Windows.Forms.Form]$form, [System.Windows.Forms.Control]$control) {
    $handle = $form.Handle
    foreach ($attempt in 1..6) {
        $form.Activate()
        [UtSelectionWindow]::Front($handle)
        $control.Focus() | Out-Null
        [System.Windows.Forms.Application]::DoEvents()
        if ([UtSelectionWindow]::GetForegroundWindow() -eq $handle) { return $true }
        Start-Sleep -Milliseconds 30
    }
    return ([UtSelectionWindow]::GetForegroundWindow() -eq $handle)
}

function Add-ReplaceRefusalCase([string]$name, [string]$expect, [IntPtr]$handle, [object[]]$watch, [string]$expectedText, [string]$replacementText, [bool]$projectLocked = $false, [bool]$cancelled = $false) {
    $row = [ordered]@{ case = $name; expected = $expect; got = ''; chars = $null; ran = $false; fixture_unchanged = $null; clipboard_unchanged = $null; pass = $false; note = '' }
    try {
        $state = Get-State $watch
        $clipboard = [UtSelectionWindow]::GetClipboardSequenceNumber()
        $answer = Replace-Selection $handle $expectedText $replacementText $projectLocked $cancelled
        $row.ran = $true
        $row.got = if ($answer.allowed) { 'allowed' } else { [string]$answer.error }
        $ok = (-not $answer.allowed) -and ($answer.error -eq $expect) -and (-not $answer.mutated_target) -and (-not $answer.clipboard_touched)
        $row.fixture_unchanged = ($state -ceq (Get-State $watch))
        $row.clipboard_unchanged = ([UtSelectionWindow]::GetClipboardSequenceNumber() -eq $clipboard)
        $row.pass = [bool]($ok -and $row.fixture_unchanged -and $row.clipboard_unchanged)
    } catch {
        $row.note = $_.Exception.Message
    }
    $results.Add([pscustomobject]$row)
}

function Add-ReplaceSuccessCase([string]$name, [System.Windows.Forms.Form]$form, [System.Windows.Forms.TextBox]$box, [string]$expectedText, [string]$replacementText, [string]$expectedFullTextAfter) {
    $row = [ordered]@{ case = $name; expected = 'replaced-first-only'; got = ''; chars = $replacementText.Length; ran = $false; fixture_unchanged = $null; clipboard_unchanged = $null; pass = $false; note = '' }
    try {
        if (-not (Set-FrontControl $form $box)) { throw 'Could not bring fixture window to foreground.' }
        $clipboard = [UtSelectionWindow]::GetClipboardSequenceNumber()
        $answer = Replace-Selection $form.Handle $expectedText $replacementText $false $false
        [System.Windows.Forms.Application]::DoEvents()
        $row.ran = $true
        $row.got = if ($answer.allowed -and $answer.mutated_target) { 'replaced-first-only' } else { [string]$answer.error }
        $exactMatch = ($box.Text -ceq $expectedFullTextAfter)
        $row.fixture_unchanged = $exactMatch
        $row.clipboard_unchanged = ([UtSelectionWindow]::GetClipboardSequenceNumber() -eq $clipboard)
        $ok = [bool]($answer.allowed -and ($null -eq $answer.error) -and $answer.mutated_target -and (-not $answer.clipboard_touched) -and $exactMatch)
        if (-not $exactMatch) { $row.note = "Text mismatch after replace: got '$($box.Text)'" }
        $row.pass = [bool]($ok -and $row.clipboard_unchanged)
    } catch {
        $row.note = $_.Exception.Message
    }
    $results.Add([pscustomobject]$row)
}

$forms = New-Object System.Collections.Generic.List[object]
try {
    # 1. One field with a known selection, read by the field's handle.
    $plain = New-Box ($before + $known + $after) $before.Length $known.Length
    $form = Show-Fixture @($plain); $forms.Add($form)
    Add-Case 'selection in a field' 'accepted' $plain.Handle @($plain) $known

    # 2. The same, found from the window. This is the path the button takes
    #    when the other window has lost focus.
    Add-Case 'selection found from its window' 'accepted' $form.Handle @($plain) $known

    # 3. A caret with nothing selected.
    $caret = New-Box ($before + $known) 3 0
    $form = Show-Fixture @($caret); $forms.Add($form)
    Add-Case 'caret only, by field' 'no-selection' $caret.Handle @($caret) ''
    Add-Case 'caret only, by window' 'no-selection' $form.Handle @($caret) ''

    # 4. Password fields with all their text selected.
    $system = New-Box $secret 0 $secret.Length
    $system.UseSystemPasswordChar = $true
    $form = Show-Fixture @($system); $forms.Add($form)
    $system.SelectAll()
    Add-Case 'password field, by field' 'password' $system.Handle @($system) ''
    Add-Case 'password field, by window' 'password' $form.Handle @($system) ''

    $masked = New-Box $secret 0 $secret.Length
    $masked.PasswordChar = [char]42
    $form = Show-Fixture @($masked); $forms.Add($form)
    $masked.SelectAll()
    Add-Case 'masked field, by field' 'password' $masked.Handle @($masked) ''

    # 5. A window with a password field and an ordinary selection. Only the
    #    ordinary field may be read.
    $beside = New-Box $secret 0 $secret.Length
    $beside.UseSystemPasswordChar = $true
    $ordinary = New-Box ($before + $known + $after) $before.Length $known.Length
    $idle = New-Box 'No selection here.' 0 0
    $form = Show-Fixture @($beside, $ordinary, $idle); $forms.Add($form)
    $beside.SelectAll()
    Add-Case 'ordinary selection beside a password field' 'accepted' $form.Handle @($beside, $ordinary, $idle) $known

    # 6. Two ordinary fields with a selection each. Neither is taken.
    $first = New-Box ($before + $known) $before.Length $known.Length
    $second = New-Box ($known + $after) 0 $known.Length
    $form = Show-Fixture @($first, $second); $forms.Add($form)
    Add-Case 'two fields with a selection' 'several-controls' $form.Handle @($first, $second) ''

    # 7. The length limit. At the limit is accepted, one more is refused.
    $longest = 'a' * $limit
    $full = New-Box $longest 0 $limit
    $form = Show-Fixture @($full); $forms.Add($form)
    Add-Case 'selection at the length limit' 'accepted' $full.Handle @($full) $longest
    $over = New-Box ('a' * ($limit + 1)) 0 ($limit + 1)
    $form = Show-Fixture @($over); $forms.Add($form)
    Add-Case 'selection over the length limit' 'too-long' $over.Handle @($over) ''

    # 8. A window that has no text field.
    $button = New-Object System.Windows.Forms.Button
    $button.Text = 'No text here'
    $form = Show-Fixture @($button); $forms.Add($form)
    Add-Case 'window without a text field' 'no-text-support' $form.Handle @() ''

    # 9. Edit controls of the oldest kind, created without visual styles.
    #    They offer no text interface, so the app must refuse them and ask
    #    for a paste. The password variant is refused as a password first.
    $form = Show-Fixture @(); $forms.Add($form)
    $whole = $before + $known + $after
    $native = [UtSelectionWindow]::Edit($form.Handle, $whole, $before.Length, $before.Length + $known.Length, $false, 10)
    [System.Windows.Forms.Application]::DoEvents()
    Add-Case 'old edit control without a text interface, by field' 'no-text-support' $native @($native) ''
    Add-Case 'old edit control without a text interface, by window' 'no-text-support' $form.Handle @($native) ''
    $form = Show-Fixture @(); $forms.Add($form)
    $nativeSecret = [UtSelectionWindow]::Edit($form.Handle, $secret, 0, $secret.Length, $true, 10)
    [System.Windows.Forms.Application]::DoEvents()
    Add-Case 'old password control, by field' 'password' $nativeSecret @($nativeSecret) ''
    Add-Case 'old password control, by window' 'no-text-support' $form.Handle @($nativeSecret) ''

    # 10. A window that closed before the read.
    $gone = New-Box $known 0 $known.Length
    $form = Show-Fixture @($gone)
    $closed = $form.Handle
    $form.Close(); $form.Dispose()
    [System.Windows.Forms.Application]::DoEvents()
    if ([UtSelectionWindow]::IsWindow($closed)) { throw 'The fixture window did not close.' }
    Add-Case 'closed window' 'window-gone' $closed @() ''

    # 11. A value that was never a window handle.
    Add-Case 'handle that is not a window' 'window-gone' ([IntPtr]1) @() ''

    # 12. Focus-guarded insert verification refuses without writing or touching clipboard.
    Add-VerifyCase 'guarded insert refuses background window focus change' 'focus-changed' $plain.Handle @($plain) $known
    Add-VerifyCase 'guarded insert refuses password field' 'password-field' $system.Handle @($system) $secret
    Add-VerifyCase 'guarded insert refuses closed window' 'window-gone' $closed @() $known
    Add-VerifyCase 'guarded insert refuses locked project' 'project-locked' $plain.Handle @($plain) $known $true $false
    Add-VerifyCase 'guarded insert refuses cancelled token' 'cancelled' $plain.Handle @($plain) $known $false $true

    # 13. Live WinForms TextBox --replace-selection-from tests (24..29):
    #     duplicate occurrence fixture proves ONLY the first selected occurrence is replaced
    #     while the identical second occurrence and clipboard stay untouched.
    $dupPrefix = 'Alpha '
    $dupMid = ' middle '
    $dupSuffix = ' omega'
    $dupReplacement = 'Der Zug nach Berlin.'
    $dupText = $dupPrefix + $known + $dupMid + $known + $dupSuffix
    $dupExpectedAfter = $dupPrefix + $dupReplacement + $dupMid + $known + $dupSuffix
    $dupBox = New-Box $dupText $dupPrefix.Length $known.Length
    $dupBox.HideSelection = $false
    $dupForm = Show-Fixture @($dupBox); $forms.Add($dupForm)

    Add-ReplaceRefusalCase 'replace-selection refuses background focus change' 'focus-changed' $dupForm.Handle @($dupBox) $known $dupReplacement
    Add-ReplaceRefusalCase 'replace-selection refuses password field' 'password-field' $system.Handle @($system) $secret $dupReplacement

    if (-not (Set-FrontControl $dupForm $dupBox)) { throw 'Could not focus duplicate-occurrence fixture for live replace tests.' }
    $dupBox.Select($dupPrefix.Length, $known.Length)
    [System.Windows.Forms.Application]::DoEvents()

    Add-ReplaceRefusalCase 'replace-selection refuses wrong expected selection' 'selection-changed' $dupForm.Handle @($dupBox) 'Mismatch text' $dupReplacement
    Add-ReplaceRefusalCase 'replace-selection refuses locked project' 'project-locked' $dupForm.Handle @($dupBox) $known $dupReplacement $true $false
    Add-ReplaceSuccessCase 'replace-selection replaces only first selected occurrence' $dupForm $dupBox $known $dupReplacement $dupExpectedAfter
    Add-ReplaceRefusalCase 'replace-selection refuses stale re-run after replacement' 'selection-changed' $dupForm.Handle @($dupBox) $known $dupReplacement
} finally {
    foreach ($form in $forms) { if (-not $form.IsDisposed) { $form.Close(); $form.Dispose() } }
}

$json = $results | ConvertTo-Json -Depth 4
if ($Out) { Set-Content -LiteralPath $Out -Value $json -Encoding utf8 }
$results | Format-Table case, expected, got, chars, ran, fixture_unchanged, clipboard_unchanged, pass, note -AutoSize -Wrap | Out-String | Write-Host
$failed = @($results | Where-Object { -not $_.pass })
if ($failed.Count) { Write-Error "$($failed.Count) of $($results.Count) selection cases failed."; exit 1 }
Write-Host "All $($results.Count) selection cases passed. Nothing was written to the fixture."
