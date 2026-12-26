# Install an official Universal Translator Windows release for the current user.
# Start with a trusted copy of this script and the release's SHA256SUMS.txt.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Archive,
    [Parameter(Mandatory)][string] $Checksums,
    [string] $IndexDir, [string] $HyDir, [string] $LlamaServer,
    [string] $VoiceModels, [string] $VoicePython,
    [string] $ChatBackend, [string] $Backend,
    [string] $TestRoot
)
$ErrorActionPreference = 'Stop'
$Archive = (Resolve-Path -LiteralPath $Archive).Path
$name = [IO.Path]::GetFileName($Archive)
if ($name -cnotmatch '^universal-translator-(v\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?)-windows-x86_64\.zip$') {
    throw 'Choose the original Windows x86_64 release archive.'
}
$tag = $Matches[1]
if ($tag.EndsWith('.')) { throw 'Invalid version.' }
$lines = @(Get-Content -LiteralPath $Checksums | Where-Object {
    $_ -cmatch ('^[a-fA-F0-9]{64} [ *]' + [regex]::Escape($name) + '$')
})
if ($lines.Count -ne 1) { throw 'Expected one matching release checksum.' }
$expected = $lines[0].Substring(0,64)
$homeDir = $env:LOCALAPPDATA
$programs = [Environment]::GetFolderPath('Programs')
if ($TestRoot) {
    $homeDir = [IO.Path]::GetFullPath($TestRoot)
    $programs = Join-Path $homeDir 'Shortcuts'
}
$base = Join-Path $homeDir 'Programs\Universal Translator'
$dest = Join-Path $base $tag
$link = Join-Path $programs 'Universal Translator.lnk'
$items = @('--installed')
foreach ($entry in @(
    @{Key='index'; Value=$IndexDir}, @{Key='hy'; Value=$HyDir},
    @{Key='server'; Value=$LlamaServer}, @{Key='speech'; Value=$VoiceModels},
    @{Key='python'; Value=$VoicePython}
)) {
    if (!$entry.Value) { continue }
    $path = Get-Item -LiteralPath $entry.Value
    $file = $entry.Key -in 'server','python'
    if ($path.FullName.Length -le 3 -or $path.FullName -notmatch '^[a-z]:\\' -or $path.PSIsContainer -eq $file -or
        ($file -and $path.Extension -ne '.exe') -or $path.FullName -match '["%\r\n]') {
        throw "Choose a local model folder or trusted executable for $($entry.Key)."
    }
    $items += ('"{0}={1}"' -f $entry.Key, $path.FullName.TrimEnd('\'))
}
if ($ChatBackend) {
    if ($ChatBackend -cnotmatch '^ollama:[A-Za-z0-9_.:/-]+$') { throw 'Choose an installed Ollama chat model.' }
    $items += "chat=$ChatBackend"
}
if ($Backend) {
    if ($Backend -cnotmatch '^(?:fake|index:q[46]|hy-mt3:7b|(?:pack|ollama):[A-Za-z0-9_.:/-]+)$') {
        throw 'Choose an installed translation model.'
    }
    $items += '--backend', $Backend
}
$shell = New-Object -ComObject WScript.Shell
if (Test-Path -LiteralPath $link) {
    $previous = $shell.CreateShortcut($link).TargetPath
    if ($previous -notmatch ('^' + [regex]::Escape($base) + '\\v[0-9][A-Za-z0-9.-]*\\bin\\ut-desktop\.exe$')) {
        throw 'An unrelated shortcut already exists. It was left unchanged.'
    }
}
$staging = $null
try {
    # Hold a read lock through extraction. Never merge an archive into another installation.
    $lock = [IO.File]::Open($Archive, 'Open', 'Read', 'Read')
    try {
        $actual = (Get-FileHash -InputStream $lock -Algorithm SHA256).Hash
        if ($actual -ne $expected) { throw 'The release SHA-256 does not match.' }
        $staging = Join-Path $base ([guid]::NewGuid().ToString())
        $null = [IO.Directory]::CreateDirectory($staging)
        $null = [IO.Directory]::CreateDirectory($programs)
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory($Archive, $staging)
    } finally { $lock.Dispose() }
    $source = Join-Path $staging ([IO.Path]::GetFileNameWithoutExtension($name))
    foreach ($path in 'bin\ut-desktop.exe','bin\translator.exe','scripts\local_voice.py') {
        if (!(Test-Path -LiteralPath (Join-Path $source $path) -PathType Leaf)) { throw "Missing $path in release archive." }
    }
    if (Test-Path -LiteralPath $dest) {
        # Re-running the installer can change launch options, never the installed bytes.
        $expectedFiles = @(Get-ChildItem -LiteralPath $source -Recurse -File -Force)
        if ((Get-Item -LiteralPath $dest -Force).Attributes -band [IO.FileAttributes]::ReparsePoint -or
            @(Get-ChildItem -LiteralPath $dest -Force -Recurse -File).Count -ne $expectedFiles.Count) {
            throw 'This version already exists with different contents. No files replaced.'
        }
        foreach ($file in $expectedFiles) {
            $installed = Join-Path $dest ($file.FullName.Substring($source.Length + 1))
            if ((Get-FileHash -LiteralPath $installed).Hash -ne (Get-FileHash -LiteralPath $file.FullName).Hash) {
                throw 'This version has been modified. No files replaced.'
            }
        }
    } else {
        [IO.Directory]::Move($source, $dest)
    }
    $exe = Join-Path $dest 'bin\ut-desktop.exe'
    $newLink = Join-Path $staging 'Universal Translator.lnk'
    $shortcut = $shell.CreateShortcut($newLink)
    $shortcut.TargetPath = $exe
    $shortcut.WorkingDirectory = $dest
    $shortcut.Arguments = $items -join ' '
    $shortcut.Description = "Universal Translator $tag"
    $shortcut.Save()
    $check = $shell.CreateShortcut($newLink)
    if ($check.TargetPath -ne $exe -or $check.Arguments -cne ($items -join ' ')) { throw 'Could not verify shortcut.' }
    Copy-Item -LiteralPath $newLink -Destination $link -Force
} finally {
    if ($staging -and (Test-Path -LiteralPath $staging)) {
        $resolved = (Resolve-Path -LiteralPath $staging).Path
        if ($resolved -eq $staging -and [IO.Path]::GetDirectoryName($resolved) -eq $base) {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
[pscustomobject]@{ Version=$tag; Shortcut=$link; Desktop=$exe; SHA256=$actual.ToLowerInvariant() }
