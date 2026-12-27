[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Tag,
    [string] $ReleaseDir = 'target\release',
    [string] $Destination = 'dist'
)
$PSNativeCommandUseErrorActionPreference = $true
$ErrorActionPreference = 'Stop'
if ($Tag -cnotmatch '^v[0-9][0-9A-Za-z._-]{0,95}$') {throw 'Use a version tag starting with v and a digit.'}
$stage = Join-Path $Destination "universal-translator-$Tag-windows-x86_64"
if (!(Test-Path -LiteralPath "$ReleaseDir\ut_ffi.dll")) {throw 'Build ut-ffi before packaging.'}
if (Test-Path -LiteralPath $stage) {throw "Choose an empty staging directory. $stage already exists."}
New-Item -ItemType Directory -Force -Path $Destination, "$stage\bin", "$stage\lib", "$stage\include", "$stage\completions" | Out-Null

Copy-Item "$ReleaseDir\translator.exe" "$stage\bin\translator.exe"
Copy-Item "$ReleaseDir\ut-desktop.exe" "$stage\bin\ut-desktop.exe"

# Smoke-test built binary before packaging
& "$stage\bin\translator.exe" --version
$doc = & "$stage\bin\translator.exe" doctor --json | Out-String
if ($doc -notmatch '"network_egress":\s*"denied"') { throw "Doctor check did not report network_egress=denied" }
& "$stage\bin\translator.exe" completions bash | Set-Content -Encoding utf8 "$stage\completions\translator.bash"
& "$stage\bin\translator.exe" completions zsh | Set-Content -Encoding utf8 "$stage\completions\_translator"
& "$stage\bin\translator.exe" completions fish | Set-Content -Encoding utf8 "$stage\completions\translator.fish"
& "$stage\bin\translator.exe" completions powershell | Set-Content -Encoding utf8 "$stage\completions\_translator.ps1"

foreach ($f in @("$ReleaseDir\ut_ffi.dll", "$ReleaseDir\ut_ffi.dll.lib", "$ReleaseDir\ut_ffi.lib")) {
  if (Test-Path $f) { Copy-Item $f "$stage\lib\" }
}
Copy-Item "crates\ut-ffi\include\universal_translator.h" "$stage\include\"
Copy-Item -Recurse "schemas" "$stage\schemas"
Copy-Item -Recurse "bindings" "$stage\bindings"
Copy-Item -Recurse "skills" "$stage\skills"
Copy-Item "README.md", "LICENSE", "ROADMAP.md", "VISION.md" "$stage\"
Copy-Item "apps/desktop/vendor/zbus/LICENSE" "$stage\LICENSE-zbus"
Copy-Item -Recurse "docs" "$stage\docs"
Copy-Item -Recurse "scripts" "$stage\scripts"

# Include the source excerpts linked from the offline documentation.
foreach ($ref in (Get-Content -LiteralPath 'scripts/release-references.txt')) {
    if (!$ref) {continue}
    if ($ref -cnotmatch '^(crates|apps)/[a-z0-9_/-]+\.(h|rs|slint|plist)$') {throw "Unexpected reference $ref"}
    $dest = Join-Path $stage $ref
    $null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dest)
    Copy-Item -LiteralPath $ref -Destination $dest
}
Compress-Archive -LiteralPath $stage -DestinationPath "$stage.zip"
Get-Item -LiteralPath "$stage.zip" | Format-List Name, Length
