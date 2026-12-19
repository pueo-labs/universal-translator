<#
.SYNOPSIS
Read the desktop app's Windows accessibility tree and walk it with the Tab key.

.DESCRIPTION
Opens each view at one or more display scales with a temporary profile. For each
view it checks that every button, text field, list choice and checkbox exposes a
name, lies inside the window and can be reached with Tab. Keys are posted to the
app's own window. Nothing is typed into other applications.

This reads what a screen reader would be given. It does not run a screen reader.
Run it in an interactive Windows session with Windows PowerShell 5.1.
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [double[]]$Scale = @(1.0, 1.5, 2.0),
    [string[]]$Tab = @('files', 'review', 'media', 'translate', 'jobs', 'models', 'discover', 'help', 'interpret'),
    [int]$Presses = 60,
    [string]$Out
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class UtWindow {
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
'@

$exePath = (Resolve-Path -LiteralPath $Exe).Path
# -File passes "a,b" as one value. Accept that form too.
$Tab = @($Tab | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
$auto = [System.Windows.Automation.AutomationElement]
$types = [System.Windows.Automation.ControlType]
$interactive = @($types::Button, $types::Edit, $types::ComboBox, $types::CheckBox, $types::Document, $types::Slider, $types::TabItem)
$profileRoot = Join-Path ([IO.Path]::GetTempPath()) ("ut-a11y-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $profileRoot | Out-Null
$results = @()
$failed = $false

function Wait-Window($process) {
    for ($i = 0; $i -lt 100; $i++) {
        $process.Refresh()
        if ($process.HasExited) { throw 'The app exited before its window opened.' }
        if ($process.MainWindowHandle -ne [IntPtr]::Zero) { return $process.MainWindowHandle }
        Start-Sleep -Milliseconds 100
    }
    throw 'The app window did not open within 10 seconds.'
}

try {
    foreach ($factor in $Scale) {
        foreach ($view in $Tab) {
            $env:SLINT_SCALE_FACTOR = $factor.ToString([cultureinfo]::InvariantCulture)
            $env:UT_DB_PATH = Join-Path $profileRoot 'jobs.utdb'
            $env:UT_MODEL_DIR = Join-Path $profileRoot 'models'
            $process = Start-Process -FilePath $exePath -ArgumentList '--tab', $view -PassThru
            try {
                $handle = Wait-Window $process
                Start-Sleep -Milliseconds 700
                $root = $auto::FromHandle($handle)
                $window = $root.Current.BoundingRectangle
                # The app builds its tree when first asked. Ask until it answers.
                $all = @()
                for ($try = 0; $try -lt 30 -and $all.Count -lt 4; $try++) {
                    Start-Sleep -Milliseconds 200
                    # The first handle can belong to a helper window. Read it again.
                    $process.Refresh()
                    $handle = $process.MainWindowHandle
                    $root = $auto::FromHandle($handle)
                    $window = $root.Current.BoundingRectangle
                    $all = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
                            [System.Windows.Automation.Condition]::TrueCondition))
                }
                $controls = @($all | Where-Object { $interactive -contains $_.Current.ControlType -and -not $_.Current.IsOffscreen })
                $unnamed = @($controls | Where-Object { [string]::IsNullOrWhiteSpace($_.Current.Name) } |
                    ForEach-Object { $_.Current.ControlType.ProgrammaticName })
                $outside = @($controls | Where-Object {
                        $r = $_.Current.BoundingRectangle
                        -not $r.IsEmpty -and ($r.Left -lt $window.Left - 1 -or $r.Top -lt $window.Top - 1 -or
                            $r.Right -gt $window.Right + 1 -or $r.Bottom -gt $window.Bottom + 1)
                    } | ForEach-Object { $_.Current.Name })
                $focusable = @($controls | Where-Object { $_.Current.IsKeyboardFocusable -and $_.Current.IsEnabled } |
                    ForEach-Object { $_.Current.Name } | Sort-Object -Unique)

                # Walk with Tab. Keys go to this window only.
                # Windows may refuse to raise a window for a background script.
                # Ask through the accessibility interface first.
                try { $root.SetFocus() } catch { }
                [UtWindow]::SetForegroundWindow($handle) | Out-Null
                Start-Sleep -Milliseconds 300
                $foreground = [UtWindow]::GetForegroundWindow() -eq $handle
                $visited = New-Object System.Collections.Generic.List[string]
                $escaped = 0
                if ($foreground) {
                    for ($i = 0; $i -lt $Presses; $i++) {
                        [UtWindow]::PostMessage($handle, 0x0100, [IntPtr]0x09, [IntPtr]0x000F0001) | Out-Null
                        [UtWindow]::PostMessage($handle, 0x0101, [IntPtr]0x09, [IntPtr]0xC00F0001) | Out-Null
                        Start-Sleep -Milliseconds 45
                        $focus = $auto::FocusedElement
                        if ($null -eq $focus -or $focus.Current.ProcessId -ne $process.Id) { $escaped++; continue }
                        $visited.Add($focus.Current.Name)
                    }
                }
                $reached = @($visited | Sort-Object -Unique)
                $unreached = @($focusable | Where-Object { $reached -notcontains $_ })
                $row = [ordered]@{
                    scale = $factor; view = $view; controls = $controls.Count
                    unnamed = $unnamed; outside_window = $outside
                    foreground = $foreground; focusable = $focusable.Count
                    reached_by_tab = $reached.Count; not_reached = $unreached; focus_left_app = $escaped
                }
                $results += [pscustomobject]$row
                if ($unnamed.Count -or $controls.Count -lt 3 -or ($foreground -and ($escaped -or $reached.Count -lt 3))) {
                    $failed = $true
                }
            } finally {
                if (-not $process.HasExited) { $process.Kill(); $process.WaitForExit(5000) | Out-Null }
            }
        }
    }
} finally {
    Remove-Item Env:SLINT_SCALE_FACTOR, Env:UT_DB_PATH, Env:UT_MODEL_DIR -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $profileRoot -Recurse -Force -ErrorAction SilentlyContinue
}

$json = $results | ConvertTo-Json -Depth 5
if ($Out) { Set-Content -LiteralPath $Out -Value $json -Encoding utf8 }
$results | Format-Table scale, view, controls, @{n = 'unnamed'; e = { $_.unnamed.Count } },
    @{n = 'outside'; e = { $_.outside_window.Count } }, focusable, reached_by_tab,
    @{n = 'not reached'; e = { $_.not_reached.Count } }, focus_left_app -AutoSize | Out-String | Write-Host
$skipped = @($results | Where-Object { -not $_.foreground }).Count
if ($skipped) { Write-Warning "Tab was not exercised in $skipped view(s): Windows kept another window in front." }
if ($failed) { Write-Error 'A view has an unnamed control, fewer than three controls or lost keyboard focus.'; exit 1 }
Write-Host 'Every listed control has a name. Where Tab ran, focus stayed inside the app.'
