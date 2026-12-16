# Universal Translator

Translate text and editable documents on your own computer. Keep the original, review uncertain passages and export a copy you can still edit.

[Download a preview](https://github.com/pueo-labs/universal-translator/releases) · [User guide and CLI examples](docs/guide.md) · [Roadmap](ROADMAP.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/quick-text-dark.png">
  <img src="docs/screenshots/quick-text.png" alt="Universal Translator on Windows showing a message about a train leaving at 09:30 from platform 4 alongside its German translation.">
</picture>

*English to German on a Windows PC with an RTX 4090. Gemma 4 translated this sample on the device. [Reproduce this run](docs/local-validation.md).*

## Try it

1. Download the archive for your platform and check it against `SHA256SUMS.txt`. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`.
2. Select **Try sample**. **Run demo** shows the workflow without model weights. Use **Open file** to inspect a document.
3. For a real translation, choose **Model and project**, enter an installed backend such as `ollama:gemma4:e2b` and select **Translate**.

## Beyond text

- **Files and Review** translate a Word document or PowerPoint deck, flag layout risks and let you correct a passage without starting over. A partial result may still contain untranslated text in images or protected fields.
- **Media** works with local clips, transcripts and subtitle files.
- **Discover** keeps unfamiliar text, possible readings and partner agreements separate from your approved translations.

The [guide](docs/guide.md) covers formats, models, commands and recovery. See [validation results](docs/preview-validation.md) for tested limits and [delivery waves](docs/delivery-waves.md) for open work.

[Architecture](docs/architecture-and-stack.md) · [Security](docs/evaluation-and-security.md) · [Apache 2.0 license](LICENSE)
