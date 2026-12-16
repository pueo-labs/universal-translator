# Synthetic performance check using one already installed Ollama model.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Translator,
    [string]$Model = 'gemma4:e2b',
    [ValidateRange(1,100)][int]$Trials = 20,
    [Parameter(Mandatory)][string]$Directory
)
$ErrorActionPreference = 'Stop'
if ($Model -cnotmatch '^[A-Za-z0-9_][A-Za-z0-9_.:/-]{0,124}$') { throw 'Supply an installed model name.' }
$Translator = (Resolve-Path -LiteralPath $Translator).Path
if (Test-Path -LiteralPath $Directory) {throw 'Use a fresh results folder.'}
$dir = (New-Item -ItemType Directory -Path $Directory).FullName
$server = 'http://127.0.0.1:11434/api'
function Get-ResidentModel {
    (Invoke-RestMethod "$server/ps" -TimeoutSec 5).models | Where-Object name -CEQ $Model
}
$installed = (Invoke-RestMethod "$server/tags" -TimeoutSec 5).models | Where-Object name -CEQ $Model
if (!$installed) {throw 'Requested model is not installed. No download attempted.'}
$before = Get-ResidentModel
$machine = & nvidia-smi --query-gpu=name,driver_version,memory.total --format=csv,noheader
if ($LASTEXITCODE -ne 0 -or $machine.Count -ne 1) {throw 'Use one NVIDIA GPU for this check.'}
function Read-GpuSample {
    $values = (& nvidia-smi --query-gpu=memory.used,utilization.gpu --format=csv,noheader,nounits) -split ','
    if ($LASTEXITCODE -ne 0) {throw 'GPU metrics unavailable.'}
    [pscustomobject]@{memory_mib=[int]$values[0]; utilization_pct=[int]$values[1]}
}
$startGpu = Read-GpuSample
$timer = [Diagnostics.Stopwatch]::StartNew()
$priorPort = $env:UT_OLLAMA_PORT
$observed = @{}
function Get-TranslatorProcesses {
    Get-Process -Name translator -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Translator }
}
if (Get-TranslatorProcesses) {throw 'An instance of this translator is already running. Use a separate copy for measurement.'}
try {
    $env:UT_OLLAMA_PORT='11434'
    $process = Start-Process -WindowStyle Hidden -FilePath $Translator -PassThru -WorkingDirectory $dir -ArgumentList @(
        'eval','quick','--trials',$Trials,'--from','en','--to','de','--backend',"ollama:$Model",
        '--text','"Review the budget of 125 euros."','--json'
    ) -RedirectStandardOutput "$dir\result.json" -RedirectStandardError "$dir\error.log"
    $samples = while (!$process.HasExited) {
        $gpu = Read-GpuSample
        $processes = @(Get-TranslatorProcesses)
        foreach ($entry in $processes) {
            if ($entry.Id -ne $process.Id) { $observed[$entry.Id] = $entry }
        }
        $rss = ($processes | Measure-Object -Property WorkingSet64 -Sum).Sum
        [pscustomobject]@{ms=$timer.ElapsedMilliseconds; memory_mib=$gpu.memory_mib; utilization_pct=$gpu.utilization_pct; translator_rss_bytes=$rss}
        Start-Sleep -Milliseconds 175
    }
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) {throw (Get-Content -Raw "$dir\error.log")}
} finally { $env:UT_OLLAMA_PORT = $priorPort }
$remaining = @($observed.Values | Where-Object { !$_.HasExited })
if ($remaining.Count) {throw 'A translator worker remained after the benchmark exited.'}
$after=Get-ResidentModel
if ($after.digest -ne $installed.digest -or $after.size_vram -le 0) {throw 'GPU model residency was not verified.'}
$result=Get-Content -LiteralPath "$dir\result.json" -Raw | ConvertFrom-Json
if ($result.samples.Count -ne 3*$Trials) {throw 'Incomplete trial data.'}
$samples | Export-Csv "$dir\gpu.csv" -NoTypeInformation
$summary=[ordered]@{
    gpu=$machine; model=$Model; digest=$after.digest; version=(Invoke-RestMethod "$server/version" -TimeoutSec 5).version
    resident_before=[bool]$before; model_vram_bytes=$after.size_vram; context=$after.context_length
    before_mib=$startGpu.memory_mib; peak_mib=($samples|Measure-Object memory_mib -Maximum).Maximum
    peak_utilization_pct=($samples|Measure-Object utilization_pct -Maximum).Maximum
    peak_translator_rss_bytes=($samples|Measure-Object translator_rss_bytes -Maximum).Maximum
    after_mib=(Read-GpuSample).memory_mib; observations=$samples.Count
    observed_workers=$observed.Count; observed_workers_remaining=$remaining.Count
    latency=$result.latency; mismatches=@($result.samples|Where-Object matches_first -EQ $false).Count
    warning_count=($result.samples|Measure-Object warning_count -Sum).Sum
}
$summary | ConvertTo-Json -Depth 8 | Tee-Object -FilePath "$dir\summary.json"
