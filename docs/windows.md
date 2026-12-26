# Install Universal Translator on Windows

The Windows x64 `v1.0.0` archive is unsigned. Use a trusted [project release](https://github.com/pueo-labs/universal-translator/releases) and keep your normal Windows security settings. Installing is optional. The extracted folder also runs on its own, including all documentation source references listed in [`scripts/release-references.txt`](../scripts/release-references.txt).

1. Download `universal-translator-v1.0.0-windows-x86_64.zip` and `SHA256SUMS.txt` from the same release. Keep the original filenames. Open PowerShell in the download folder.
2. Check the digest before opening anything inside. You can also compare with the SHA-256 shown for the asset on GitHub. A checksum detects a changed download. It cannot establish the identity of the publisher.

```powershell
$zip = 'universal-translator-v1.0.0-windows-x86_64.zip'
$sums = '.\SHA256SUMS.txt'
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ((Get-Content -LiteralPath $sums) -notcontains "$hash  $zip") { throw 'Check the download' }
Expand-Archive -LiteralPath $zip -DestinationPath .\ut-v1.0.0
```

3. For a portable copy, open `bin\ut-desktop.exe` in the extracted folder. To add **Universal Translator** to Start, run the included script from the same PowerShell window if your policy permits it. To run the clean-profile offline verification harness against a release archive, use `scripts/test-windows-release.ps1` (with `scripts/test-windows-preview.ps1` preserved as a compatibility shim).

```powershell
$setup = ".\ut-v1.0.0\$([IO.Path]::GetFileNameWithoutExtension($zip))\scripts\install-windows.ps1"
& $setup -Archive $zip -Checksums $sums
```

The installer checks the ZIP again and installs the whole app below `%LOCALAPPDATA%\Programs\Universal Translator\<version>` (for example `v1.0.0`). The shortcut launches the desktop executable directly. It requires no administrator rights. It leaves PATH, job history, model storage and other versions alone. If you already have a shortcut with the same name pointing elsewhere, it stops. Use **Try sample** to check the demo on a computer without models.

## With your own models

See [model setup](local-models.md). Pass only paths to trusted, installed runtimes. The example assumes those files already exist. Omit any options you do not use. The model paths are stored in the shortcut and are visible to your user. The app passes them to its own workers.

```powershell
$options = @{
    IndexDir = 'D:\models\Index-Translate-9B-GGUF'
    LlamaServer = 'D:\models\runtime\llama.cpp-b13171\llama-server.exe'
    Backend = 'index:q4'
    HyDir = 'D:\models\Hy-MT3-7B-GGUF'
    ChatBackend = 'ollama:qwen3.6:27b'
    VoiceModels = 'D:\models\universal-speech'
    VoicePython = 'D:\models\universal-speech\venv\Scripts\python.exe'
}
& $setup -Archive $zip -Checksums $sums @options
```

## Update, roll back or remove

Repeat the steps with the desired release, using a fresh extraction folder and passing your model options again. Start will open the selected version. Installing the same version again checks the existing files first. Keep your own documents outside the version folder.

To remove a version, close the app and remove only its version folder. If the shortcut still points there, remove it from Start as well. Saved work, preferences and models are separate.
