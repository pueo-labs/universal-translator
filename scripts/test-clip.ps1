# Build a small, rights-clear recording with an installed English SAPI voice.
# Timings and transcriptions are source annotations. This script does no ASR or capture.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Translator,
    [Parameter(Mandatory)][string]$FFmpeg,
    [string]$Backend = 'fake'
)
$ErrorActionPreference = 'Stop'
$Translator = (Resolve-Path -LiteralPath $Translator).Path
$FFmpeg = (Resolve-Path -LiteralPath $FFmpeg).Path
$dir = Join-Path ([IO.Path]::GetTempPath()) ("ut-clip-" + [guid]::NewGuid())
$null = New-Item -Path $dir -ItemType Directory
$voice = New-Object -ComObject SAPI.SpVoice
$voices = $voice.GetVoices('Language=409')
if (!$voices.Count) { throw 'No local English voice.' }
$voice.Voice = $voices.Item(0)
$stream = New-Object -ComObject SAPI.SpFileStream
$stream.Open("$dir\voice.wav",3,$false)
try {
    $voice.AudioOutputStream = $stream
    $null = $voice.Speak('The ticket costs twelve euros.',0)
} finally { $stream.Close() }
$clip = "$dir\gates.mp4"
$font= (Join-Path $env:SystemRoot 'Fonts\arial.ttf').Replace('\','/').Replace(':','\:')
if (!(Test-Path -LiteralPath (Join-Path $env:SystemRoot 'Fonts\arial.ttf'))) {throw 'The sample needs Arial.'}
$filter = "drawtext=fontfile='$font':text='Gate 7':fontsize=46:fontcolor=white:x=40:y=90:enable='lt(t,1)'," +
          "drawtext=fontfile='$font':text='Gate 7':fontsize=46:fontcolor=white:x=230:y=90:enable='gte(t,1.4)*lt(t,2)'," +
          "drawtext=fontfile='$font':text='Gate 8':fontsize=46:fontcolor=white:x=230:y=90:enable='gte(t,2)'"
& $FFmpeg -hide_banner -loglevel error -nostdin -n -f lavfi -i 'color=c=0x123849:s=640x240:r=25:d=4' -i "$dir\voice.wav" -vf $filter -c:v mpeg4 -q:v 3 -c:a aac -t 4 $clip
if ($LASTEXITCODE -ne 0) { throw 'Generating the synthetic clip requires FFmpeg with drawtext and an available font.' }
$digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $clip).Hash.ToLowerInvariant()
$visual = [ordered]@{schema_version=1; mode='clip'; source_sha256=$digest; recognizer='Manual sign labels'; width=640; height=240; blocks=@(
    @{id='first'; rect=@(35,80,170,70); text='Gate 7'; start_ms=0; end_ms=1000}
    @{id='moved'; rect=@(225,80,170,70); text='Gate 7'; start_ms=1400; end_ms=2000}
    @{id='after-cut'; rect=@(225,80,170,70); text='Gate 8'; start_ms=2000; end_ms=4000}
)}
$spoken = [ordered]@{schema_version=1; mode='conversation'; source_sha256=$digest; recognizer='Scripted voice with a manual transcript'; blocks=@(
    @{id='ticket'; speaker='A'; text='The ticket costs 12 euros.'; start_ms=0; end_ms=4000}
)}
$encoding = [Text.UTF8Encoding]::new($false)
[IO.File]::WriteAllText("$dir\signs.json",($visual | ConvertTo-Json -Depth 6),$encoding)
[IO.File]::WriteAllText("$dir\voice.json",($spoken | ConvertTo-Json -Depth 6),$encoding)
function Invoke-Track([string]$Name) {
    $result = & $Translator replay "$dir\$Name.json" --file $clip --from en --to de --backend $Backend --json @args
    if ($LASTEXITCODE -ne 0) { throw "Replay failed for $Name. $result" }
    $result | ConvertFrom-Json
}
$signs = Invoke-Track signs --out "$dir\signs.vtt"
$speech = Invoke-Track voice --out "$dir\voice.vtt"
$gap = Invoke-Track signs --at-ms 1000
$cut = Invoke-Track signs --at-ms 2000
$edit = Invoke-Track signs --block moved --text 'Boarding gate 7'
$terms = "$dir\terms.csv"
[IO.File]::WriteAllText($terms, "source,target,forbidden,dnt,domain"+[Environment]::NewLine+"Gate,Flugsteig,,false,travel", $encoding)
$guided = Invoke-Track signs --glossary $terms --out "$dir\guided.vtt"
if ($gap.blocks.Count -ne 0 -or $cut.blocks.Count -ne 1 -or $cut.blocks[0].original.id -ne 'after-cut' -or
    $edit.blocks.Count -ne 1 -or $edit.blocks[0].original.text -ne 'Gate 7' -or
    $signs.blocks.Count -ne 3 -or $speech.blocks.Count -ne 1 -or
    $speech.blocks[0].translation -notmatch '\b12\b' -or $signs.blocks[0].translation -notmatch '\b7\b' -or
    $signs.blocks[2].translation -notmatch '\b8\b' -or ($signs.blocks.translation -join ' ') -match '\b12\b' -or
    (Get-FileHash -Algorithm SHA256 -LiteralPath $clip).Hash -ne $digest) {
    throw 'Unexpected alignment, missing numbers or modified media.'
}
[ordered]@{ folder=$dir; backend=$Backend; voice=$voice.Voice.GetDescription(); visual=$signs.blocks.translation;
    guided=$guided.blocks.translation; speech=$speech.blocks[0].translation; gap_clear=$true; cut_id=$cut.blocks[0].original.id; edit=$edit.blocks[0].translation } | ConvertTo-Json
