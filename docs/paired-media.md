# Compare a sign, a recording and a written passage

A single spelling error can survive two translation engines. If both translate the same incorrect transcript, agreement is weak evidence. Start from the original media when available. Preview 14 lets a batch job check one short passage against a same-name image, recording or both.

![The paired bank example shows a direct image reading, a timed speech transcript and two text translations.](screenshots/evidence-comparison.png)

## A real disagreement

We used the [two-panel sign](eval/bank.png), an original English sentence pair and a synthetic English reading on Windows. Index 9B and Hy-MT3 7B both chose **Der Flussufer** when translating the text to German. Index reading the image directly produced **Das Flussufer**. The [Duden entry](https://www.duden.de/rechtschreibung/Flussufer) confirms the noun is neuter. Both routes correctly used *Bank* for the financial institution in the next sentence.

Parakeet returned *riverbank* for *river bank*. This spelling difference deserves less attention than a separate local recording where the recognizer returned *bag* for *bank*. The software can locate a difference. It cannot always tell how important it is.

The image and text routes share Index weights, so their errors may be correlated. Counting votes here would favor the grammatical error. The tentative draft follows the [two-text selection rule](local-comparison.md#how-the-draft-is-selected). The page shows the other evidence even when the text drafts agree. In this example, a corrected copy should begin *Das Flussufer ist steil.* Keep it outside the immutable work folder.

## Repeat locally

Use the extracted archive, Python 3.10 or newer and [the local runtime](local-models.md). The two text models are required. The PNG route also needs the Index projector. The WAV route needs the configured Parakeet and Silero helper, including `UT_VOICE_PYTHON` and `UT_VOICE_MODELS`. A source build can set `UT_VOICE_SCRIPT` to the absolute path of `scripts/local_voice.py`.

This PowerShell 7 example uses an installed Windows English SAPI voice. It writes a synthetic recording in a fresh directory. Nothing is recorded from a microphone.

```powershell
$root = Join-Path $HOME ('Sign-test-' + [guid]::NewGuid())
$folder = New-Item -ItemType Directory -Path "$root/inbox"
'The river bank is steep. The bank closes at noon.' | Set-Content "$folder/bank.txt" -Encoding utf8NoBOM
Copy-Item docs/eval/bank.png "$folder/bank.png"
$voice = New-Object -ComObject SAPI.SpVoice
$voice.Voice = $voice.GetVoices('Language=409').Item(0)
$stream = New-Object -ComObject SAPI.SpFileStream
$stream.Format.Type = 18
$stream.Open("$folder/bank.wav", 3, $false)
try {
    $voice.AudioOutputStream = $stream
    $null = $voice.Speak((Get-Content "$folder/bank.txt" -Raw).Trim())
} finally {
    $stream.Close()
}
$result = python -I -B scripts/compare-local.py --from en --to de --input "$folder" --work "$root/results" --evidence png wav | ConvertFrom-Json
if ($LASTEXITCODE -or !$result.run) { throw 'Check local model and voice setup.' }
Invoke-Item "$root/results/$($result.run)/review.html"
```

For image-only comparison omit the recording commands and use `--evidence png`. For audio alone use `--evidence wav`. The script does not infer a pairing from nearby files unless you explicitly request it. For unattended processing add `--watch 30`. Write each companion file completely, then publish the text file last. Use a new basename for a new item. Never publish pieces of two different revisions under the same live name.

## What to check in a pipeline

- The written source is one nonempty UTF-8 line. Each requested sibling must be present with the same stem and lowercase extension. The limits are 8 MiB for PNG and 16 MiB for WAV. Use short PCM recordings of at most 120 seconds. Decoder limits still apply. Unsupported, empty or silent inputs cannot produce a completed speech comparison.
- A separate local CLI job translates the PNG directly. A speech job transcribes the WAV and preserves speech intervals and overlap flags. Both use temporary local copies. The results include text, file digests and timings. Keep the input, working directory and temporary storage private.
- Read `comparison.json` for the full evidence. The console summary includes `speech_matches_source` and/or `image_matches_drafts` in Index then Hy order. Speech matching ignores case and normalizes Unicode and whitespace. Image matching compares the target text after Unicode and whitespace normalization. These tests do not establish semantic agreement. Image evidence always marks the line for review.
- Resume checks include media digests. A changed recording or image creates a new run even with identical text. An incomplete or damaged stage cannot become a completion marker. Missing files and local model failures do not authorize provider fallback.
- This is a comparison of a whole short passage. It does not align words to image regions, infer dialogue turns or change a caption automatically. Next, vary the crop and audio separately and measure whether the extra evidence fixes the right error without introducing a new one.

## Why preserve competing drafts?

[WMT 2026](https://aclanthology.org/2026.wmt-main.49/) evaluated different quality tasks across 21 translation directions. A system that predicts an overall score still needs a separate test for locating the error. A [reference-free consensus entry](https://aclanthology.org/2026.wmt-main.108/) tested independent error spans and anonymized cross-checking. Its more complex aggregation did not consistently beat majority voting. Neither result warrants treating a vote as proof on a new task.

[Source-based minimum Bayes risk decoding](https://aclanthology.org/2025.acl-long.149/) evaluates candidate utility with information from the source. [QE-fusion](https://aclanthology.org/2024.acl-long.653/) can synthesize alternatives from multiple drafts. Both motivate a later experiment. Measure a new selector and a new synthesis step separately against the fixed two-route baseline. Mask model identity, swap order, include a fluent contradiction, and report factual repairs, newly introduced errors and unnecessary flags separately from style. [Adequacy and fluency can move in different directions](https://aclanthology.org/2025.wmt-1.16/).
