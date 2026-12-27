# Native OS Bindings (`ut-ffi`)

Universal Translator ships a single, minimal-dependency, zero-egress Rust core exported through a panic-safe C-ABI ([`crates/ut-ffi/include/universal_translator.h`](../crates/ut-ffi/include/universal_translator.h)).

Native platform shells (SwiftUI on macOS/iOS, WinUI 3 / .NET NativeAOT on Windows, Jetpack Compose on Android, and GTK4/C/C++/Zig on Linux) bind directly to this C-ABI with **zero WebView, Electron, Tauri, Python, or Node.js wrappers**. *(The included standalone Slint 1.19 desktop app in [`apps/desktop/`](../apps/desktop/) links the Rust workspace crates directly in pure Rust while sharing the exact same SQLite WAL database, CAS model registry, and isolated worker.)*

## Contents

| Target Platform | Binding | Underlying Library |
| --- | --- | --- |
| Python 3 (zero external deps, `ctypes`) | [`python/universal_translator.py`](python/universal_translator.py) | `ut_ffi.dll` / `libut_ffi.so` / `libut_ffi.dylib` |
| macOS / iOS (SwiftUI) | [`swift/module.modulemap`](swift/module.modulemap), [`swift/UniversalTranslator.swift`](swift/UniversalTranslator.swift) | `libut_ffi.a` / `libut_ffi.dylib` / XCFramework |
| Windows (WinUI 3 / .NET 8–10 NativeAOT) | [`csharp/UniversalTranslator.cs`](csharp/UniversalTranslator.cs) | `ut_ffi.dll` |
| Android (Jetpack Compose / Kotlin via JNA) | [`kotlin/UniversalTranslator.kt`](kotlin/UniversalTranslator.kt) | `libut_ffi.so` (per ABI via `cargo-ndk`, 16 KB aligned) |
| C++20 (header-only RAII facade) | [`cpp/universal_translator.hpp`](cpp/universal_translator.hpp), [`../crates/ut-ffi/include/universal_translator.h`](../crates/ut-ffi/include/universal_translator.h) | `libut_ffi.so` / `libut_ffi.a` / `ut_ffi.dll` |
| C / GTK4 / Zig | [`../crates/ut-ffi/include/universal_translator.h`](../crates/ut-ffi/include/universal_translator.h) | `libut_ffi.so` / `libut_ffi.a` |

## Exported C-ABI Capabilities

- `ut_abi_version()` — integer C-ABI version (`1`) for host runtime negotiation.
- `ut_version_json()` — version, `schema_version`, `abi_version`, and `network_egress: "denied"`.
- `ut_doctor_json(verify_models)` — offline device diagnostics (CPU/RAM, recommended tier, local runtimes, loopback Ollama models, SQLite WAL writability, CAS model packs).
- `ut_configure_worker_exe(path)` — one-time immutable pinning of the out-of-process worker executable at startup.
- `ut_detect_language_json(text)` — pure-Rust script and language detection.
- `ut_discover_text_json(text)` — pure-Rust MDL morphology and statistical script profiling ([`schemas/v1/discovery-text-report.schema.json`](../schemas/v1/discovery-text-report.schema.json)).
- `ut_langpack_verify_json(pack_json, source_text, target_text)` — deterministic MTOB `LanguagePack` coverage/inflection audit ([`schemas/v1/language-pack.schema.json`](../schemas/v1/language-pack.schema.json)).
- `ut_inspect_file_json(path)` — zero-worker structural inspection (including pure-Rust PDF blocker/metadata inspection).
- `ut_translate_file_json(request_json, cancel_handle)` — full document/localization/subtitle/audio translation supporting `formality`, `style_instructions`, `glossary_path`, `revise_from_doc_rev_id`, and `collision`.
- `ut_list_jobs_json(db_path, limit)`, `ut_load_review_rows_json(db_path, doc_rev_id)`, `ut_approve_segment_json(...)`, `ut_export_reviewed_doc_json(...)`.
- `ut_first_contact_benchmark_json(seeds, budget)` — offline pure-Rust BOED/EIG proof.

## Building the Shared / Static Library

```bash
# Desktop dynamic + static library (produces ut_ffi.dll / libut_ffi.dylib / libut_ffi.so + staticlib)
cargo build --release -p ut-ffi -p ut-cli
```

### Cross-Compiling for Mobile Shells

```bash
# iOS (device + simulator static libraries -> XCFramework)
cargo build --release -p ut-ffi --target aarch64-apple-ios
cargo build --release -p ut-ffi --target aarch64-apple-ios-sim
xcodebuild -create-xcframework \
  -library target/aarch64-apple-ios/release/libut_ffi.a -headers crates/ut-ffi/include \
  -library target/aarch64-apple-ios-sim/release/libut_ffi.a -headers crates/ut-ffi/include \
  -output UniversalTranslatorFFI.xcframework

# Android (arm64-v8a + x86_64 shared libraries via cargo-ndk with mandatory 16 KB page alignment)
RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
  cargo ndk -t arm64-v8a -t x86_64 -o app/src/main/jniLibs build --release -p ut-ffi
```

## ABI Contract & Safety Invariants

1. **Zero Panics Across FFI:** Every `ut_*` symbol catches Rust panics with `std::panic::catch_unwind` and returns structured JSON `{"error":{"code":"...","message":"..."}}`.
2. **Symmetric Ownership:**
   - Every non-null `char*` returned by `ut_*` **must** be released via `ut_free_string(ptr)`.
   - Every `UtCancelHandle*` from `ut_cancel_token_new()` **must** be released via `ut_cancel_token_free(handle)`.
3. **Strict UTF-8:** All string inputs and outputs are null-terminated UTF-8 (never platform ANSI/UTF-16), preserving CJK, RTL Arabic/Hebrew, Devanagari, and Unicode file paths intact.
4. **Immediate Cooperative Cancellation:** Calling `ut_cancel_token_cancel(handle)` from any UI thread aborts an active `ut_translate_file_json` job cleanly and terminates the out-of-process worker tree. The C# (`SafeHandleZeroOrMinusOneIsInvalid`), Kotlin (`ReentrantReadWriteLock`), and Swift (`withExtendedLifetime`) wrappers guarantee handle lifetime safety across concurrent cancellation and disposal.
5. **Immutable Worker Binary Pinning:** Desktop shells should call `ut_configure_worker_exe(path)` once at startup pointing to the bundled `translator` CLI binary. Once pinned, local inference stays isolated in a kill-on-close OS child process and per-request `"worker_exe"` overrides are refused (`WORKER_OVERRIDE_DENIED`).
