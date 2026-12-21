Preview 20 turns the desktop app, CLI, and terminal interface into a Pi-inspired Rust agentic harness (`Home`, `Alt+0`) powered by a scoped bitemporal SQLite Temporal Knowledge Graph, a six-state ChatGPT-dot-inspired `CompanionOrb`, Privacy-First & Paranoid zero-logging controls, CaMeL-enforced online lookup gating, and an agentic comedy preparation pipeline. The unsigned archives include the CLI, desktop, and libraries for Windows x64, Apple silicon, Linux x64, and Linux ARM64.

### What changed in Preview 20

- **Rust Agentic Harness, CLI/RPC & Zero-`mio` TUI ([Issue #6](https://github.com/pueo-labs/universal-translator/issues/6), [Agent Harness Guide](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.20/docs/agent-harness.md)):** Added `HarnessRuntime` and append-only branching `SessionTree` (`/tree`, `/fork`, `/compact`, `/check`, `/inspect`, `/contrast`, `/sweep`, `/help`) in `crates/ut-engine/src/harness.rs`, `translator agent` Print (`-p`) / REPL / JSON-RPC (`--rpc`) modes in `crates/ut-cli/src/agent.rs`, and a split-pane pure-ANSI terminal UI (`translator tui`) in `crates/ut-cli/src/tui.rs` without adding any `mio`, `tokio`, HTTP, or TLS dependencies to the core workspace.
- **Scoped Bitemporal SQLite TKG (`crates/ut-store/src/tkg.rs`):** Added `tkg_entities`, `tkg_edges`, and `tkg_profile` tables tracking valid time (`valid_from..valid_to`), monotonic transaction time (`tx_from..tx_to`), non-destructive edge superseding (`superseded_by`), provenance tags, project isolation scopes (`profile`, `project:<id>`, `comedy:<audience>`, `encounter:<partner>`), and `purge_project` cleanup.
- **Desktop Companion Main Screen & `CompanionOrb` (`apps/desktop/src/agent.rs`, `apps/desktop/ui/orb.slint`):** Set **Home** (`Alt+0`) as the default launch view with a six-state procedural orb (`idle`, `listening`, `thinking`, `using_tool`, `awaiting_approval`, `speaking`), `ocean`/`ink`/`amber`/`jade`/`off` presets plus bounded regular-file custom avatar images (`<= 4 MiB`, `<= 1024×1024 px`), reduced-motion support, TKG/Tree drawers, and one-click access to all focused tools while keeping existing CLI task flags pointing at Translate.
- **Privacy-First, Paranoid Zero-Logging & CaMeL Online Gate:** Zero telemetry, faithful non-judgmental translator prompting, Paranoid `--ephemeral` toggle/mode (zero SQLite/JSONL disk writes, buffer zero-fill on `/clear`, online locked off), three-tier Online Settings (`Offline` default, `Ask`, `Allowlist`), and CaMeL `document_tainted` downgrade forcing explicit confirmation cards even on allowlisted hosts.
- **Agentic Comedy Preparation ([Issue #13](https://github.com/pueo-labs/universal-translator/issues/13)):** Added `/comedy brief <audience> :: <premise>` (`prepare_comedy_pipeline`) combining isolated `comedy:<audience>` TKG recall with gated opt-in cultural/slang context (pacing and rhythm only, never copying routines), alongside deterministic `/comedy check` and `/comedy diff`.

Previous changes from Preview 19 remain included: cross-lingual propositional bindings and eight-language modality QA (`twins-dev` `168 / 168`, `twins-sealed` `123 / 168`), open-world Bayesian First Contact (`--bayesian`), and live-captions three-objective Pareto sweeps (`--sweep`).

### Try it

1. Download your archive and `SHA256SUMS.txt`. Compare its SHA-256 against the matching row with `Get-FileHash`, `shasum -a 256`, or `sha256sum`.
2. Extract the whole archive and open `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can also [install for one account](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.20/docs/windows.md).
3. Launch cleanly for the agentic **Home** workspace, run `translator tui --name Kana --avatar ocean` in a terminal, or run offline checks with `translator agent --ephemeral --from auto --to de -p "/check Mara paid 50 euros and Nora paid 80 euros. || Mara zahlte 80 Euro und Nora zahlte 50 Euro."`.

### Known limits

On `twins-sealed.json`, `entity` swaps, `time_swap`, and Dutch `role` swaps remain unblocked (`45 / 168` missed; `3` Spanish restriction false alarms). Continuous microphone capture, physical speaker interruption, real video OCR tracks, Japanese listener trials, and manual screen-reader listening tests remain open across Linux, macOS, and Windows. See the [roadmap](https://github.com/pueo-labs/universal-translator/blob/v0.1.0-preview.20/ROADMAP.md).

### Linux compatibility

Check `getconf GNU_LIBC_VERSION` before downloading. Use glibc 2.39 or newer on x64 and ARM64. The release checks the CLI, desktop, and shared library and runs the x64 archive offline in Ubuntu 24.04 and Debian 13 containers.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
