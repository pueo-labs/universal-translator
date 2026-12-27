"""Validate Draft 2020-12 JSON schemas in `schemas/v1/` against live CLI and FFI payloads."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
SCHEMA_DIR = ROOT / "schemas" / "v1"


def _check_type(val: Any, expected: str | list[str], path: str) -> None:
    allowed = expected if isinstance(expected, list) else [expected]
    for kind in allowed:
        if kind == "object" and isinstance(val, dict):
            return
        if kind == "array" and isinstance(val, list):
            return
        if kind == "string" and isinstance(val, str):
            return
        if kind == "boolean" and isinstance(val, bool):
            return
        if kind == "integer" and isinstance(val, int) and not isinstance(val, bool):
            return
        if kind == "number" and isinstance(val, (int, float)) and not isinstance(val, bool):
            return
        if kind == "null" and val is None:
            return
    raise AssertionError(f"{path}: expected {allowed}, got {type(val).__name__}")


def validate_against_schema(instance: Any, schema: dict[str, Any], path: str = "$") -> None:
    if "const" in schema and instance != schema["const"]:
        raise AssertionError(f"{path}: expected const {schema['const']!r}, got {instance!r}")
    if "enum" in schema and instance not in schema["enum"]:
        raise AssertionError(f"{path}: expected one of {schema['enum']!r}, got {instance!r}")
    if "type" in schema:
        _check_type(instance, schema["type"], path)
    if isinstance(instance, str):
        if "minLength" in schema and len(instance) < schema["minLength"]:
            raise AssertionError(f"{path}: length {len(instance)} < {schema['minLength']}")
        if "maxLength" in schema and len(instance) > schema["maxLength"]:
            raise AssertionError(f"{path}: length {len(instance)} > {schema['maxLength']}")
        if "pattern" in schema and not re.search(schema["pattern"], instance):
            raise AssertionError(f"{path}: {instance!r} does not match /{schema['pattern']}/")
    if isinstance(instance, (int, float)) and not isinstance(instance, bool):
        if "minimum" in schema and instance < schema["minimum"]:
            raise AssertionError(f"{path}: {instance} < {schema['minimum']}")
    if isinstance(instance, dict):
        for req in schema.get("required", []):
            if req not in instance:
                raise AssertionError(f"{path}: missing required key {req!r}")
        props = schema.get("properties", {})
        if schema.get("additionalProperties") is False:
            extra = set(instance) - set(props)
            if extra:
                raise AssertionError(f"{path}: unexpected properties {sorted(extra)}")
        for k, v in instance.items():
            if k in props:
                validate_against_schema(v, props[k], f"{path}.{k}")
    if isinstance(instance, list) and "items" in schema:
        for i, item in enumerate(instance):
            validate_against_schema(item, schema["items"], f"{path}[{i}]")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", required=True, help="Path to translator binary")
    parser.add_argument("--lib", required=True, help="Path to ut_ffi shared library")
    args = parser.parse_args()

    schemas = {}
    for p in sorted(SCHEMA_DIR.glob("*.schema.json")):
        doc = json.loads(p.read_text(encoding="utf-8"))
        assert doc.get("$schema") == "https://json-schema.org/draft/2020-12/schema", p.name
        schemas[p.name] = doc

    sys.path.insert(0, str(ROOT / "bindings" / "python"))
    from universal_translator import UniversalTranslator  # noqa: E402

    client = UniversalTranslator(args.lib)
    ver = client.version()
    validate_against_schema(ver, schemas["version-abi.schema.json"], "version-abi")

    corpus = (
        "kalora mepi tano.\nkalora pira tano.\nmepi pira tano.\n"
        "kalora mepi pirara.\nkaloti mepi tano.\npirara mepi tano.\n"
    )
    disc_ffi = client.discover_text(corpus)
    validate_against_schema(disc_ffi, schemas["discovery-text-report.schema.json"], "discover-ffi")

    with tempfile.TemporaryDirectory(prefix="tmp-ut-schema-", dir=r"D:\\" if Path(r"D:\\").exists() else None) as td:
        tmp = Path(td)
        src_txt = tmp / "sample.txt"
        out_txt = tmp / "sample.de.txt"
        disc_txt = tmp / "corpus.txt"
        db_path = tmp / "test.db"
        src_txt.write_text("Our train leaves at 09:30 from platform 4.\n", encoding="utf-8")
        disc_txt.write_text(corpus, encoding="utf-8")

        tr_res = subprocess.run(
            [
                args.translator,
                "translate",
                str(src_txt),
                "--from",
                "en",
                "--to",
                "de",
                "--backend",
                "fake",
                "--db",
                str(db_path),
                "--out",
                str(out_txt),
                "--json",
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        receipt = json.loads(tr_res.stdout)
        validate_against_schema(receipt, schemas["translation-receipt.schema.json"], "receipt")

        disc_cli = subprocess.run(
            [args.translator, "discover", "text", str(disc_txt), "--json"],
            check=True,
            capture_output=True,
            text=True,
        )
        validate_against_schema(
            json.loads(disc_cli.stdout), schemas["discovery-text-report.schema.json"], "discover-cli"
        )

        pack_out = tmp / "solari.pack.json"
        subprocess.run(
            [args.translator, "discover", "bench", "--seeds", "1", "--export-pack", str(pack_out), "--json"],
            check=True,
            capture_output=True,
            text=True,
        )
        assert pack_out.is_file(), f"No exported pack found at {pack_out}"
        pack_doc = json.loads(pack_out.read_text(encoding="utf-8"))
        validate_against_schema(pack_doc, schemas["language-pack.schema.json"], "language-pack")

        manifest_cli_path = tmp / "cli.manifest.json"
        subprocess.run(
            [
                args.translator,
                "manifest",
                "create",
                str(src_txt),
                "--out",
                str(out_txt),
                "--manifest",
                str(manifest_cli_path),
                "--seed",
                "1",
                "--json",
            ],
            check=True,
            capture_output=True,
            text=True,
        )
        manifest = json.loads(manifest_cli_path.read_text(encoding="utf-8"))
        manifest["checks"]["schemas_validated"] = len(schemas)
        manifest["checks"]["receipt_status"] = receipt["status"]
        validate_against_schema(manifest, schemas["run-manifest.schema.json"], "run-manifest")

        self_test = subprocess.run(
            [args.translator, "serve", "--self-test", "--json"],
            check=True,
            capture_output=True,
            text=True,
        )
        validate_against_schema(
            json.loads(self_test.stdout), schemas["health-status.schema.json"], "serve-self-test"
        )

        rpc_proc = subprocess.run(
            [args.translator, "serve", "--stdio"],
            input=json.dumps({"jsonrpc": "2.0", "id": 1, "method": "healthz"}) + "\n",
            check=True,
            capture_output=True,
            text=True,
        )
        rpc_env = json.loads(rpc_proc.stdout.strip())
        validate_against_schema(rpc_env, schemas["service-envelope.schema.json"], "rpc-healthz-envelope")
        validate_against_schema(rpc_env["result"], schemas["health-status.schema.json"], "rpc-healthz-result")

    openapi = json.loads((SCHEMA_DIR / "openapi-local-v1.json").read_text(encoding="utf-8"))
    assert openapi.get("openapi") == "3.1.0", "openapi version"
    for expected_path in ("/healthz", "/readyz", "/v1/openapi.json", "/v1/rpc"):
        assert expected_path in openapi.get("paths", {}), f"missing OpenAPI path {expected_path}"

    print(
        json.dumps(
            {
                "schemas_validated": sorted(schemas),
                "openapi": openapi["openapi"],
                "status": "ok",
            }
        )
    )


if __name__ == "__main__":
    main()
