# Desktop D-Bus compatibility patch

The Linux desktop uses Slint, AccessKit, AT-SPI and the file dialog portal.
They currently require zbus 5. This is the MIT-licensed library source from
[zbus 5.19.0](https://crates.io/crates/zbus/5.19.0), with the registry checksum
in [upstream.lock](upstream.lock). The library manifest omits upstream development
targets and dev dependencies. Documentation punctuation and whitespace are normalized.

Version `5.19.0+ut.1` adapts the [upstream fix](https://github.com/z-galaxy/zbus/pull/2251)
for [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html)
to the v5 Serde decoder. In `src/message`, `field_code.rs` distinguishes
reserved zero from future codes and `fields.rs` consumes optional fields
without discarding later known fields. In `header.rs` the v5 flags decoder
retains known bits when extensions are present.

Run `cargo test --locked --manifest-path apps/desktop/Cargo.toml --test dbus_headers`
on Linux. These tests use the same dependency as the desktop and require no bus.
Both production lockfiles receive the normal unfiltered security audit. Since
Cargo treats the patched library as a path dependency, CI also checks its original
registry release for other advisories using the single-package upstream lock.

Once all consumers support a fixed registry version, remove the desktop patch,
workspace exclusion, vendored directory, supplemental audit and packaging copies
of this license. Update the Linux test dependency, regenerate the desktop lockfile
and rerun the header tests, both audits and the desktop release matrix.
