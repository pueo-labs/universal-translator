#!/usr/bin/env bash
# Linux x64 only. Never install build tools or replace libc on a tester's machine.
set -euo pipefail
[[ $(uname -m) == x86_64 ]]
ubuntu=ubuntu:24.04@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a
debian=debian:13-slim@sha256:110eb7328fd5fe79e6ffe98b9049db1d444f645f6978f5b3575aefdf998d4dea
engine=
for candidate in docker podman; do
  if "$candidate" info >/dev/null 2>&1; then engine=$candidate; break; fi
done
[[ -n $engine ]] || { echo "Linux x64 release check needs Docker or Podman on this runner." >&2; exit 1; }
user=(--user "$(id -u):$(id -g)")
if [[ $engine == podman ]]; then user+=(--userns=keep-id); fi
make_image() {
  local base=$1 packages=$2
  echo "Base $base" >&2
  "$engine" build -q - <<EOF
FROM $base
# The private accessibility bus needs a passwd entry for the runtime UID.
RUN getent passwd $(id -u) >/dev/null || echo "utrunner:x:$(id -u):$(id -g)::/tmp:/bin/sh" >> /etc/passwd
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends $packages
EOF
}

if [[ ${1:-} == build ]]; then
  image=$(make_image "$ubuntu" "ca-certificates build-essential pkg-config libxkbcommon-dev libfontconfig1-dev libgtk-3-dev libwayland-dev libgl-dev libegl-dev libx11-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-render0-dev libxcursor-dev libxrandr-dev libxi-dev")
  # Keep build writes in the container even on runners with remapped user IDs.
  # stdout carries only the four package files, diagnostics go to stderr.
  mkdir -p target/release
  "$engine" run --rm "${user[@]}" -v "$PWD:/src:ro" \
    -v "$(rustc --print sysroot):/rust:ro" -w /src -e HOME=/tmp -e CARGO_TARGET_DIR=/tmp/build "$image" bash -euc '
      export PATH="/rust/bin:$PATH"
      {
        getconf GNU_LIBC_VERSION
        rustc -Vv
        dpkg-query -W libc6 libc6-dev libstdc++6
        cargo build --release --locked -p ut-cli -p ut-ffi
        cargo build --release --locked --manifest-path apps/desktop/Cargo.toml
        bash scripts/check-glibc.sh 2.39 /tmp/build/release/translator /tmp/build/release/ut-desktop /tmp/build/release/libut_ffi.so
      } >&2
      tar -C /tmp/build/release -cf - translator ut-desktop libut_ffi.so libut_ffi.a
    ' | tar -C target/release -xf - translator ut-desktop libut_ffi.so libut_ffi.a
  exit 0
fi

[[ ${1:-} == verify && -f ${2:-} ]] || { echo "Use build or verify ARCHIVE" >&2; exit 1; }
archive=$(realpath "$2")
digest=$(sha256sum "$archive" | cut -d' ' -f1)
profile=$(mktemp -d)
trap 'rm -rf -- "$profile"' EXIT
phase=save
for base in "$ubuntu" "$debian"; do
  image=$(make_image "$base" "python3 libstdc++6 libfontconfig1 fonts-dejavu-core libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libgl1 libegl1 libx11-6 libxcb-shape0 libxcb-xfixes0 libxcb-render0 libxcursor1 libxrandr2 libxi6 libgtk-3-0t64 xvfb xauth xdotool dbus-x11 at-spi2-core python3-pyatspi python3-pil")
  "$engine" run --rm -i --network none "${user[@]}" \
    -v "$profile:/state" -e PHASE="$phase" -e HOME=/tmp -e EXPECTED="$digest" -w /tmp "$image" bash -euc '
      cat >release.tar.gz
      echo "$EXPECTED  release.tar.gz" | sha256sum -c -
      getconf GNU_LIBC_VERSION
      tar -xzf release.tar.gz --strip-components=1
      export UT_DB_PATH=/tmp/new.utdb UT_MODEL_DIR=/tmp/models
      for binary in bin/translator bin/ut-desktop lib/libut_ffi.so; do
        ldd "$binary" >deps
        if grep -F "not found" deps; then exit 1; fi
      done
      python3 -c "import ctypes; lib=ctypes.CDLL(\"./lib/libut_ffi.so\"); assert lib.ut_version_json"
      for tool in cc gcc clang rustc cargo; do
        if command -v "$tool"; then echo "Unexpected build tool $tool"; exit 1; fi
      done
      python3 -I -B bindings/python/universal_translator.py --self-test
      python3 -I -B scripts/verify_schemas.py --translator bin/translator --lib lib/libut_ffi.so
      bin/translator doctor --json >doctor.json
      grep -q "\"network_egress\": \"denied\"" doctor.json
      bin/ut-desktop --text "Hello" --from en --to de --render-screenshot launch.png
      bin/translator fixtures generate /tmp/fixtures
      bin/translator transcribe fixtures/interview-sample.wav --asr fake --from en --out demo.ut-transcript.json
      bin/ut-desktop --attach demo.ut-transcript.json --from en --to de --backend fake --run \
        --review-captions --correct-caption "1=Mara pays 12 euros." --export-captions demo.vtt \
        --render-screenshot caption.png
      test -s launch.png && test -s caption.png || exit 1
      grep -F "Mara pays 12 euros" demo.vtt
      python3 -I -B scripts/test_linux_reopen.py /state "$PHASE"
      mkdir -m 700 /tmp/ut-runtime
      export XDG_RUNTIME_DIR=/tmp/ut-runtime SLINT_BACKEND=winit-software UT_ISOLATED_XVFB=1
      timeout 180s xvfb-run -a -s "-screen 0 1440x960x24" dbus-run-session -- python3 -I -B scripts/test_linux_accessibility.py
    ' <"$archive"
  phase=restore
done
