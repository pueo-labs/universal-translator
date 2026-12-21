# Universal Translator

Translate text, read a sign, or make an editable copy of a document. Practice a language with a local tutor, rework a joke for a new audience, or investigate writing you don’t recognize.

[Download Preview 16](https://github.com/pueo-labs/universal-translator/releases/tag/v0.1.0-preview.16) · [User guide and CLI examples](docs/guide.md) · [Roadmap](ROADMAP.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/quick-text-dark.png">
  <img src="docs/screenshots/quick-text.png" alt="Universal Translator on Windows. A sidebar lists the modes. A message about a train leaving at 09:30 from platform 4 is on the left and its German translation is on the right.">
</picture>

*English to German in the current source on a Windows PC. Qwen2.5 14B translated this sample through Ollama on the processor in about a minute. For faster runs on a graphics card, see [real translation and timings](docs/local-validation.md).*

## Try it

1. Download the archive for your platform and check it against `SHA256SUMS.txt`. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. You can also [add the app to Windows Start](docs/windows.md).
2. Type, drop a file or paste an HTTPS link. **Load page** contacts the site only when you select it. The app looks for models already on the computer when it opens, including the ones a local Ollama has, and starts on the best fit. It remembers the model you choose. With none installed it says so and points to **Models**. **Try sample** fills in a short message to translate.
3. Choose an installed model below the editor or use **Settings** and **Find models**. See [model and voice setup](docs/local-models.md).

## Beyond text

- **Interpret** translates a two-way conversation one turn at a time. Type on either side, or record five seconds with the voice helper. [What it does and its limits](docs/interpret.md).
- On Windows, **Ctrl+Alt+T** translates the text selected in another application and shows it in a small window that stays on top. The app must be running. It was checked with the script's own text boxes, not yet with Word, browsers or terminals. [How it works and what was not checked](docs/shortcut-strip.md).
- **Documents and Review** translate a Word document or PowerPoint deck, flag layout risks and let you correct a passage without starting over. A partial result may still contain untranslated text in images or protected fields.
- **Pictures and speech** can use a [vision model](docs/screenshots/direct-image.png), a spoken turn or a short WAV. Check the result and read it aloud. Speech recognition and read-aloud use an optional [Python voice helper](docs/local-models.md) installed separately. Media can [split a caption and practice the line with a tutor](docs/preview-6.md).
- **Make a joke** turns a situation or an existing joke into one short joke for a chosen audience. [Comedy](docs/comedy.md) writes dialogue and full sets. Open the [Japanese sample](docs/examples/office-lights.utset) to edit it without a model. With the optional voice helper you can rehearse either part and export timed captions and audio. **Tutor** explains a phrase and can use a second model for examples. Both use an installed chat model.
- **Unknown language** can [learn a word pattern and revise it when an example contradicts it](docs/word-patterns.md). [Generate a language, test a solver and resume a folder study](docs/language-lab.md) without a model.
- **Batch comparison** is a Python script beside the CLI. It can [watch a folder, compare two local translations and resume after interruption](docs/local-comparison.md). Open the side-by-side review page or [check a passage against a sign and a recording](docs/paired-media.md).

## How well does it work?

One model dropped the departure time from a Korean announcement. The other preserved it. [See how the runner chose the second draft](docs/local-comparison.md#the-missing-departure-time). For unfamiliar material, [compare four ways of asking the next question](docs/question-selection.md).

Two local models produced [720 translations across 15 languages](docs/local-comparison.md#what-did-the-two-models-actually-do). The results were close in most languages. In a separate story test, matching more of the reference text actually rewarded a contradiction in five of six cases. [See how translators check meaning and voice](docs/translation-practice.md).

In local tests, three model configurations handled the train's time and platform correctly. They disagreed about a swimming duck. In a separate Finnish study, looking up another form of a noun helped predict its plural. Guessing that form gave no improvement. [Compare all 33 translations and repeat both experiments](docs/field-experiments.md).

The automatic checks catch a dropped time and a removed negation. They miss a swapped payer, amount, time or place in all 84 held-back swap cases. [See what the checks catch and miss](docs/check-cases.md).

[What happens when a translation loses the departure time?](docs/translation-checks.md) · [When does the app ask which language you meant?](docs/source-identification.md) · [Keyboard and screen-reader checks](docs/keyboard-and-screen-reader.md) · [Can two cups tell you how to ask for three?](docs/count-contrast.md)

[How linguists and translators work](docs/field-and-translation-methods.md) · [CPU and GPU trials](docs/model-trials.md) · [Testing an unknown script](docs/reading-unknown-scripts.md) · [Open work and acceptance tests](docs/delivery-waves.md)

[Architecture](docs/architecture-and-stack.md) · [Security](docs/evaluation-and-security.md) · [Apache 2.0 license](LICENSE)
