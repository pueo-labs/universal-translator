Preview 21 starts Wave 1 of the [10× Roadmap Research](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.21/docs/10x-roadmap-research.md), adding neuro-symbolic verifier-guided self-repair and cross-segment discourse coherence (`/discourse` backed by scoped TKG terms), directional clock/weekday schedule checks and Latin↔Latin named-entity preservation, 16-trap Japanese homograph and breath-mora comedy cadence lints, and compiled executable grammar rules. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 21

- **Verifier-Guided Self-Repair & Discourse Coherence ([Issue #15](https://github.com/pueo-labs/universal-translator/issues/15)):** Added `crates/ut-engine/src/repair.rs` (`verifier_guided_repair`, `build_repair_counter_evidence`, `DiscourseTracker`, `check_discourse_coherence`) so deterministic QA/binding/glossary violations drive up to two targeted repair attempts that reject any regression cleanly, paired with `/discourse <src1> || <tgt1> ;; <src2> || <tgt2>` in `crates/ut-engine/src/harness.rs` wired to scoped `project:<id>` SQLite TKG preferred terms.
- **Expanded Propositional Bindings ([Issue #15](https://github.com/pueo-labs/universal-translator/issues/15), [Issue #2](https://github.com/pueo-labs/universal-translator/issues/2)):** Extended `crates/ut-core/src/bindings.rs` with single-clause directional clock & weekday range bounds across eight languages, mid-sentence Latin↔Latin named-entity substitution detection with multilingual exonym abstention, and Dutch V2 fronting/passive guards (while preserving exact `twins-dev` `168 / 168` and `twins-sealed` baseline parity).
- **Japanese Homograph & Mora-Cadence Comedy Lints ([Issue #13](https://github.com/pueo-labs/universal-translator/issues/13)):** Expanded `READING_TRAPS` in `crates/ut-engine/src/comedy.rs` to 16 common Japanese homographs suppressed when `{kanji|kana}` overrides are present, and added `mora_count`, `moras_per_second_x10`, and `BREATHLESS_BEAT` pause lints.
- **Executable Code-Augmented Grammar Rules ([Issue #5](https://github.com/pueo-labs/universal-translator/issues/5), [Issue #3](https://github.com/pueo-labs/universal-translator/issues/3)):** Added `ExecutableRule`, `compile_executable_rules`, `verify_rules`, and `propose_falsification_stems` in `crates/ut-engine/src/patterns.rs`.

Previous changes from Preview 20 remain included: the Pi-inspired Rust agentic harness across Desktop **Home** (`Alt+0`) with six-state `CompanionOrb`, scoped bitemporal SQLite TKG, Privacy-First & Paranoid `--ephemeral` zero-logging, CaMeL document-taint online gating, `translator tui`, and `translator agent` Print/REPL/JSON-RPC modes.

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.21/docs/windows.md).
3. Launch cleanly for the **Home** companion workbench, try `/discourse` in chat or CLI (`translator agent --ephemeral --from en --to de -p "/discourse Send report to Klara. || Bericht an Klara senden. ;; Invite Klara to Berlin. || Laden Sie Jonas nach Berlin ein."`), or run `translator eval checks --file docs/eval/twins-dev.json`.

### Known limits

On `twins-sealed.json`, baseline-checked detection remains `123 / 168` (`entity` substitutions outside Latin mid-sentence slots, `time_swap`, and Dutch `role` swaps remain open). Selectable PDF text-span IR (`#16`), OS kernel worker sandboxing (`#17`), continuous microphone capture, physical speaker interruption, real video OCR tracks, Japanese listener trials, and manual screen-reader listening tests remain open across Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.21/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
