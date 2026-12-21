Preview 19 upgrades deterministic quality checks with cross-lingual propositional bindings and eight-language deontic/epistemic modality analysis, adds open-world Bayesian experimental design (`--bayesian`) for First Contact contrast, and adds a three-objective Pareto sweep (`--sweep`) for live captions. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 19

- **Cross-Lingual Propositional Bindings & Modality QA ([Issue #2](https://github.com/pueo-labs/universal-translator/issues/2)):** Added `crates/ut-core/src/bindings.rs` (`WarningCode::BindingMismatch`) verifying clause-local entity↔amount binding, contrastive negation entity scope, temporal phase↔clock-time binding, morphosyntactic agent/recipient roles (with passive, symmetric, and compound-subject abstention), and Latin↔Katakana Hepburn matching, plus eight-language deontic/epistemic modality rules in `crates/ut-core/src/qa.rs`. On the paired check cases, development detection rose `63 -> 168 / 168` (`0` false alarms) and single-blind sealed detection rose `66 -> 123 / 168` (`24 -> 3` harmless false alarms, `0` on correct translations).
- **Open-World Bayesian First Contact Contrast ([Issue #3](https://github.com/pueo-labs/universal-translator/issues/3)):** Added `analyze_bayesian` and `translator first-contact contrast [study.json] --bayesian`, modeling an explicit `H_other` hypothesis (`prior = 0.15`, symmetric slip `0.08`) with Expected Information Gain selection and active falsification probes. Across 3,000 generated contrast sessions (`9,000` questions, seeds `9001..9601`), it recorded `0` wrong predictions and `600 / 600` outside-list detections without requiring a caller-supplied `k`.
- **Live-Captions Stability–Latency Pareto Sweep ([Issue #10](https://github.com/pueo-labs/universal-translator/issues/10)):** Added `sweep_passes`, `sweep_file`, `AgreementSweepRow`, and `translator live-captions <passes.json> --sweep [--json]`, measuring `n = 1..=4` commit delay percentiles, `late_disagreements`, Normalized Erasure, deterministic playback counts, and three-objective Pareto optimality, verified with a synthetic two-speaker turn-segmented repair suite.

Previous changes from Preview 18 remain included: desktop Captions selective undo and independent retiming ([Issue #12](https://github.com/pueo-labs/universal-translator/issues/12)), desktop Media `Update occurrence (N)` ([Issue #9](https://github.com/pueo-labs/universal-translator/issues/9)), offline `comedy diff` and pure-stdlib `scripts/local_voice.py --diff` ([Issue #13](https://github.com/pueo-labs/universal-translator/issues/13)), and Round 2 bounded file-read hardening.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.19/docs/windows.md).
3. Launch with an installed local model or local Ollama, or try offline checks and simulations with `translator eval checks --file docs/eval/twins-dev.json` and `translator first-contact contrast --bayesian`.

### Known limits

On `twins-sealed.json`, `entity` swaps, `time_swap`, and Dutch `role` swaps remain unblocked (`45 / 168` missed; `3` Spanish restriction false alarms). Continuous microphone capture, physical speaker interruption, real video OCR tracks, Japanese listener trials, and manual screen-reader listening tests remain open across Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.19/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
