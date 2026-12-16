# Native OS Bindings (`ut-ffi`)

Universal Translator ships a single, minimal-dependency, zero-egress Rust core exported through a panic-safe C-ABI ([`crates/ut-ffi/include/universal_translator.h`](../crates/ut-ffi/include/universal_translator.h)).

Native platform shells (SwiftUI on macOS/iOS, WinUI 3 / .NET NativeAOT on Windows, Jetpack Compose on Android, GTK4 on Linux, and our included standalone Slint desktop app in [`apps/desktop/`](../apps/desktop/)) bind directly to this C-ABI with **zero WebView, Electron, Tauri, Python, or Node.js wrappers**.

## Contents

| Target Platform | Binding | Underlying Library |
| --- | --- | --- |
| macOS / iOS (SwiftUI) | [`swift/module.modulemap`](swift/module.modulemap), [`swift/UniversalTranslator.swift`](swift/UniversalTranslator.swift) | `libut_ffi.a` / `libut_ffi.dylib` / XCFramework |
| Windows (WinUI 3 / .NET 8–10 NativeAOT) | [`csharp/UniversalTranslator.cs`](csharp/UniversalTranslator.cs) | `ut_ffi.dll` |
| Android (Jetpack Compose / Kotlin) | [`kotlin/UniversalTranslator.kt`](kotlin/UniversalTranslator.kt) | `libut_ffi.so` (per ABI via `cargo-ndk`) |
| C / C++ / GTK4 / Zig | [`../crates/ut-ffi/include/universal_translator.h`](../crates/ut-ffi/include/universal_translator.h) | `libut_ffi.so` / `libut_ffi.a` |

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

# Android (arm64-v8a + x86_64 shared libraries via cargo-ndk)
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
