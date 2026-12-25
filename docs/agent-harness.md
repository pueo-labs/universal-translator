# Agentic Harness, Temporal Memory & Companion Presence

[Overview](../README.md) · [User Guide](guide.md) · [Roadmap](../ROADMAP.md) · [Security & Threat Model](evaluation-and-security.md)

Preview 20 introduces a Pi-inspired Rust agentic harness across the desktop main screen (`Home`, `Alt+0`), CLI (`translator agent`), and split-pane terminal UI (`translator tui`) while keeping all focused views (Documents, Review, Captions & media, Translate, History, Models, Unknown language, Interpret, Help) one click away and preserving existing desktop automation flags.

---

## 1. Architecture & Surfaces

The harness stays synchronously Rust-first inside the zero-HTTP workspace (`ut-store` + `ut-engine` + `ut-cli`), linking zero async runtimes (`tokio`, `mio`) and zero HTTP/TLS client crates in the core 14-crate workspace:

- **Bitemporal Knowledge Graph ([`tkg.rs`](../crates/ut-store/src/tkg.rs)):** Stores learned terms, speaker preferences, comedy cultural context, and user rules in SQLite (`tkg_entities`, `tkg_edges`, `tkg_profile`) with strict isolation scopes (`profile`, `project:<id>`, `comedy:<audience>`, `encounter:<partner>`), valid time (`valid_from..valid_to`), monotonic transaction time (`tx_from..tx_to`), non-destructive edge superseding (`superseded_by`), explicit provenance tags (`user_approved`, `observed`, `partner_confirmed`, `web_untrusted`), and project-level purging.
- **Minimalist Harness Loop ([`harness.rs`](../crates/ut-engine/src/harness.rs)):** Maintains `HarnessRuntime`, an append-only branching `SessionTree` (`/tree`, `/fork <id>`, `/compact`, 4 MiB JSONL cap with symlink refusal), an explicit Rust `ability_registry()`, bounded read-only declarative JSON ability packs (`load_ability_packs`, up to 32 regular non-symlink `.json` files under 64 KiB each, with zero shell/script execution), faithful non-judgmental translator prompting, confirmed non-`web_untrusted` scoped TKG facts passed into `QuickSession::translate_candidate_with_notes` with truthful `tkg_edges_used` / `context_receipt` accounting, and `PendingApproval` confirmation gates.
- **Desktop Main Screen ([`agent.rs`](../apps/desktop/src/agent.rs) · [`orb.slint`](../apps/desktop/ui/orb.slint)):** Opens on **Home** (`Alt+0`) with chat, inline receipt/jump chips, quick launchers to focused tools, a collapsible Memory & Session Tree drawer, a settings panel, and an explicit approval card. Launching with legacy task flags (`--sample`, `--text`, `--attach`, `--mode`, `--open-set`, `--comedy-format`, `--identify`, `--explore`, `--paste-selection`, `--shortcut`) without `--tab` continues to open the Translate composer (`tab = 3`).
- **CLI & JSON-RPC ([`agent.rs`](../crates/ut-cli/src/agent.rs)):** `translator agent` supports single-turn Print mode (`-p "<text>"`), interactive REPL, and line-delimited JSON-RPC (`--rpc` methods: `submit`, `approve`, `state`, `tree`, `quit`, capped at 64 KiB per line and 4,096 requests).
- **Split-Pane Rust TUI ([`tui.rs`](../crates/ut-cli/src/tui.rs)):** `translator tui` renders chat transcript on the left, live pulsing companion glyph + inspector tabs (`Abilities`, `Memory`, `Tree` via `/tab`) on the right, using alternate screen ANSI sequences without `mio` or `tokio`, and sanitizing all model/web output through `sanitize_terminal_text` before drawing.

---

## 2. Companion Identity & `CompanionOrb`

Optionally personalize your companion in **Home → Settings** or via `--name <display_name>` and `--avatar <style>`. When left empty, the UI displays the neutral label **Translator**.

The procedural `CompanionOrb` component draws a soft breathing outer halo and gradient dot reacting solely to the harness's six states:

| Harness State | Desktop Orb Behavior | TUI Dot Glyph |
|---|---|---|
| `idle` | Subtle ambient breath (`0.84..0.90` scale) | `●` / `○` |
| `listening` | Responsive halo reacting to audio level | `●` / `◉` / `◎` |
| `thinking` | Smooth pulse (`0.88..1.00` halo, core pulse) | `●` / `◉` / `◎` |
| `using_tool` | Faster tool-activity pulse | `●` / `◉` / `◎` |
| `awaiting_approval` | Steady warning-amber ring + halo | `◐` |
| `speaking` | Fast vocal cadence pulse | `●` / `◉` / `◎` |

Presets include `ocean` (default), `ink`, `amber`, `jade`, `custom` (regular non-symlink PNG/WebP/JPG image up to 4 MiB and 1024×1024 px framed inside the state ring), and `off` (static ring). Setting **Reduced motion** stops animation while keeping clear status badges.

---

## 3. Privacy-First, Paranoid Zero-Logging & Online Gating

Universal Translator contains **zero telemetry, analytics, or passive tracking**. Translation system instructions explicitly direct local models to translate faithfully and accurately without unsolicited refusal, censorship, or moralizing commentary.

- **Privacy Modes:** `standard` keeps local project SQLite TKG and optional JSONL session trees on disk; `ephemeral` (**Paranoid zero-logging**, `--ephemeral` or UI switch) disables SQLite and JSONL persistence, scrubs in-memory buffers on `/clear`, refuses `/remember` and `/retract` persistence calls, and hard-locks online lookup to `Offline`.
- **Three-Tier Online Access:**
  1. `offline` (default) — refuses all network lookups inside the harness.
  2. `ask` — pauses with `AgentVisualState::AwaitingApproval` and prompts before each public HTTPS lookup.
  3. `allowlist` — permits configured public reference domains (`en.wiktionary.org`, `jisho.org`, `en.wikipedia.org`, `ja.wikipedia.org` by default).
- **CaMeL Document-Taint Enforcement:** Reading or inspecting a local document sets `document_tainted = true` on the harness session. While tainted, `evaluate_online_policy` downgrades even allowlisted domains to `NeedsApproval` so untrusted text inside a user document cannot exfiltrate sensitive strings via unattended lookups.
- **Hardened Fetch Adapter:** When explicitly allowed, CLI/TUI/Desktop resolve public IPv4 addresses only (blocking loopback, link-local, RFC1918, CGNAT, and multicast ranges), forbid custom ports/credentials/redirects, pin `--resolve <host>:443:<ip>` on system `curl`, strip `<script>`/`<style>` tags, cap downloads at 1 MiB (extracted text truncated on UTF-8 boundaries at 16 KiB in CLI/TUI and 40 KiB in page reader), and fence returned excerpts with `[web_untrusted · <url>]`.

---

## 4. Agentic Comedy Research Pipeline & Slash Commands

Use `/comedy brief <audience> :: <premise>` in chat (or CLI/TUI) to assemble a scoped preparation step (`prepare_comedy_pipeline`):

1. **Scoped Memory Recall:** Queries only the matching `comedy:<audience>` bitemporal TKG scope for rhythm notes, cultural context, and past audience feedback.
2. **Opt-In Cultural & Slang Research:** If online mode allows, gates an explicit HTTPS lookup for current idiom/culture notes with a rule that external style guides inform cadence and cultural specificity only — never copying or lifting third-party routines.
3. **Craft & Regression Gates:** Pairs naturally with `/comedy check <path>` and `/comedy diff <before> <after>`.

### Core Slash Commands

| Command | Action |
|---|---|
| `/help` | List all abilities, packs, and session commands |
| `/translate <text>` | Translate using current project glossary, scoped TKG context, and local model |
| `/check <source> \|\| <target>` | Run deterministic QA, polarity, modality, and `BindingMismatch` checks (supports `--from auto`) |
| `/repair <source> \|\| <draft>` | Run bounded `verifier_guided_repair` from deterministic QA counter-evidence without regressions |
| `/discourse <s1> \|\| <t1> ;; <s2> \|\| <t2>` | Check cross-segment entity and `project:<id>` TKG preferred-term consistency |
| `/inspect <path>` | Inspect file structure/hashes locally (marks harness `document_tainted = true`) |
| `/pdf <path>` | Extract coordinate-anchored PDF IR spans/OCR flags locally (marks `document_tainted = true`) |
| `/comedy check <path>` · `/comedy diff <a> <b>` · `/comedy brief <aud> :: <premise>` | Offline craft checks, beat/audio diffs, and scoped preparation briefs |
| `/sweep [passes.json]` · `/contrast [study.json]` | Live-captions Pareto sweep and open-world Bayesian contrast summary |
| `/remember <s> \| <p> \| <o>` · `/memory [query]` · `/history <s>` · `/retract <id>` | Manage scoped bitemporal TKG facts |
| `/tree` · `/fork <node_id>` · `/compact` · `/clear` | Inspect, branch, compact, or wipe the conversation tree |
| `/profile [name]` · `/avatar <style>` · `/privacy <standard\|ephemeral>` · `/online <offline\|ask\|allowlist>` | Configure identity, orb style, privacy mode, and online policy |
| `/lookup <https://url or term>` | Explicit public HTTPS lookup subject to Privacy & CaMeL taint policy |

```sh
# Offline paranoid zero-logging check in CLI Print mode
translator agent --ephemeral --from en --to de -p "/check Mara paid 50 euros and Nora paid 80 euros. || Mara zahlte 80 Euro und Nora zahlte 50 Euro."

# Split-pane Rust TUI with named persona and ask-before-online policy
translator tui --name Kana --avatar jade --allow-online ask

# Headless JSON-RPC session
translator agent --rpc --ephemeral
```
