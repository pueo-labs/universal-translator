# Verify a trusted local Windows release without changing the normal app profile.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Archive,
    [Parameter(Mandatory)][string] $Checksums,
    [string] $Backend,
    [switch] $Office
)
$ErrorActionPreference = 'Stop'
# Exit 3 and exit 5 are part of this test even when the caller treats native errors as terminating.
$PSNativeCommandUseErrorActionPreference = $false
$Archive = (Resolve-Path -LiteralPath $Archive).Path
$name = [IO.Path]::GetFileName($Archive)
$expected = @(Get-Content -LiteralPath $Checksums | Where-Object {
    $_ -cmatch ('^[a-fA-F0-9]{64} [ *]' + [regex]::Escape($name) + '$')
})
$actual = (Get-FileHash -LiteralPath $Archive -Algorithm SHA256).Hash.ToLowerInvariant()
if ($expected.Count -ne 1 -or $actual -ne $expected[0].Substring(0,64)) { throw 'Missing, duplicate or mismatched SHA-256 entry.' }
$dir = Join-Path ([IO.Path]::GetTempPath()) ("ut-release-" + [guid]::NewGuid())
$install = Join-Path $dir 'install'
Expand-Archive -LiteralPath $Archive -DestinationPath $install
$root = Join-Path $install ([IO.Path]::GetFileNameWithoutExtension($name))
$bin = Join-Path $root 'bin\translator.exe'
$desktop = Join-Path $root 'bin\ut-desktop.exe'
$installer = Join-Path $root 'scripts\install-windows.ps1'
$testHome = Join-Path $dir 'user profile'
$installArgs = @{ Archive=$Archive; Checksums=$Checksums; TestRoot=$testHome; Backend='fake' }
$badSums = Join-Path $dir 'bad.txt'
('0'*64 + '  ' + $name) | Set-Content -LiteralPath $badSums -Encoding ascii
try {
    & $installer -Archive $Archive -Checksums $badSums -TestRoot $testHome
    throw 'Unexpected checksum acceptance.'
} catch { if ($_.Exception.Message -notmatch 'SHA-256 does not match') { throw } }
if (Test-Path -LiteralPath $testHome) {throw 'A bad checksum changed the install folder.'}
$installedApp = & $installer @installArgs
$again = & $installer @installArgs
$shell = New-Object -ComObject WScript.Shell
$shortcutFile = $shell.CreateShortcut($again.Shortcut)
if ($shortcutFile.TargetPath -ne $installedApp.Desktop -or $shortcutFile.Arguments -ne '--installed --backend fake' -or
    (Get-FileHash -LiteralPath $desktop).Hash -ne (Get-FileHash -LiteralPath $installedApp.Desktop).Hash) {throw 'Shortcut verification failed.'}
$shortcutFile.TargetPath = $bin
$shortcutFile.Save()
try {
    & $installer @installArgs
    throw 'Overwrote another shortcut.'
} catch { if ($_.Exception.Message -notmatch 'unrelated shortcut') {throw} }
if ($shell.CreateShortcut($again.Shortcut).TargetPath -ne $bin) {throw 'Shortcut was changed.'}
$desktop = $installedApp.Desktop
$inputs = Join-Path $dir 'inputs'
$before = @{}
foreach ($key in 'UT_DB_PATH','UT_MODEL_DIR','PATH') { $before[$key] = [Environment]::GetEnvironmentVariable($key) }
function Invoke-ReleaseCli {
    $text = & $bin @args --json | Out-String
    if ($LASTEXITCODE -ne 0) { throw "CLI failed ($LASTEXITCODE) $text" }
    $text | ConvertFrom-Json
}
function Invoke-ReleaseDesktop([string]$Name) {
    $shot = Join-Path $dir "$Name.png"
    $log = Join-Path $dir "$Name.json"
    $params = @('--render-screenshot', $shot) + $args
    $quoted = $params | ForEach-Object { '"' + $_ + '"' }
    $process = Start-Process -FilePath $desktop -WindowStyle Hidden -ArgumentList $quoted -RedirectStandardOutput $log -Wait -PassThru
    if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath $shot)) { throw "Desktop failed on $Name" }
    $state = Get-Content -LiteralPath $log -Raw -Encoding utf8 | ConvertFrom-Json
    if (!$state.ok -or $state.version -ne $version.version) { throw "Unexpected desktop result for $Name" }
    $state
}
try {
    $env:UT_DB_PATH = Join-Path $dir 'jobs.utdb'
    $env:UT_MODEL_DIR = Join-Path $dir 'models'
    $env:PATH = "$env:SystemRoot\System32"
    $version = Invoke-ReleaseCli --version
    foreach ($relative in 'schemas\v1\service-envelope.schema.json','schemas\v1\openapi-local-v1.json',
                            'bindings\cpp\universal_translator.hpp','bindings\python\universal_translator.py') {
        if (!(Test-Path -LiteralPath (Join-Path $root $relative) -PathType Leaf)) { throw "Missing $relative" }
    }
    $service = Invoke-ReleaseCli serve --self-test
    if ($service.status -ne 'ok' -or $service.crate_version -ne $version.version) { throw 'Service self-test failed' }
    & $bin fixtures generate $inputs | Out-Null
    if ($LASTEXITCODE -ne 0) {throw 'Fixture generation failed'}
    $deckPath = Join-Path $inputs 'product-deck.pptx'
    $preset = Join-Path $inputs 'sample.ut-preset.json'
    $null = Invoke-ReleaseCli preset init $preset --from en --to de --glossary (Join-Path $inputs 'glossary.csv')
    if ((Invoke-ReleaseCli preset validate $preset).glossary_concepts -ne 2) {throw 'Preset did not retain its glossary'}
    if (!(Test-Path -LiteralPath "$root\lib\ut_ffi.dll")) { throw 'FFI library missing' }
    if (!(Test-Path -LiteralPath "$root\skills\universal-translator\SKILL.md")) { throw 'Skill missing' }
    $inspect = Invoke-ReleaseCli inspect $deckPath
    if (!$inspect.supported) {throw 'Cannot inspect without a model'}
    & $bin text 'Review the files.' --to de --backend pack:missing --json | Out-Null
    if ($LASTEXITCODE -ne 3) {throw 'Missing pack did not return exit 3'}
    $first = Invoke-ReleaseDesktop first-run
    $setPath = Join-Path $root 'docs\examples\office-lights.utset'
    $saved = Get-Content -LiteralPath $setPath -Raw -Encoding utf8 | ConvertFrom-Json
    $opened = Invoke-ReleaseDesktop saved-comedy --open-set $setPath
    $scriptBytes = [Text.Encoding]::UTF8.GetBytes($saved.script)
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($scriptBytes)).ToLowerInvariant()
    if ($opened.target -ne 'ja' -or $opened.result_sha256 -ne $digest) {throw 'Saved Japanese dialogue changed on open'}
    if ($first.theme -ne 'System') {throw 'Fresh profile did not follow the system theme'}
    $desktopResult = Invoke-ReleaseDesktop sample --theme light --sample --run --from en --to de --backend fake
    if ($desktopResult.tab -ne 3 -or $desktopResult.details -notmatch 'ms' -or $desktopResult.result_sha256 -notmatch '^[a-f0-9]{64}$' -or
        $desktopResult.source_label -ne 'English' -or $desktopResult.target_label -ne 'German' -or $desktopResult.dark) {
        throw 'Desktop sample did not finish'
    }
    $dark = Invoke-ReleaseDesktop dark --theme dark --sample --run --from en --to de --backend fake
    if (!$dark.dark -or $dark.result_sha256 -ne $desktopResult.result_sha256) {throw 'Theme changed the translation or did not apply'}
    $mixed = 'Please check the budget for the new office. Bitte lesen Sie die neue Liste und kontrollieren Sie den Betrag.'
    $found = Invoke-ReleaseDesktop passages --text $mixed --identify --to ja
    if ($found.passages -ne 2 -or $found.target -ne 'ja' -or $found.target_label -ne 'Japanese' -or $found.theme -ne 'System') {
        throw 'Mixed passages lost, target changed or temporary theme leaked'
    }
    $patternPath = Join-Path $dir 'Word study.json'
    $firstStudy = Invoke-ReleaseCli explore patterns --example 0 --save $patternPath
    $openedStudy = Invoke-ReleaseCli explore patterns --study $patternPath
    if ($firstStudy.wrong -ne 2 -or $openedStudy.examples_sha256 -ne $firstStudy.examples_sha256) {throw 'Saved study did not reopen'}
    $adaptivePath = Join-Path $dir 'Grouped words.json'
    $studyJSON = @{schema_version=1; examples="bi bix`nki kix`nsi six`nmi mix`nto toz`nno noz`npo poz`nfo foz"; queries="zi`nlo"; references="zi zix`nlo loz"; adaptive=$true}
    $studyJSON | ConvertTo-Json -Compress | Set-Content -LiteralPath $adaptivePath -Encoding utf8
    $adaptive = Invoke-ReleaseDesktop groups --pattern-study $adaptivePath
    if ($adaptive.pattern_score -ne '2 correct   /   0 wrong   /   0 withheld') {throw 'Grouped examples did not transfer'}
    $expectedScores = @{'0'='2 correct   /   2 wrong   /   0 withheld'; '1'='0 correct   /   0 wrong   /   3 withheld'; '2'='3 correct   /   0 wrong   /   0 withheld'; 'undo'='0 correct   /   0 wrong   /   3 withheld'}
    foreach ($step in '0','1','2','undo') {
        $study = Invoke-ReleaseDesktop "patterns-$step" --pattern-example $step
        if ($study.tab -ne 6 -or $study.pattern_score -ne $expectedScores[$step]) { throw "Pattern example failed at $step" }
    }
    $short = Invoke-ReleaseDesktop short --text 'OK' --identify --to ja
    if ($short.quick_status -notmatch 'Choose the source language' -or $short.target -ne 'ja') { throw 'Ambiguous language guessed' }
    # Shared across Swedish, Danish, and Norwegian so the app offers a source choice.
    # A sentence with clearly Swedish spelling (e.g. 'Vi tar tåget till staden i morgon.') is named outright.
    $nordic = 'Vi har en god dag i dag.'
    $finnish = Invoke-ReleaseCli detect 'Tämä on tärkeä kysymys. Tänään lähdemme yhdessä kävelylle.' --to en --backend index:q4
    if ($finnish.lang -ne 'fi' -or $finnish.pair_support -ne 'prompt_configured') {throw 'Missing Index prompt for Finnish'}
    $choices = Invoke-ReleaseDesktop choices --text $nordic --identify --to ja
    if ($choices.source_choices.Count -lt 2 -or 'Swedish' -notin $choices.source_choices -or $choices.target -ne 'ja') {throw 'Missing source choice or changed target'}
    $chosen = Invoke-ReleaseDesktop chosen --text $nordic --identify --choose-source sv --to ja --backend fake --run
    if ($chosen.source_label -ne 'Swedish' -or $chosen.target -ne 'ja' -or $chosen.source_choices.Count -ne 0) {throw 'Source choice did not stick'}
    $missing = Invoke-ReleaseDesktop missing --text 'Please review the updated quarterly budget.' --identify --to ja --backend pack:missing
    if ($missing.quick_status -notmatch 'Import it in Models' -or $missing.target -ne 'ja') { throw 'Missing pack went unexplained' }
    $handoff = Invoke-ReleaseDesktop discovery --text 'ta ka  ?  ta ka  ta na' --explore
    if ($handoff.tab -ne 6) { throw 'Discover did not receive the text' }
    $jump = Invoke-ReleaseDesktop overflow --run --open $deckPath --from en --to de --backend fake:expand --locate 'slide:1/shape:2/p:0'
    if ($jump.tab -ne 1 -or !$jump.revision -or $jump.segment -ne 'ppt/slides/slide1.xml:sp:2:p:0' -or !(Test-Path -LiteralPath $jump.output_path)) {
        throw 'Deck warning did not open the matching shape'
    }
    $draft = Invoke-ReleaseDesktop draft --rev $jump.revision --tab review --locate 'slide:1/shape:2/p:0' --review-draft 'Kurzer <g1>Statusbericht</g1>'
    if ($draft.drafts -ne 1 -or $draft.segment -ne $jump.segment -or $draft.place -notlike 'Slide 1*') { throw 'Review lost the passage or edit' }
    $attachment = Invoke-ReleaseDesktop attachment --attach $deckPath --from en --to de --backend fake
    if ($attachment.attachment -ne 'document' -or $attachment.tab -ne 3 -or $attachment.output_path) { throw 'File drop did not prepare an unsaved draft' }
    $shortcut = Join-Path $inputs 'link.url'
    Set-Content -LiteralPath $shortcut -Value @('[InternetShortcut]','URL=file:///local') -Encoding ascii
    $unsafe = Invoke-ReleaseDesktop shortcut --attach $shortcut
    if ($unsafe.quick_status -notmatch 'HTTPS' -or $unsafe.output_path) {throw 'Invalid shortcut accepted'}
    $turns = Join-Path $inputs 'turns.json'
    $recording = Join-Path $inputs 'interview-sample.wav'
    $gap = Invoke-ReleaseDesktop gap --run --track $turns --media $recording --at-ms 400 --from en --to de --backend fake
    if ($gap.tab -ne 2 -or $gap.track_selection -ne -1 -or $gap.track_status -notmatch 'Gap') { throw 'Stale caption in a gap' }
    $saved = Join-Path $inputs 'sample.ut-transcript.json'
    $sample = Invoke-ReleaseCli transcribe $recording --from en --asr fake --out $saved
    if (!$sample.transcript.recording_sha256 -or !$sample.transcript.demo) { throw 'Unmarked demo transcript' }
    $captions = Join-Path $inputs 'sample.vtt'
    $review = Invoke-ReleaseDesktop captions --attach $saved --run --from en --to de --backend fake --review-captions --correct-caption '1=Mara pays 12 euros.' --export-captions $captions
    if (!$review.translated_captions -or $review.tab -ne 2 -or $review.audio_status -notmatch '1 updated' -or (Get-Content -Raw -LiteralPath $captions) -notmatch 'Mara pays 12 euros') {throw 'Caption correction failed'}
    $route = if ($Backend) { $Backend } else { 'fake:expand' }
    $pair = Join-Path $dir 'split.vtt'
    $split = Invoke-ReleaseDesktop split --attach $saved --run --from en --to de --backend fake --review-captions --correct-caption '1=Mara pays. You wait.' --split-caption 1 --check-undo --practice-caption 2 --attempt 'Du wartest.' --return-to-captions --export-captions $pair
    if ($split.captions -ne 2 -or $split.caption_panel -or $split.audio_status -notmatch '2 updated' -or (Get-Content -Raw -LiteralPath $pair) -notmatch '(?s)Mara pays\..*-->.*You wait\.') { throw 'Caption split or practice failed.' }
    $quick = Invoke-ReleaseCli eval quick --text 'Review the budget of 125 euros.' --from en --to de --backend $route
    $results = foreach ($item in 'quarterly-plan.docx','product-deck.pptx') {
        $original = Join-Path $inputs $item
        $digest = (Get-FileHash -LiteralPath $original).Hash
        $out = Join-Path $dir "translated-$item"
        $receipt = Invoke-ReleaseCli translate $original --from en --to de --out $out --backend $route --receipt
        if ($receipt.status -ne 'partial') {throw 'An uninspected raster should be visible in the status'}
        $rev = "rev:$($receipt.job_id)"
        $rows = @(Invoke-ReleaseCli review list $rev)
        $replace = if ($item.EndsWith('.pptx')) { '<g1>Status</g1>' } else { 'Quartalsplan 2026' }
        $null = Invoke-ReleaseCli review approve $rev $rows[0].seg_id --text $replace --no-tm
        $null = Invoke-ReleaseCli review export-doc $rev --out (Join-Path $dir "reviewed-$item")
        if ((Get-FileHash -LiteralPath $original).Hash -ne $digest) {throw 'Source bytes changed'}
        [ordered]@{input=$item; status=$receipt.status; translated=$receipt.coverage.translated; warnings=$receipt.warnings.code}
    }
    $locked = Join-Path $dir 'occupied.pptx'
    [IO.File]::WriteAllText($locked,'untouched')
    $handle = [IO.File]::Open($locked,'Open','Read','None')
    try {
        & $bin translate $deckPath --from en --to de --backend fake --out $locked --collision overwrite --json | Out-Null
        if ($LASTEXITCODE -ne 5) {throw 'Expected a locked destination'}
    } finally { $handle.Dispose() }
    $pending = @(Invoke-ReleaseCli jobs list | Where-Object state -EQ 'awaiting_output_commit')
    if ($pending.Count -ne 1) {throw 'No unique pending output'}
    $stagedDigest = (Get-FileHash -LiteralPath $pending[0].staged_path).Hash
    $saved = Invoke-ReleaseCli jobs retry-save $pending[0].job_id --collision next-available
    if ((Get-FileHash -LiteralPath $saved.output_path).Hash -ne $stagedDigest -or [IO.File]::ReadAllText($locked) -ne 'untouched') {
        throw 'Retry changed the bytes or overwrote the original destination'
    }
} finally {
    foreach ($key in $before.Keys) { [Environment]::SetEnvironmentVariable($key,$before[$key]) }
}
if ($Office) {
    # The Office helper checks that no user session is open.
    & (Join-Path $PSScriptRoot 'test-office.ps1') -Directory $dir
}
$report = [ordered]@{schema_version=1; version=$version.version; archive=$name; sha256=$actual;
    os=[Environment]::OSVersion.VersionString; arch=$env:PROCESSOR_ARCHITECTURE; backend=$route; quick=$quick.samples;
    documents=$results; windows_locked_save='passed'; office_reopen=$Office.IsPresent;
    desktop=@('first-run','saved-comedy','sample','dark','passages','short','choices','chosen','missing','discovery','overflow','draft','attachment','shortcut','gap','captions','install','split','practice'); network='not measured'; folder=$dir}
$report | ConvertTo-Json -Depth 10 | Tee-Object -FilePath (Join-Path $dir 'qualification.json')
