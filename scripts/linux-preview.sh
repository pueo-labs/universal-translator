#!/usr/bin/env bash
# Backward-compatible shim; use scripts/linux-release.sh.
exec bash "$(cd "$(dirname "$0")" && pwd)/linux-release.sh" "$@"
