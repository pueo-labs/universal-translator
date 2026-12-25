# Security Policy

## Reporting a Vulnerability

Please report security issues privately using [GitHub Security Advisories](https://github.com/pueo-labs/universal-translator/security/advisories/new) instead of opening a public issue. Include:

- Affected component, version/commit SHA, and platform
- Minimal reproduction input or steps (avoid sending private user documents)
- Impact assessment (parser DoS, sandbox bypass, path confinement escape, prompt/markup injection, or unexpected network activity)

## Supported Versions

Security fixes land on `main` and the latest preview release (`0.1.0-preview.25`).

## Threat Model & Enforcement Boundaries

Universal Translator is designed for local-first translation of untrusted documents and media:

- **Compile-time crate firewall:** All 14 crates in the core workspace link zero HTTP, TLS, or async runtime crates (enforced via `cargo deny check bans licenses` and CI `cargo tree` checks).
- **Out-of-process inference workers:** Inference backends run inside the separate `translator __worker` binary with proxy environment scrubbing, `RLIMIT_CORE = 0`, Linux `seccomp-bpf` socket denial + Landlock LSM filesystem confinement on offline backends, Unix `setpgid`, and Windows Job Object UI + `ActiveProcessLimit = 4` restrictions.
- **Explicit network actions:** HTTPS page import (`Load page` / online lookup) is strictly opt-in, disabled under `--ephemeral`, and gated behind CaMeL document-taint approval after inspecting or loading any local document.
- **Untrusted document limits:** Archive extraction, XML parsing, PDF IR extraction, audio ingestion, preset/glossary loads, and MCP `--allow-root` operations enforce regular-file checks, symlink/traversal refusals, and bounded decompression caps.

See [docs/evaluation-and-security.md](docs/evaluation-and-security.md) for the full threat model, known limits, and open platform sandbox work.
