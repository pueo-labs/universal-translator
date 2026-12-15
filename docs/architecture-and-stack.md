# Language Stack, Minimal Dependencies & Cross-Platform Native Architecture

Reviewed 2026-12-15. This document evaluates the language stack, UI architecture, shared engine design, and packaging strategy for Universal Translator across its full trajectory: **CLI first → native desktop apps (macOS, Windows, Linux) → eventual mobile apps (iOS, Android)**, with two hard engineering constraints:

1. **No web wrappers:** no Electron, no Tauri/WebView, no bundled browser runtime.
2. **Minimal, auditable dependencies:** no Python, Node, or JVM runtime; small core crate tree; zero ambient networking in translation code.

---

## 1. Core Engine Language Verdict: Rust (With Militant Crate Hygiene)

Universal Translator's shared core must parse untrusted archives, XML, and audio files locally; interoperate with C/C++ or OS-native ML runtimes (`llama.cpp`, `whisper.cpp`, ONNX Runtime, Metal/MLX, Vulkan/LiteRT); compile to a single static CLI binary; and later bridge cleanly into macOS, Windows, Linux, iOS, and Android UIs.

| Criterion | Rust | Zig | C++20/23 | Swift (6.3–6.4) | Go |
|---|---|---|---|---|---|
| **Memory safety on untrusted ZIP/XML/audio** | Compile-time guaranteed; pure-Rust parsers | Manual memory (no borrow checker) | Unsafe (#1 doc/media exploit class) | Safe (ARC + strict concurrency) | Memory safe (GC) |
| **CLI runtime & footprint** | Zero runtime; ~3–10 MB static binary | Zero runtime; ~1–4 MB static binary | Minimal CRT; ~2–8 MB | Heavy off-Apple: `libSwiftCore` + `Foundation`/ICU ≈ 30–40+ MB | Zero external runtime (~5–15 MB pure Go) |
| **Minimal-dependency discipline** | Good *only if enforced* (~40–60 core crates); sprawl risk if careless | Smallest stdlib footprint, but thin ecosystem pushes back to C libs | Poor (CMake/vcpkg/Conan friction across 5 OSes) | Weak off-Apple (~25% of package index builds on Android) | Strong stdlib until C++ ML enters |
| **C/C++ ML interop** | Strong via isolated sidecar or C ABI (`ort`, `whisper-rs`) | Best (`zig cc`, `@cImport`) | Best (native linking) | Good C++ interop, weak non-Apple GPU builds | Poor (CGo breaks cross-compile; GC fights multi-GB `mmap` weights) |
| **5-OS cross-compilation** | Tier 1 desktop + Tier 2 iOS/Android (`cargo-ndk`) | Good cross-compile, **pre-1.0 language churn** | Heavy across MSVC/Xcode/NDK/Linux | Official Android SDK (Swift 6.3, Mar 2026); Windows still rough | Easy pure Go; painful with `CGO_ENABLED=1` |
| **FFI bridge to native UIs** | Best in class (`UniFFI`, `Diplomat`, `cbindgen`) | Manual C ABI only | Manual C ABI / ObjC++ / JNI | Strong Apple native; weak Windows/Linux FFI | Weak (`gomobile` limited) |
| **Decision** | **Selected for shared core + CLI** | Rejected (pre-1.0 churn + unsafe parsers) | Rejected (memory safety + 5-OS build cost) | Keep for Apple UI & ML shell only | Rejected (CGo + GC vs local LLMs) |

### Why Rust wins — and the trap to avoid

- **Security & licensing:** Pure-Rust crates (`zip`, `roxmltree`, `quick-xml`, `symphonia`, `rubato`, `hound`) cover OOXML and core audio parsing without C memory-corruption bugs or LGPL static-linking problems (critical for iOS App Store distribution later). Memory safety does *not* eliminate algorithmic DoS (e.g., `quick-xml` advisories [RUSTSEC-2026-0194](https://rustsec.org/advisories/RUSTSEC-2026-0194.html) and [RUSTSEC-2026-0195](https://rustsec.org/advisories/RUSTSEC-2026-0195.html)), so bounded reads and quotas remain mandatory.
- **Avoid Rust dependency sprawl:** Default Rust stacks (`tokio` + `reqwest` + `wgpu` + derive-heavy macros) quietly pull 300–600+ transitive crates. Keep `ut-core`, `ut-ooxml`, `ut-store`, `ut-engine`, and `ut-cli` **synchronous with `std::thread` + channels + `AtomicBool` cancel tokens** (zero `tokio` in the core), disable default features where noisy, and enforce crate bans in CI with `cargo-deny` / `cargo tree`.
- **Why not Zig, Swift, C++, or Go:**
  - **Zig** underwent breaking stdlib changes across 0.14 → 0.15 ("Writergate") → 0.16, and lacks borrow-checked memory safety for untrusted document/audio parsing.
  - **Swift** shipped an official Android SDK in Swift 6.3 (March 2026), but still carries a 30–40+ MB runtime/ICU tax off Apple platforms and fragile Windows static tooling.
  - **Go** is ill-suited for C++ ML engines — even [Ollama](https://github.com/ollama/ollama) spawns an external C++ `llama-server` subprocess to escape CGo cross-compilation pain and GC friction against multi-GB `mmap` model weights.

---

## 2. Native UI Layer: Desktop (macOS/Windows/Linux) → Mobile (iOS/Android)

### The Translator UI Litmus Test

Universal Translator is not a simple settings dashboard. Any chosen UI layer must pass **five non-negotiable gates**:

1. **RTL & Bidirectional text editing:** Mixed Arabic/Hebrew + LTR numbers/URLs/tag pills (`"تقرير Q4 2026 بقيمة 1,250 USD مع رابط {1}"`) with accurate cursor movement and selection.
2. **Complex scripts & IME composition:** Devanagari conjuncts, unspaced Thai wrapping, and Japanese/Chinese/Korean IME candidate windows positioned cleanly at the caret on HiDPI displays.
3. **Screen-reader accessibility & keyboard parity:** VoiceOver (macOS/iOS), NVDA/Narrator UIA (Windows), Orca AT-SPI (Linux), and TalkBack (Android).
4. **Data-dense review surfaces:** Virtualized multi-thousand-row side-by-side segment tables with inline protected tag pills, diff highlights, audio waveform scrubbing, and overflow previews.
5. **Native OS ergonomics & low footprint:** Drag-and-drop, native file pickers, zero WebView/JVM tax, and later iOS Share Extensions / Android Share Intents & SAF.

### The "Minimal Dependencies Paradox" in Rust GUIs

A pure-Rust custom-drawn GUI does **not** mean minimal dependencies — usually the opposite:
- **OS-native shells** (SwiftUI on macOS/iOS, GTK4 on Linux, Jetpack Compose on Android) bundle **zero** rendering engine, text shaper, or accessibility bridge because the OS already provides CoreText/Metal/VoiceOver, Pango/HarfBuzz/AT-SPI, or Android Text/TalkBack.
- **Custom-drawn Rust GUIs** (`Slint`, `GPUI`, `iced`, `egui`, `Xilem`) must ship their own GPU renderer (`wgpu`/`femtovg`/Skia), windowing (`winit`), font discovery (`fontique`/`fontdb`), OpenType shaper (`Parley`/`cosmic-text`/`HarfRust`), and accessibility bridge (`AccessKit`), pulling 250–600+ transitive crates and still hitting edge cases in multi-line BiDi caret editing and screen-reader text ranges.

### 5-OS Native UI Comparison (Late 2026 Ground Truth)

| Architecture / Toolkit | Desktop (macOS/Win/Linux) | Mobile (iOS/Android) | RTL/BiDi & CJK IME | Screen Readers | Footprint & Deps | Licensing | Verdict |
|---|---|---|---|---|---|---|---|
| **Pattern 1: Rust Core + `UniFFI` + Thin Native OS Shells** (SwiftUI macOS+iOS, GTK4/libadwaita Linux, WinUI 3 NativeAOT Win, Compose Android) | 100% native on all 3 | 100% native on both (**SwiftUI shared macOS+iOS**) | **100% native** | **100% native** (VoiceOver, UIA, AT-SPI, TalkBack) | Smallest on macOS/iOS/Linux (OS libs); WinUI 3 NativeAOT ~25–30 MB (~50–80 MB self-contained) | MIT/Apache core + OS SDKs (**zero risk**) | **Recommended Primary Path** (ship OS shells sequentially) |
| **Pattern 2a: `Slint`** (`1.14`–`1.18`, `winit` + `femtovg` + `Parley`) | Stable all 3 (`DropArea` + shortcuts in `1.16`–`1.17`) | **Stable iOS & Android** | Parley + HarfRust shapes well; **mixed-BiDi cursor nav & RTL mirroring WIP** | Desktop AccessKit solid; mobile deep text a11y maturing | **3–12 MB** binary, ~30–50 MB idle RSS (avoid Skia feature!) | **Triple:** GPLv3 / Royalty-Free (attribution required, desktop+mobile) / Commercial | **Wave 2 Spike Candidate #1** (only viable pure-Rust 5-OS UI) |
| **Pattern 2b: `GPUI`** (`zed-industries/gpui` `0.3.0`) | Stable all 3 (built-in file drop + native dialogs) | Experimental community ports only | IME ok; **upstream RTL/BiDi editing still open** (`zed#31102`, `#49667`) | AccessKit `0.24` wired in | **15–25+ MB**, ~60–100+ MB idle RSS, heaviest crate graph | Apache-2.0 | **Wave 2 Spike Candidate #2** (desktop-only; verify RTL & dep cost) |
| **Pattern 2c: `iced`** (`0.14`) | Stable all 3 (IME + `table` added in `0.14`) | **Unsupported** (non-goal) | `cosmic-text` + IME; RTL editing incomplete (`#250`, `#1454`) | **Missing upstream** (`iced#552` still open; only in `pop-os/iced` fork) | 9–18 MB, ~40–70 MB RSS (`wgpu`) | MIT | **Blocked** unless `#552` merges (and still desktop-only) |
| **Pattern 2d: `egui` / `eframe`** | Stable all 3 | Basic | **Disqualifying:** broken Arabic/Devanagari shaping & caret (`#1016`, `#3378`, `#8576`) | Mature AccessKit desktop | Leanest Rust GUI (8–15 MB) | MIT / Apache-2.0 | **Disqualified** (internal debug tools only) |
| **Pattern 2e: `Xilem` / `Masonry`** | Alpha / churning | Early Android | Best Rust text stack (`Parley` + `ICU4X`) | First-class AccessKit | Heavy (`Vello` + `wgpu`) | Apache-2.0 | **Too early** (watch for later waves) |
| **Pattern 2f: `Floem` / `Dioxus Blitz`** | Early / alpha | No / alpha | Brittle IME / alpha editing | `Floem#8` missing a11y | Heavy (`Stylo`+`Vello` for Blitz) | MIT / Apache-2.0 | **Disqualified** |
| **Pattern 3a: `Flutter (Impeller)` + `flutter_rust_bridge`** | Stable all 3 (AOT native, **not** WebView) | **Best-in-class** iOS & Android | Strong HarfBuzz/BiDi & IME | Strong mobile Semantics; audit desktop grids | Heavy (~15–25 MB engine, ~40–70 MB idle RAM, adds Dart) | BSD-3 (App Store safe) | **Only battle-tested 5-OS single-UI fallback** if thin native shells exceed team bandwidth |
| **Pattern 3b: `Qt 6` / `CXX-Qt`** | Mature all 3 | Non-native mobile | Mature | Mature | Very heavy (30–80+ MB C++/QML) | **LGPLv3 iOS static-link trap** (forces commercial license) | **Disqualified** |
| **Pattern 3c: `Compose Multiplatform`** | Stable (**bundles JVM!**) | Stable iOS + native Android | Strong | Strong | ~50–80+ MB JVM + Skiko on desktop | Apache-2.0 | **Disqualified** (JVM runtime on desktop) |
| **Web Wrappers (`Tauri 2` / `Electron`)** | WebView/Chromium | N/A | Browser native | Browser native | 50–150+ MB RAM + Linux WebKitGTK/NVIDIA DMABUF crashes | MIT / Apache-2.0 | **Excluded by boundary** |

### Real-World Precedents & Decision Strategy

- **Thin native shells over a shared core work — when shipped sequentially:** [Element X](https://github.com/matrix-org/matrix-rust-sdk) (`Rust + UniFFI → SwiftUI + Compose`) and [Signal](https://github.com/signalapp/libsignal) prove the architecture on mobile; [Ghostty](https://ghostty.org/) (`Zig core → SwiftUI macOS + GTK4 Linux`) proves it on desktop *and* demonstrates the bandwidth caveat (even Ghostty left Windows to community ports rather than maintaining three native desktop shells at once).
- **Do NOT commit to a UI toolkit in Wave 0–1.** Ship the headless Rust CLI and core engine first, then run a **1-week Wave 2 UI Bake-Off** comparing **Pattern 1 (Thin Native OS Shell via `UniFFI`, starting with the primary desktop OS)** against **`Slint` (`femtovg` + `Parley`)** (and optionally `GPUI` if desktop-only Apache-2.0 matters more than mobile).
- **Licensing check before prototyping `Slint`:** Slint's triple license requires either GPLv3 copyleft, the Royalty-Free tier (visible `AboutSlint` attribution in desktop/mobile apps), or a paid commercial license. Resolve project licensing expectations before investing spike time.

### Wave 2 Pre-Commitment 6-Test Gauntlet

Any candidate UI toolkit or native shell must pass all 6 tests before Wave 2 implementation starts:

1. **OS File Drop & Native Picker:** Multi-file drop with non-ASCII names (`四半期計画_العربية.pptx`) plus keyboard-only native file dialog (`rfd` using XDG Desktop Portal on Linux/Wayland so `libgtk` is not linked).
2. **End-to-End Screen Reader Flow:** Complete keyboard-only run with VoiceOver (macOS), NVDA (Windows), and Orca (Linux): select file → pick target → watch progress → cancel/retry → jump from warning to segment → edit target → export → open output folder. Verify active segment editing announces typed text and caret moves cleanly.
3. **Multilingual Complex Script & IME Torture:** Render *and edit* mixed Arabic BiDi + digits + `{1}` placeholder pill, Devanagari conjuncts (`"प्रस्तुति और संपादन"`), unspaced Thai wrapping, and Japanese/Chinese IME composition at HiDPI scaling.
4. **5,000-Row Virtualized Segment Table:** Variable-height rows, non-editable inline tag pills, overflow badges, filtering, smooth scrolling without focus/state loss, < 30 MB delta.
5. **Custom Media Surfaces:** Scrubbable 10-minute audio waveform with keyboard seek equivalents and a slide overflow bounding-box preview, with **0% idle CPU**.
6. **Footprint & Dependency Audit:** `cargo tree` count, stripped release binary (< 25 MB target), idle RSS (< 70 MB, prefer < 50 MB), compile time, and license review.

---

## 3. Shared Rust Engine Architecture & Workspace Firewall

```text
universal-translator/
├── crates/
│   ├── ut-core/       # Pure sync Rust: domain IR (XLIFF 2.2 semantics), SegmentId, JobId (UUIDv7),
│   │                  #   glossary/DNT, deterministic QA checks, receipt schema v1, CancelToken.
│   │                  #   ZERO async runtime, ZERO HTTP/TLS, ZERO UI, ZERO ML SDKs.
│   ├── ut-ooxml/      # Bounded ZIP + roxmltree/quick-xml surgical DOCX/PPTX/XLSX round-trip.
│   ├── ut-audio/      # Wave 3: symphonia + rubato + hound, Silero VAD, SRT/WebVTT timing.
│   ├── ut-store/      # SQLite WAL job journal, segment cache, project glossary/TM, atomic staging.
│   ├── ut-model-ipc/  # Length-prefixed NDJSON stdio / UDS / named-pipe protocol & worker supervisor.
│   ├── ut-worker/     # Out-of-process inference adapter (fake Wave 0, llama.cpp, whisper.cpp).
│   │                  #   ZERO networking crates — cannot exfiltrate by construction.
│   ├── ut-registry/   # Local CAS model store (blobs/sha256, manifests/). Optional `fetch` feature
│   │                  #   (ureq + rustls) compiled ONLY into explicit `models install`.
│   ├── ut-review/     # Wave 5: 4-tier revision alignment, diffing, dependency invalidation.
│   ├── ut-engine/     # Thin orchestrator wiring store + formats + worker + progress events.
│   ├── ut-cli/        # `translator` binary (plain + `--json`, hidden `__worker` multi-call mode).
│   └── ut-ffi/        # Added Wave 2+: UniFFI (`#[uniffi::export]`) / C-ABI boundary for native shells.
└── apps/              # Added Wave 2+ (fully decoupled from CLI):
    ├── apple/         # SwiftUI (shared macOS + iOS) + optional MLX / Apple Translation backend
    ├── linux/         # GTK4 + libadwaita (or qualified Rust UI)
    ├── windows/       # WinUI 3 NativeAOT (or qualified Rust UI)
    └── android/       # Later: Kotlin + Jetpack Compose + WorkManager/FGS + LiteRT/llama.cpp
```

### Five Day-1 Boundary Rules (Protect CLI Minimalism AND Keep Mobile Open)

1. **Compile-time zero-network firewall:** CI runs `cargo deny check bans` and `cargo tree -p ut-core -p ut-ooxml -p ut-worker` asserting **zero** HTTP/TLS/socket crates (`reqwest`, `hyper`, `ureq`, `rustls`, `native-tls`, `tokio/net`). Only explicit `translator models install` links minimal `ureq` + `rustls`.
2. **Stream/Reader I/O abstraction:** `ut-ooxml` and `ut-audio` accept `Read + Seek` / `Write` (not just filesystem paths) so Android Storage Access Framework (SAF) file descriptors and iOS security-scoped URLs work cleanly later.
3. **Backend inversion via trait (`TranslationBackend` / `AsrBackend`):** The host shell can inject a platform-native backend via FFI callback (e.g., Apple `TranslationSession` or `MLX Swift` on iOS/macOS; LiteRT/QNN/Vulkan on Android; out-of-process `llama.cpp` worker on desktop) while reusing 100% of `ut-core`'s inline tag protection, glossary QA, overflow checks, and receipt schema.
4. **Single SQLite WAL store for CLI + Desktop parity:** Use `rusqlite` (bundled), `PRAGMA journal_mode = WAL`, `PRAGMA synchronous = NORMAL`, `PRAGMA foreign_keys = ON`, `busy_timeout = 5000ms`, and **always** `BEGIN IMMEDIATE` for write transactions (`TransactionBehavior::Immediate`) so concurrent CLI and Desktop processes queue cleanly instead of hitting `SQLITE_BUSY_SNAPSHOT`.
5. **Out-of-process inference worker (`translator __worker`):** Never link `llama.cpp` or `whisper.cpp` in-process into the CLI/Desktop UI:
   - **Crash & OOM isolation:** A C++ segfault, GPU driver fault, or parser bug kills only the worker; UI/CLI preserves completed segments in SQLite and surfaces actionable recovery.
   - **Hard cancellation & 100% memory reclamation:** Graceful cancel token (500 ms) → OS kill; idle exit returns 100% of multi-GB RAM/VRAM to the OS.
   - **Zero orphan processes:** Windows **Job Object** (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), Linux `PR_SET_PDEATHSIG` (spawned from a dedicated supervisor thread + `getppid()` check), and macOS/universal stdin pipe EOF self-exit.
   - **Zero TCP ports:** Communicate over anonymous stdin/stdout pipes (or Unix domain sockets / Windows named pipes) — no localhost port conflicts, no firewall prompts, no browser CSRF/DNS-rebinding surface.

### Atomic Output & Windows Office Lock Recovery

- Stage translated files in the **same directory** as the final destination (`.Quarterly plan.de.docx.ut-tmp.<job_id>`), never `/tmp` or `%TEMP%` (avoids cross-device `EXDEV` non-atomic fallback).
- Verify ZIP/XML integrity on the staged file, `sync_all()`, then commit atomically according to collision policy:
  - `fail` (explicit `--out` default): Unix `hard_link` + `unlink` (`EEXIST`); Windows `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` (`ERROR_ALREADY_EXISTS`).
  - `next-available` (desktop drop default): atomic non-clobbering loop (`Quarterly plan.de (2).docx`).
  - `overwrite`: explicit confirmation / `--overwrite` only.
- **Windows open-file lock recovery:** When Word/PowerPoint holds `Quarterly plan.de.docx` open (`ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION`), retry 3× (100/250/500 ms) for transient antivirus/OneDrive scans. If still locked, **keep the finished `.ut-tmp` file**, record `state = awaiting_output_commit` in SQLite, and return structured `OUTPUT_FILE_LOCKED` (CLI exit code `5`; Desktop banner with **Retry Save** / **Save As New Copy** without re-translating).

---

## 4. Mobile Realities That Affect Core Design Today

When iOS and Android are added in a later wave, five OS rules matter directly to the core boundary designed now:

1. **iOS Jetsam hard RAM ceiling:** Even 8 GB iPhones with `increased-memory-limit` only give apps ~3.5–4.5 GB before `SIGKILL`. Mobile relies on 1B–4B quantized models (`llama.cpp` Metal or [MLX Swift](https://github.com/ml-explore/mlx-swift)) or zero-RAM OS backends ([Apple Translation framework](https://developer.apple.com/documentation/translation) on iOS 18+/macOS 15+; optional [Apple Foundation Models](https://developer.apple.com/documentation/foundationmodels) on iOS 26+ noting its 4,096-token combined window and strict guardrail refusals).
2. **iOS Share Extension ~120 MB cap:** The core must support a zero-ML **inspect + enqueue** mode so a Share Extension copies the file to an App Group container, writes a queued job to SQLite, and hands off execution to the main app.
3. **Android 2025–2026 NDK constraints:** NNAPI is deprecated (Android 15+); target `llama.cpp` (NEON/Vulkan/OpenCL), Google LiteRT-LM, or ExecuTorch + QNN. Native `.so` builds must use **16 KB page alignment** (`-Wl,-z,max-page-size=16384`) for Play Store compliance and `mmap` weights rather than heap-loading.
4. **Background execution caps:** iOS kills standard background tasks in ~30 s (use `BGProcessingTask` / iOS 26 `BGContinuedProcessingTask`); Android requires `WorkManager` for explicit model installs and a `Foreground Service` (`dataSync`/`mediaProcessing`) for active jobs. Segment-level SQLite checkpointing makes suspend/resume automatic across CLI, Desktop, and Mobile.
5. **App Store static-linking hygiene:** Avoiding LGPL/GPL C libraries in the core (pure-Rust audio via `symphonia`, no Qt/FFmpeg linking) prevents iOS App Store compliance blockers.

---

## 5. Offline-First Packaging, Model Packs & Host Integration

### Native Packaging & Signing

| Platform | Package Formats | Signing & Trust | Key Pitfalls |
|---|---|---|---|
| **macOS** | `.app` in `.dmg` (+ bundled `translator` CLI helper) | Developer ID inside-out `codesign --options runtime --timestamp` → `xcrun notarytool` → **`xcrun stapler staple`** | Stapling is mandatory for offline Gatekeeper checks. Separate `arm64`/`x86_64` DMGs avoid universal binary bloat when GPU backends differ. |
| **Windows** | WiX v4+ `.msi` (Desktop + CLI PATH) or NSIS `.exe` | **Azure Artifact Signing** (inside-out: `.exe`/`.dll` then `.msi`, RFC 3161 timestamp) | SmartScreen reputation builds over early releases even when signed; test clean-VM installs early. |
| **Linux** | `.deb`, `.rpm`, `AppImage` (portable), optional `Flatpak` | GPG-signed repos + `SHA256SUMS` + Sigstore/minisign | Flatpak without `--share=network` enforces kernel-level offline isolation, *but* isolates `$XDG_DATA_HOME` (trapping multi-GB models) and requires `xdg-desktop-portal` (`rfd`). |

**No silent auto-updaters:** Disable background update polling in packagers (`cargo-packager-updater`, etc.) to honor zero unintended network traffic.

### Content-Addressed Local Model Pack Registry

Store installed models under standard user data directories (`UT_MODEL_DIR` overrideable for external drives):

```text
models/
├── blobs/sha256/<64-hex>               # Immutable, read-only after SHA-256 verification
├── manifests/<pack-id>/<ver>.json      # Pinned files[], sha256, bytes, SPDX license, langs, min_ram
├── staging/<sha256>.part               # Resumable download temp (explicit `models install` only)
└── registry.lock                       # Advisory lock during install/verify/gc
```

- Missing model during `translate`/`transcribe` returns structured `MODEL_NOT_INSTALLED` (CLI exit code `3`) with exact `translator models install <id>` or air-gapped `translator models import <dir>` instructions — **never** an implicit download.
- Explicit installs pre-check free disk space (`>= disk_bytes * 1.15 + 512 MiB`), resume via HTTP `Range`/`If-Range`, verify full SHA-256 before atomic commit, and support `models verify` and `models remove` (refusing to delete blobs locked by active jobs).

### Host & Agent Integration Boundaries

- **Tier 1 (Default):** Stable CLI with `--json` (`schema_version: 1`) and deterministic exit codes (`0` ok, `1` internal, `2` usage, `3` missing model, `4` unsupported/refused file, `5` output collision/locked, `6` QA threshold, `130` cancelled).
- **Tier 2 (Portable Agent Teaching):** A small `SKILL.md` teaching host agents `translator inspect --json` → `translator translate --json` → receipt inspection. Zero resident daemon, zero extra dependencies, explicitly forbidding `--overwrite` and unattended model downloads.
- **Tier 3 (Opt-In Named MCP Hosts Only):** Thin `stdio`-only wrapper (`translator mcp --allow-dir <canon-dir>`) enforcing canonical path confinement (`std::fs::canonicalize`), non-clobbering outputs, and omitting `models install`/`remove` or network tools.

---

## References

- Rust Platform Support: https://doc.rust-lang.org/rustc/platform-support.html
- Mozilla UniFFI & Diplomat: https://github.com/mozilla/uniffi-rs | https://github.com/rust-diplomat/diplomat
- Slint (`1.14`–`1.18` changelog & licensing): https://slint.dev/ | https://github.com/slint-ui/slint
- GPUI (`zed-industries/gpui`) & RTL/a11y tracking: https://github.com/zed-industries/gpui | https://github.com/zed-industries/zed/issues/31102
- AccessKit & Linebender (`Parley`/`Xilem`): https://accesskit.dev/ | https://linebender.org/
- `iced` (`#552` AccessKit) & `egui` (`#1016`/`#8576` BiDi): https://github.com/iced-rs/iced/issues/552 | https://github.com/emilk/egui/issues/1016
- Native dialogs (`rfd`) & Linux portals (`ashpd`): https://docs.rs/rfd | https://github.com/bilelmoussaoui/ashpd
- Mobile frameworks & precedents: https://developer.apple.com/documentation/translation | https://developer.apple.com/documentation/foundationmodels | https://github.com/ml-explore/mlx-swift | https://github.com/matrix-org/matrix-rust-sdk | https://ghostty.org/
- `quick-xml` DoS advisories: https://rustsec.org/advisories/RUSTSEC-2026-0194.html | https://rustsec.org/advisories/RUSTSEC-2026-0195.html
