#!/usr/bin/env bash
# Report the newest glibc and libstdc++ symbol versions that ELF files need,
# and fail when one is newer than the stated ceiling.
# Usage: check-glibc.sh <max glibc, such as 2.28> <file>...
set -euo pipefail
ceiling=$1
shift
newest() {
  # Symbol versions look like memcpy@GLIBC_2.14 or _ZNSt...@GLIBCXX_3.4.21.
  { readelf --dyn-syms --wide "$1" 2>/dev/null || true; } |
    { grep -oE "@+$2_[0-9]+(\.[0-9]+)+" || true; } |
    sed -E "s/.*$2_//" | sort -t. -k1,1n -k2,2n -k3,3n -u | tail -1
}
status=0
for file in "$@"; do
  test -f "$file" || { echo "Missing $file"; exit 1; }
  readelf --dyn-syms --wide "$file" >/dev/null
  glibc=$(newest "$file" GLIBC)
  cxx=$(newest "$file" GLIBCXX)
  abi=$(newest "$file" CXXABI)
  echo "$(basename "$file"): glibc ${glibc:-none}, libstdc++ ${cxx:-none}, CXXABI ${abi:-none}"
  if [ -n "$glibc" ] && [ "$(printf '%s\n%s\n' "$glibc" "$ceiling" | sort -V | tail -1)" != "$ceiling" ]; then
    echo "::error::$(basename "$file") needs glibc $glibc, above the $ceiling ceiling."
    status=1
  fi
done
exit $status
