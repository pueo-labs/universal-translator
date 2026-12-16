# Windows PowerShell 5.1, existing Windows OCR language packs only.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string] $Image,
    [Parameter(Mandatory)][string] $Output,
    [string] $Language = 'en-US'
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType=WindowsRuntime]
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType=WindowsRuntime]
$null = [Windows.Globalization.Language, Windows.Globalization, ContentType=WindowsRuntime]
$method = [System.WindowsRuntimeSystemExtensions].GetMethods() |
    Where-Object { $_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation' + [char]96 + '1' } |
    Select-Object -First 1
function Wait-LocalOperation($Operation, [Type]$ResultType) {
    $task = $method.MakeGenericMethod($ResultType).Invoke($null,@($Operation))
    $task.GetAwaiter().GetResult()
}
$languageTag = [Windows.Globalization.Language]::new($Language)
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($languageTag)
if (!$engine) { throw "No installed Windows OCR language for $Language. Choose an installed language." }

$source = [IO.Path]::GetFullPath($Image)
$dest = [IO.Path]::GetFullPath($Output)
foreach ($path in @($source,$dest)) {
    if ($path -notmatch '^[A-Za-z]:\\' -or ([IO.DriveInfo]::new($path.Substring(0,3))).DriveType -ne 'Fixed') {
        throw 'Choose local, fixed-drive paths.'
    }
}
if ([IO.FileInfo]::new($source).Length -gt 32MB) {throw 'Image exceeds the 32 MiB preview limit.'}
$original = (Get-FileHash -Algorithm SHA256 -LiteralPath $source).Hash.ToLowerInvariant()
$file = Wait-LocalOperation ([Windows.Storage.StorageFile]::GetFileFromPathAsync($source)) ([Windows.Storage.StorageFile])
$stream = Wait-LocalOperation ($file.OpenReadAsync()) ([Windows.Storage.Streams.IRandomAccessStreamWithContentType])
try {
    $decoder = Wait-LocalOperation ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
    $limit = [Windows.Media.Ocr.OcrEngine]::MaxImageDimension
    if ($decoder.PixelWidth -gt $limit -or $decoder.PixelHeight -gt $limit) {throw "Image exceeds the OCR limit of $limit pixels per side."}
    $bitmap = Wait-LocalOperation ($decoder.GetSoftwareBitmapAsync([Windows.Graphics.Imaging.BitmapPixelFormat]::Bgra8,[Windows.Graphics.Imaging.BitmapAlphaMode]::Premultiplied)) ([Windows.Graphics.Imaging.SoftwareBitmap])
    try {
        $result = Wait-LocalOperation ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
        $blocks = @()
        foreach ($line in $result.Lines) {
            $boxes = @($line.Words | ForEach-Object { $_.BoundingRect })
            if (!$boxes.Count) {continue}
            $left = [Math]::Floor(($boxes.X | Measure-Object -Minimum).Minimum)
            $top = [Math]::Floor(($boxes.Y | Measure-Object -Minimum).Minimum)
            $right = [Math]::Ceiling((($boxes | ForEach-Object { $_.X + $_.Width }) | Measure-Object -Maximum).Maximum)
            $bottom = [Math]::Ceiling((($boxes | ForEach-Object { $_.Y + $_.Height }) | Measure-Object -Maximum).Maximum)
            $blocks += [ordered]@{ id = "line-$($blocks.Count + 1)"; text = $line.Text; rect = @($left,$top,($right-$left),($bottom-$top)) }
        }
        if (!$blocks.Count) {throw 'No readable lines. Choose a clearer image or supply a manual annotation.'}
        $packet = [ordered]@{
            schema_version = 1
            mode = 'still'
            recognizer = "Windows.Media.Ocr $Language"
            source_sha256 = $original
            width = $bitmap.PixelWidth
            height = $bitmap.PixelHeight
            blocks = $blocks
        }
        $bytes = [Text.Encoding]::UTF8.GetBytes(($packet | ConvertTo-Json -Depth 6))
        $out = [IO.File]::Open($dest,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
        try { $out.Write($bytes,0,$bytes.Length) } finally { $out.Dispose() }
        Write-Output "Saved $($blocks.Count) editable lines to $dest"
    } finally { $bitmap.Dispose() }
} finally { $stream.Dispose() }
