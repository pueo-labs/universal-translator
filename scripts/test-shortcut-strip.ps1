<#
.SYNOPSIS
Check the selection shortcut from the outside: press Ctrl+Alt+T over a window
with selected text and confirm what the small translation window showed.

.DESCRIPTION
Starts the desktop app with the demo backend and a diagnostic file
(--strip-log). Opens small windows of its own with known text, brings one to
the front and sends Ctrl+Alt+T. The app writes one line per change of the
strip to the diagnostic file: a count and a SHA-256 digest of the translation,
or the reason there is none. It never writes the text.

Unlike test-selection.ps1 this script sends keys and takes the keyboard focus
for a few seconds. Do not type while it runs. It sends Ctrl+Alt+T and Esc only
while one of its own windows or the strip is in front, and stops otherwise.
It uses a database and settings of its own in a temporary folder.

The clipboard is not read. Its change counter is compared to confirm that the
app did not write to it. With -Copy the script also presses the strip's Copy
button. That replaces whatever is on your clipboard with the test sentence.

Run it in an interactive Windows session with PowerShell 7. See
docs/shortcut-strip.md.
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Out,
    [switch]$Copy,
    [string]$KeepLog
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'Run this script with PowerShell 7 (pwsh).' }
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class UtStripWindow {
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint process);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int index);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();

    // Ask for the front. Windows refuses a background program, so join the
    // input of the thread that is in front for the length of the request.
    // No key is sent.
    public static void Front(IntPtr h) {
        uint process;
        uint other = GetWindowThreadProcessId(GetForegroundWindow(), out process);
        uint me = GetCurrentThreadId();
        bool joined = other != 0 && other != me && AttachThreadInput(me, other, true);
        BringWindowToTop(h);
        SetForegroundWindow(h);
        if (joined) AttachThreadInput(me, other, false);
    }

    // Press the keys in order and let them go in reverse order.
    public static void Press(params byte[] keys) {
        foreach (byte key in keys) keybd_event(key, 0, 0, UIntPtr.Zero);
        for (int i = keys.Length - 1; i >= 0; i--) keybd_event(keys[i], 0, 2, UIntPtr.Zero);
    }

    // The visible top-level window with this title that belongs to the process.
    public static IntPtr Find(string title, uint process) {
        IntPtr h = IntPtr.Zero;
        while ((h = FindWindowExW(IntPtr.Zero, h, null, title)) != IntPtr.Zero) {
            uint owner;
            GetWindowThreadProcessId(h, out owner);
            if (owner == process && IsWindowVisible(h)) return h;
        }
        return IntPtr.Zero;
    }
}
'@

$exePath = (Resolve-Path -LiteralPath $Exe).Path
$known = 'The train leaves at 09:30 from platform 4. Please bring the tickets and a jacket.'
$before = 'Not selected. '
$after = ' Also not selected.'
$secret = 'fixture-only-not-a-real-password'
# The demo backend marks the text with the target language and changes nothing else.
$expected = '[de] ' + $known
$stripTitle = 'Universal Translator selection'
$VK_CONTROL = 0x11; $VK_MENU = 0x12; $VK_T = 0x54; $VK_ESCAPE = 0x1B

function Get-Digest([string]$text) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        return -join ($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($text)) | ForEach-Object { $_.ToString('x2') })
    } finally { $sha.Dispose() }
}

function Wait-Until([scriptblock]$test, [double]$seconds) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.Elapsed.TotalSeconds -lt $seconds) {
        # The fixture answers the app's questions on this thread.
        [System.Windows.Forms.Application]::DoEvents()
        $value = & $test
        if ($value) { return $value }
        Start-Sleep -Milliseconds 25
    }
    return $null
}

function Read-Log([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return @() }
    $lines = @()
    try {
        $stream = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
        try { $lines = (New-Object IO.StreamReader($stream, [Text.Encoding]::UTF8)).ReadToEnd() -split "`n" }
        finally { $stream.Dispose() }
    } catch { return @() }
    return @($lines | Where-Object { $_.Trim() } | ForEach-Object { try { $_ | ConvertFrom-Json } catch { } })
}

# The first line of the diagnostic file with this event at or after `from`.
function Wait-Line([string]$path, [string]$kind, [int]$from, [double]$seconds = 60) {
    return Wait-Until {
        $all = Read-Log $path
        for ($i = $from; $i -lt $all.Count; $i++) { if ($all[$i].event -eq $kind) { return $all[$i] } }
    } $seconds
}

# The demo backend is named on purpose. The app never chooses it by itself.
function Start-App([string]$log, [string[]]$more = @(), [string]$backend = 'fake') {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exePath
    $info.Arguments = (@('--backend', "`"$backend`"", '--from', 'auto', '--to', 'de', '--theme', 'dark', '--strip-log', "`"$log`"") + $more) -join ' '
    $info.UseShellExecute = $false
    $info.EnvironmentVariables['UT_DB_PATH'] = (Join-Path $work 'test.db')
    return [System.Diagnostics.Process]::Start($info)
}

function Stop-App($process) {
    if ($process -and -not $process.HasExited) { $process.Kill(); $process.WaitForExit(5000) | Out-Null }
    if ($process) { $process.Dispose() }
}

function New-Fixture([string]$text, [int]$start, [int]$length, [bool]$password) {
    $box = New-Object System.Windows.Forms.TextBox
    $box.Width = 560
    $box.HideSelection = $false
    $box.Text = $text
    $box.UseSystemPasswordChar = $password
    $form = New-Object System.Windows.Forms.Form
    $form.Text = 'Shortcut test fixture'
    $form.ShowInTaskbar = $false
    $form.StartPosition = 'Manual'
    $form.Location = New-Object System.Drawing.Point(40, 40)
    $form.ClientSize = New-Object System.Drawing.Size(580, 44)
    $box.Location = New-Object System.Drawing.Point(10, 10)
    $form.Controls.Add($box)
    $form.Show()
    $box.Select($start, $length)
    [System.Windows.Forms.Application]::DoEvents()
    return [pscustomobject]@{ Form = $form; Box = $box; Initial = ('{0}|{1}|{2}' -f $box.Text, $box.SelectionStart, $box.SelectionLength) }
}

$disturbed = 'Something else used the keyboard or mouse during the run. Run it again and leave the computer alone until it ends.'

# Bring a fixture to the front with the keyboard in its text field.
function Set-Front($fixture) {
    $handle = $fixture.Form.Handle
    foreach ($attempt in 1..4) {
        $fixture.Form.Activate()
        [UtStripWindow]::Front($handle)
        $fixture.Box.Focus() | Out-Null
        if (Wait-Until { [UtStripWindow]::GetForegroundWindow() -eq $handle } 1) { return $true }
    }
    return $false
}

function Get-State($fixture) {
    return '{0}|{1}|{2}' -f $fixture.Box.Text, $fixture.Box.SelectionStart, $fixture.Box.SelectionLength
}

# Send the shortcut, but only to our own fixture.
function Send-Shortcut($fixture) {
    if ($fixture.Form.IsDisposed) { throw "A fixture window was closed from outside. $disturbed" }
    if (-not (Set-Front $fixture)) { throw 'The fixture window could not be brought to the front, so no keys were sent.' }
    if ([UtStripWindow]::GetForegroundWindow() -ne $fixture.Form.Handle) { throw 'Another window came to the front, so no keys were sent.' }
    if (-not $fixture.Box.Focused) { throw 'The fixture field does not have the keyboard, so no keys were sent.' }
    if ((Get-State $fixture) -cne $fixture.Initial) { throw "The fixture text or selection changed before the keys were sent. $disturbed" }
    [UtStripWindow]::Press([byte]$VK_CONTROL, [byte]$VK_MENU, [byte]$VK_T)
}

function Get-Strip($process) {
    if ($process.HasExited) { throw "The app has exited. $disturbed" }
    return [UtStripWindow]::Find($stripTitle, [uint32]$process.Id)
}

# Esc, sent only while the strip is in front. Otherwise its Close button is
# pressed through the accessibility interface so the next case can run.
function Close-Strip($process, [string]$log) {
    $from = (Read-Log $log).Count
    $strip = Get-Strip $process
    if ($strip -eq [IntPtr]::Zero) { return 'The strip was not on screen.' }
    $front = Wait-Until { [UtStripWindow]::GetForegroundWindow() -eq $strip } 3
    if ($front) { [UtStripWindow]::Press([byte]$VK_ESCAPE) } else { Invoke-Button $strip 'Close' }
    $closed = Wait-Line $log 'closed' $from 10
    $gone = Wait-Until { (Get-Strip $process) -eq [IntPtr]::Zero } 5
    if (-not $front) { return 'The strip was not in front, so Esc was not sent. It was closed with its Close button.' }
    if (-not $closed) { return 'Esc did not close the strip.' }
    if (-not $gone) { return 'The strip stayed on screen after Esc.' }
    return ''
}

function Find-Named([IntPtr]$window, [string]$name) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::NameProperty, $name)
    return $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Invoke-Button([IntPtr]$window, [string]$name) {
    $button = Wait-Until { Find-Named $window $name } 10
    if (-not $button) { throw "No control named '$name' was found." }
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}

function Get-Value([IntPtr]$window, [string]$name) {
    $element = Wait-Until { Find-Named $window $name } 10
    if (-not $element) { return $null }
    return $element.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
}

function Verify-Insert([IntPtr]$handle, [string]$expectedText) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exePath
    $info.ArgumentList.Add('--verify-insert-from')
    $info.ArgumentList.Add($handle.ToInt64().ToString())
    $info.ArgumentList.Add('--expected-text')
    $info.ArgumentList.Add($expectedText)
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
function Add-Result([string]$name, [string]$expect, [string]$got, [bool]$pass, [string]$note = '') {
    $results.Add([pscustomobject][ordered]@{ case = $name; expected = $expect; got = $got; pass = $pass; note = $note })
}

# Run one case. A case that throws is recorded as failed and the rest go on.
function Invoke-Case([string]$name, [string]$expect, [scriptblock]$body) {
    try {
        $answer = & $body
        Add-Result $name $expect ([string]$answer.got) ([bool]$answer.pass) ([string]$answer.note)
    } catch {
        Add-Result $name $expect 'did not run' $false $_.Exception.Message
    }
}

$work = Join-Path ([IO.Path]::GetTempPath()) ('ut-strip-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$log = Join-Path $work 'strip.jsonl'
$app = $null
$fixtures = New-Object System.Collections.Generic.List[object]
try {
    $app = Start-App $log
    $state = Wait-Line $log 'shortcut' 0 60
    if (-not $state) { throw 'The app did not report the state of the shortcut within 60 seconds.' }
    Add-Result 'the shortcut is registered at start' 'on' $state.state ($state.state -eq 'on') $(
        if ($state.state -eq 'taken') { 'Another program holds Ctrl+Alt+T. Close it and run again.' } else { '' })
    if ($state.state -ne 'on') { throw 'The shortcut is not registered, so the other cases cannot run.' }

    # Wait for the desktop main window's initial creation and activation to settle before focusing test fixtures.
    $null = Wait-Until {
        if ($app.HasExited) { return $true }
        $app.Refresh()
        $app.MainWindowHandle -ne [IntPtr]::Zero
    } 10
    Start-Sleep -Milliseconds 300

    $plain = New-Fixture ($before + $known + $after) $before.Length $known.Length $false
    $fixtures.Add($plain)

    # 1. A selection is read, translated and shown. Nothing else changes.
    Invoke-Case 'selection is translated and shown' 'shown' {
        $untouched = Get-State $plain
        $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
        $from = (Read-Log $log).Count
        Send-Shortcut $plain
        $shown = Wait-Line $log 'shown' $from
        if (-not $shown) {
            $last = (Read-Log $log | Select-Object -Last 1).event
            return @{ got = "no result (last event: $last)"; pass = $false }
        }
        $notes = @()
        if ($shown.chars -ne $expected.Length -or $shown.sha256 -ne (Get-Digest $expected)) { $notes += 'The count or the digest does not match the expected translation.' }
        if ($shown.heading -ne ('Demo ' + [char]0xB7 + ' English to German')) { $notes += "Heading was '$($shown.heading)'." }
        if (-not $shown.visible) { $notes += 'The app says the strip is not visible.' }
        if ((Get-State $plain) -cne $untouched) { $notes += 'The fixture text or selection changed.' }
        if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { $notes += 'The clipboard changed.' }
        return @{ got = 'shown'; pass = ($notes.Count -eq 0); note = ($notes -join ' ') }
    }

    # 2. The strip is a top-most window at the bottom centre of the primary
    #    screen and has the keyboard.
    Invoke-Case 'strip is on top, bottom centre, in front' 'placed' {
        $strip = Wait-Until { $h = Get-Strip $app; if ($h -ne [IntPtr]::Zero) { $h } } 5
        if (-not $strip) { return @{ got = 'no strip window'; pass = $false } }
        $rect = New-Object UtStripWindow+Rect
        [UtStripWindow]::GetWindowRect($strip, [ref]$rect) | Out-Null
        $screenWidth = [UtStripWindow]::GetSystemMetrics(0)
        $screenHeight = [UtStripWindow]::GetSystemMetrics(1)
        $notes = @()
        $topmost = ([UtStripWindow]::GetWindowLongPtr($strip, -20).ToInt64() -band 0x8) -ne 0
        if (-not $topmost) { $notes += 'The strip is not a top-most window.' }
        $centre = ($rect.Left + $rect.Right) / 2
        if ([Math]::Abs($centre - $screenWidth / 2) -gt 8) { $notes += "The strip is not centred: its centre is at $centre of $screenWidth." }
        if ($rect.Bottom -gt $screenHeight -or $rect.Top -lt $screenHeight / 2) { $notes += "The strip is not in the lower half: top $($rect.Top), bottom $($rect.Bottom) of $screenHeight." }
        if (-not (Wait-Until { [UtStripWindow]::GetForegroundWindow() -eq $strip } 3)) { $notes += 'The strip is not the window in front.' }
        $size = '{0}x{1} at {2},{3} on {4}x{5}' -f ($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top), $rect.Left, $rect.Top, $screenWidth, $screenHeight
        return @{ got = $(if ($notes.Count) { 'misplaced' } else { 'placed' }); pass = ($notes.Count -eq 0); note = (@($size) + $notes) -join ' ' }
    }

    # 3. Esc closes it.
    Invoke-Case 'Esc closes the strip' 'closed' {
        $note = Close-Strip $app $log
        return @{ got = $(if ($note) { 'not closed by Esc' } else { 'closed' }); pass = (-not $note); note = $note }
    }

    # 4. A second press shows a second result.
    Invoke-Case 'a second press works after closing' 'shown' {
        $from = (Read-Log $log).Count
        Send-Shortcut $plain
        $shown = Wait-Line $log 'shown' $from
        $note = Close-Strip $app $log
        return @{ got = $(if ($shown) { 'shown' } else { 'no result' }); pass = [bool]($shown -and -not $note); note = $note }
    }

    # 5. Refusals show the reader's sentence and no translation.
    function Test-Refusal([string]$name, [string]$code, $fixture) {
        Invoke-Case $name $code {
            $untouched = Get-State $fixture
            $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
            $from = (Read-Log $log).Count
            Send-Shortcut $fixture
            $refusal = Wait-Line $log 'refusal' $from 30
            if (-not $refusal) { return @{ got = 'no refusal'; pass = $false } }
            $view = Wait-Line $log 'refused' $from 5
            $notes = @()
            if (-not $view -or -not $view.notice -or $view.chars -ne 0 -or $view.sha256) { $notes += 'The strip did not show a reason without a translation.' }
            if ($view -and $view.can_open) { $notes += 'Open in app was offered.' }
            if ((Get-State $fixture) -cne $untouched) { $notes += 'The fixture text or selection changed.' }
            if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { $notes += 'The clipboard changed.' }
            $close = Close-Strip $app $log
            if ($close) { $notes += $close }
            return @{ got = $refusal.refusal; pass = ($refusal.refusal -eq $code -and $notes.Count -eq 0); note = ($notes -join ' ') }
        }
    }
    $caret = New-Fixture ($before + $known) 3 0 $false
    $fixtures.Add($caret)
    Test-Refusal 'nothing selected' 'no-selection' $caret
    $hidden = New-Fixture $secret 0 $secret.Length $true
    $fixtures.Add($hidden)
    $hidden.Box.SelectAll()
    Test-Refusal 'password field with all text selected' 'password' $hidden

    # 6. Text whose language cannot be told is not translated.
    $digit = New-Fixture ($before + '4' + $after) $before.Length 1 $false
    $fixtures.Add($digit)
    Invoke-Case 'selection too short to tell the language' 'failed' {
        $from = (Read-Log $log).Count
        Send-Shortcut $digit
        $failed = Wait-Line $log 'failed' $from 30
        $close = Close-Strip $app $log
        if (-not $failed) { return @{ got = 'no answer'; pass = $false; note = $close } }
        $ok = $failed.chars -eq 0 -and $failed.notice -like 'The language of the selection could not be identified*' -and -not $close
        return @{ got = 'failed'; pass = [bool]$ok; note = $close }
    }

    # 7. Open in app puts the selection and the result into the main window.
    Invoke-Case 'Open in app fills the Translate view' 'opened' {
        $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
        $from = (Read-Log $log).Count
        Send-Shortcut $plain
        if (-not (Wait-Line $log 'shown' $from)) { return @{ got = 'no result'; pass = $false } }
        $strip = Get-Strip $app
        Invoke-Button $strip 'Open in app'
        if (-not (Wait-Line $log 'opened' $from 10)) { return @{ got = 'not opened'; pass = $false } }
        $notes = @()
        $main = Wait-Until { $h = [UtStripWindow]::Find('Universal Translator', [uint32]$app.Id); if ($h -ne [IntPtr]::Zero) { $h } } 10
        if (-not $main) { return @{ got = 'no main window'; pass = $false } }
        if ((Get-Strip $app) -ne [IntPtr]::Zero) { $notes += 'The strip stayed on screen.' }
        if (-not (Wait-Until { [UtStripWindow]::GetForegroundWindow() -eq $main } 3)) { $notes += 'The main window is not in front.' }
        $source = Get-Value $main 'Original text'
        $target = Get-Value $main 'Translation'
        if ($source -cne $known) { $notes += 'The source field does not hold the selection.' }
        if ($target -cne $expected) { $notes += 'The result field does not hold the translation.' }
        if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { $notes += 'The clipboard changed.' }
        return @{ got = 'opened'; pass = ($notes.Count -eq 0); note = ($notes -join ' ') }
    }

    # 8. Copy writes the translation to the clipboard. Only with -Copy.
    if ($Copy) {
        Invoke-Case 'Copy writes the translation to the clipboard' 'copied' {
            $from = (Read-Log $log).Count
            Send-Shortcut $plain
            if (-not (Wait-Line $log 'shown' $from)) { return @{ got = 'no result'; pass = $false } }
            $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
            Start-Sleep -Milliseconds 300
            if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { return @{ got = 'clipboard changed before Copy'; pass = $false } }
            Invoke-Button (Get-Strip $app) 'Copy'
            $copied = Wait-Line $log 'copied' $from 10
            $changed = Wait-Until { [UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard } 5
            # This is the text the strip has just put there, not the user's.
            $text = if ($changed) { [System.Windows.Forms.Clipboard]::GetText() } else { '' }
            $close = Close-Strip $app $log
            $ok = $copied -and $changed -and $text -ceq $expected -and -not $close
            return @{ got = $(if ($changed) { 'copied' } else { 'clipboard unchanged' }); pass = [bool]$ok; note = $close }
        }
    }

    # 8b. Focus-guarded insert verification aborts on focus change or stale selection,
    #     and passes preflight only when foreground window and selection text match.
    Invoke-Case 'guarded insert refuses while strip holds focus' 'focus-changed' {
        $untouched = Get-State $plain
        $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
        $from = (Read-Log $log).Count
        Send-Shortcut $plain
        if (-not (Wait-Line $log 'shown' $from)) { return @{ got = 'no result'; pass = $false } }
        $strip = Get-Strip $app
        $front = Wait-Until { [UtStripWindow]::GetForegroundWindow() -eq $strip } 3
        $guard = Verify-Insert $plain.Form.Handle $known
        $close = Close-Strip $app $log
        $notes = @()
        if (-not $front) { $notes += 'The strip did not hold foreground focus.' }
        if ($guard.allowed -or $guard.mutated_target -or $guard.clipboard_touched) { $notes += 'Guarded insert unexpectedly allowed or mutated state.' }
        if ((Get-State $plain) -cne $untouched) { $notes += 'The fixture text or selection changed.' }
        if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { $notes += 'The clipboard changed.' }
        if ($close) { $notes += $close }
        return @{ got = [string]$guard.error; pass = ($guard.error -eq 'focus-changed' -and $notes.Count -eq 0); note = ($notes -join ' ') }
    }

    Invoke-Case 'guarded insert refuses stale write when selection changed' 'selection-changed' {
        if (-not (Set-Front $plain)) { throw 'The fixture window could not be brought to the front.' }
        $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
        $plain.Box.Select(0, 3)
        [System.Windows.Forms.Application]::DoEvents()
        try {
            if ([UtStripWindow]::GetForegroundWindow() -ne $plain.Form.Handle) { throw "Another window came to the front. $disturbed" }
            $guard = Verify-Insert $plain.Form.Handle $known
            $notes = @()
            if ($guard.allowed -or $guard.mutated_target -or $guard.clipboard_touched) { $notes += 'Guarded insert unexpectedly allowed or mutated state.' }
            if ($plain.Box.Text -cne ($before + $known + $after)) { $notes += 'The fixture text changed.' }
            if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { $notes += 'The clipboard changed.' }
            return @{ got = [string]$guard.error; pass = ($guard.error -eq 'selection-changed' -and $notes.Count -eq 0); note = ($notes -join ' ') }
        } finally {
            $plain.Box.Select($before.Length, $known.Length)
            [System.Windows.Forms.Application]::DoEvents()
        }
    }

    Invoke-Case 'guarded insert preflight verifies exact foreground selection without mutating' 'allowed' {
        if (-not (Set-Front $plain)) { throw 'The fixture window could not be brought to the front.' }
        $untouched = Get-State $plain
        $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
        if ([UtStripWindow]::GetForegroundWindow() -ne $plain.Form.Handle) { throw "Another window came to the front. $disturbed" }
        $guard = Verify-Insert $plain.Form.Handle $known
        $notes = @()
        if (-not $guard.allowed -or $guard.mutated_target -or $guard.clipboard_touched) { $notes += 'Preflight verification failed or mutated state.' }
        if ((Get-State $plain) -cne $untouched) { $notes += 'The fixture text or selection changed.' }
        if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { $notes += 'The clipboard changed.' }
        return @{ got = $(if ($guard.allowed) { 'allowed' } else { [string]$guard.error }); pass = ($guard.allowed -and $notes.Count -eq 0); note = ($notes -join ' ') }
    }

    # 9. A second copy of the app finds the shortcut taken and says so.
    Invoke-Case 'a second app reports the shortcut as taken' 'taken' {
        $second = $null
        $other = Join-Path $work 'second.jsonl'
        try {
            $second = Start-App $other
            $answer = Wait-Line $other 'shortcut' 0 60
            return @{ got = [string]$answer.state; pass = ($answer.state -eq 'taken') }
        } finally { Stop-App $second }
    }
    Stop-App $app
    $app = $null

    # 10. With --no-shortcut the key does nothing.
    Invoke-Case '--no-shortcut leaves the key alone' 'off' {
        $quiet = $null
        $other = Join-Path $work 'off.jsonl'
        try {
            $quiet = Start-App $other @('--no-shortcut')
            $answer = Wait-Line $other 'shortcut' 0 60
            if ($answer.state -ne 'off') { return @{ got = [string]$answer.state; pass = $false } }
            Send-Shortcut $plain
            Wait-Until { $false } 2 | Out-Null
            $events = @(Read-Log $other)
            $strip = Get-Strip $quiet
            $ok = $events.Count -eq 1 -and $strip -eq [IntPtr]::Zero
            return @{ got = 'off'; pass = $ok; note = $(if ($ok) { '' } else { 'The app reacted to the key.' }) }
        } finally { Stop-App $quiet }
    }

    # 11. Without a translation model the text is read but not translated,
    #     and nothing is called a demo.
    Invoke-Case 'no model set up: a plain message, no translation' 'no-model' {
        $bare = $null
        $other = Join-Path $work 'bare.jsonl'
        try {
            $bare = Start-App $other @() ''
            $answer = Wait-Line $other 'shortcut' 0 60
            if ($answer.state -ne 'on') { return @{ got = [string]$answer.state; pass = $false } }
            $clipboard = [UtStripWindow]::GetClipboardSequenceNumber()
            Send-Shortcut $plain
            $view = Wait-Line $other 'no-model' 1 30
            if (-not $view) {
                $last = (Read-Log $other | Select-Object -Last 1).event
                return @{ got = "no message (last event: $last)"; pass = $false }
            }
            $notes = @()
            if ($view.chars -ne 0 -or $view.sha256) { $notes += 'A translation was shown.' }
            if ($view.notice -cne 'No translation model is set up yet. Open the app to set one up.') { $notes += "The message was '$($view.notice)'." }
            if (($view.heading + ' ' + $view.notice) -match '(?i)demo|sample') { $notes += "The strip said demo or sample: '$($view.heading)'." }
            if (@(Read-Log $other | Where-Object { $_.event -in 'translating', 'shown' }).Count) { $notes += 'A translation was started.' }
            if ([UtStripWindow]::GetClipboardSequenceNumber() -ne $clipboard) { $notes += 'The clipboard changed.' }
            $close = Close-Strip $bare $other
            if ($close) { $notes += $close }
            return @{ got = 'no-model'; pass = ($notes.Count -eq 0); note = ($notes -join ' ') }
        } finally { Stop-App $bare }
    }
} catch {
    Add-Result 'run' 'completed' 'stopped' $false $_.Exception.Message
} finally {
    Stop-App $app
    foreach ($fixture in $fixtures) { if (-not $fixture.Form.IsDisposed) { $fixture.Form.Close(); $fixture.Form.Dispose() } }
    if ($KeepLog) { Copy-Item -LiteralPath $log -Destination $KeepLog -Force -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

$json = $results | ConvertTo-Json -Depth 4
if ($Out) { Set-Content -LiteralPath $Out -Value $json -Encoding utf8 }
$results | Format-Table case, expected, got, pass, note -AutoSize -Wrap | Out-String | Write-Host
$failed = @($results | Where-Object { -not $_.pass })
if ($failed.Count) { Write-Error "$($failed.Count) of $($results.Count) shortcut cases failed."; exit 1 }
Write-Host "All $($results.Count) shortcut cases passed."
