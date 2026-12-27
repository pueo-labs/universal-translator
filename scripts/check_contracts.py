"""Detect unreviewed changes to the published v1 schemas and offline OpenAPI file."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

SCHEMAS = Path(__file__).resolve().parents[1] / "schemas" / "v1"


def fingerprint(path: Path) -> str:
    document = json.loads(path.read_text(encoding="utf-8"))
    if path.name == "openapi-local-v1.json":
        # The release version changes even when the protocol does not.
        del document["info"]["version"]
    canonical = json.dumps(document, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def snapshot(directory: Path) -> dict[str, str]:
    files = [*directory.glob("*.schema.json"), directory / "openapi-local-v1.json"]
    return {path.name: fingerprint(path) for path in sorted(files)}


def check(directory: Path) -> None:
    expected = json.loads((directory / "contracts.lock.json").read_text(encoding="utf-8"))
    current = snapshot(directory)
    changed = sorted(name for name in current.keys() | expected.keys() if current.get(name) != expected.get(name))
    if changed:
        raise SystemExit("Review v1 compatibility before release. Changed contracts: " + ", ".join(changed))
    print(f"Verified {len(current)} v1 contracts against the reviewed baseline.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--print-lock", action="store_true", help="Print proposed fingerprints for review")
    if parser.parse_args().print_lock:
        print(json.dumps(snapshot(SCHEMAS), indent=2))
    else:
        check(SCHEMAS)
