# For use with synthetic outputs produced by test-windows-preview.ps1.
param([Parameter(Mandatory)][string] $Directory)
$dir = $Directory
$ErrorActionPreference = 'Stop'
if (Get-Process -Name WINWORD,POWERPNT -ErrorAction SilentlyContinue) {throw 'Office is in use. The test leaves existing Office sessions untouched.'}
foreach ($name in 'roundtrip.docx','roundtrip.pptx','rendered-1.png','rendered-2.png','before-review.png','reviewed-word.pdf','bounds.json') {
    if (Test-Path -LiteralPath (Join-Path $dir $name)) {throw 'Use a fresh directory for the Office check.'}
}
$word = New-Object -ComObject Word.Application
try {
    $document = $word.Documents.Open("$dir\reviewed-quarterly-plan.docx", $false, $false, $false)
    try {
        "Word $($word.Version), paragraphs $($document.Paragraphs.Count), title $($document.Paragraphs.Item(1).Range.Text.Trim())"
        if (-not $document.Content.Text.Contains('Quartalsplan 2026')) { throw 'Edited title missing' }
        if ($document.Hyperlinks.Count -lt 1) { throw 'Mixed-style hyperlink missing' }
        $document.ExportAsFixedFormat("$dir\reviewed-word.pdf", 17)
        $document.Range(0, 0).InsertBefore("Proof ")
        $document.SaveAs2("$dir\roundtrip.docx", 16)
    } finally { $document.Close(0) }
    $doc = $word.Documents.Open("$dir\roundtrip.docx", $false, $true, $false)
    try {
        if (-not $doc.Content.Text.Contains('Proof Quartalsplan 2026')) { throw 'Word edit missing' }
        "Word saved change reopened"
    } finally { $doc.Close(0) }
} finally { if ($word.Documents.Count -eq 0) { $word.Quit(0) } }
function Measure-Title($Deck, [string]$Phase) {
    $shape = $Deck.Slides.Item(1).Shapes.Item(1)
    if ($shape.Id -ne 2) {throw 'Expected the heading at slide:1/shape:2/p:0'}
    $frame = $shape.TextFrame2
    $available = $shape.Height - $frame.MarginTop - $frame.MarginBottom
    [pscustomobject]@{ phase=$Phase; slide=1; shape_id=$shape.Id; text=$frame.TextRange.Text
        height_pt=$shape.Height; inner_height_pt=$available; text_height_pt=$frame.TextRange.BoundHeight
        exceeds_inner_height=($frame.TextRange.BoundHeight -gt $available) }
}
$presenter = New-Object -ComObject PowerPoint.Application
try {
    $deck = $presenter.Presentations.Open("$dir\translated-product-deck.pptx", -1, 0, 0)
    try {
        $before = Measure-Title $deck 'translated'
        $deck.Slides.Item(1).Export("$dir\before-review.png", 'PNG', 960, 540)
    } finally { $deck.Close() }
    $deck = $presenter.Presentations.Open("$dir\reviewed-product-deck.pptx", 0, 0, 0)
    try {
        $shape = $deck.Slides.Item(1).Shapes.Item(1)
        "PowerPoint $($presenter.Version) slides $($deck.Slides.Count) first shape $($shape.TextFrame.TextRange.Text)"
        if ($shape.TextFrame.TextRange.Text -ne "Status") { throw "Status correction missing" }
        $after = Measure-Title $deck 'reviewed'
        @($before,$after) | ConvertTo-Json | Set-Content -LiteralPath "$dir\bounds.json" -Encoding utf8
        if ($after.exceeds_inner_height) { throw 'The corrected title still overflows.' }
        "Heading height changed from $($before.text_height_pt) to $($after.text_height_pt) pt with $($after.inner_height_pt) pt available"
        $deck.Slides.Item(1).Export("$dir\rendered-1.png", 'PNG', 960, 540)
        $deck.Slides.Item(2).Export("$dir\rendered-2.png", 'PNG', 960, 540)
        $shape.TextFrame.TextRange.Text = "Proof"
        $deck.SaveCopyAs("$dir\roundtrip.pptx", 24)
    } finally { $deck.Saved = -1; $deck.Close() }
    $deck = $presenter.Presentations.Open("$dir\roundtrip.pptx", -1, 0, 0)
    try {
        if ($deck.Slides.Item(1).Shapes.Item(1).TextFrame.TextRange.Text -ne "Proof") { throw "PowerPoint edit missing" }
        "PowerPoint saved change reopened"
    } finally { $deck.Close() }
} finally { if ($presenter.Presentations.Count -eq 0) { $presenter.Quit() } }
