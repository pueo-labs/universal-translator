**Universal Translator v1.1.0** adds local service transports, reproducible run manifests, SDKs and new ways to review speech and research evidence. The C ABI stays at version 1.

### What changed since v1.0.0

- **Linux desktop.** The D-Bus client includes a [backport for RUSTSEC-2026-0724](https://github.com/pueo-labs/universal-translator/blob/v1.1.0/apps/desktop/vendor/zbus/BACKPORT.md). Optional header extensions now preserve the connection.
- **Local service.** Run `translator serve --self-test --json` or connect over stdio, a private Unix socket, a Windows named pipe or explicitly enabled loopback HTTP. The operator selects the backend. Retries are scoped to a project and method. Requests over 64 KiB are rejected.
- **Integration.** The archives include machine-readable schemas, OpenAPI, the Python ctypes client, a C++20 wrapper and the shared library. Use `translator manifest create` to record binary, source, output and optional model, pack and receipt hashes.
- **Desktop.** Repeat any translated turn with an installed voice. A new turn keeps a correction attached to its original row. Corrected text stays marked in the saved transcript. Selection previews check the original project and language settings before handoff or replacement.
- **Research and rehearsal.** Prepare balanced, anonymous three-way listening comparisons. Inspect digest-pinned local audio or glyph crops without assigning meanings. First Contact accepts a skipped demonstration without requiring invented words. CLDF and ELAN exports retain more evidence about rejected and corrected observations. CoNLL-U, TEI and JSONL commands support local data exchange.

Read the [quick start](https://github.com/pueo-labs/universal-translator/blob/v1.1.0/README.md#quick-start), [service guide](https://github.com/pueo-labs/universal-translator/blob/v1.1.0/docs/local-service.md) and [remaining qualification work](https://github.com/pueo-labs/universal-translator/blob/v1.1.0/ROADMAP.md).

### Install and verify

1. Download the archive for your platform and `SHA256SUMS.txt`. Verify the digest with `Get-FileHash`, `sha256sum` or `shasum -a 256`. Archives are unsigned.
2. Extract the whole archive and run `bin/ut-desktop` or `bin/ut-desktop.exe`. Windows users can [add a shortcut](https://github.com/pueo-labs/universal-translator/blob/v1.1.0/docs/windows.md).
3. Run `bin/translator doctor --json` to check local dependencies. Translation weights and voice packs are separate. The default service backend is a synthetic demo.

### Limits

The service handles one request at a time. Use it with trusted local clients. Project names scope retries and provide no authentication. Physical audio, live assistive technology, listener comparisons, independent human language exchanges and film evidence still need separate qualification.

### Linux compatibility

Check your glibc version with getconf GNU_LIBC_VERSION before downloading. Linux x64 and ARM64 require glibc 2.39 or newer. The release workflow checks the CLI, desktop and shared library against this ceiling. It exercises the same x64 archive in Ubuntu 24.04 and Debian 13 containers with networking disabled, including a headless caption correction and WebVTT export.

For an older Linux installation, extract the **Source code** archive for this tag and build with Rust and Cargo:

```sh
cargo build --locked --release -p ut-cli
./target/release/translator --version
```
