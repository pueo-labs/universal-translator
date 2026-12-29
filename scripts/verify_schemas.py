"""Validate Draft 2020-12 JSON schemas in `schemas/v1/` against live CLI and FFI payloads."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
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
    if "oneOf" in schema:
        matches = 0
        for alternative in schema["oneOf"]:
            try:
                validate_against_schema(instance, alternative, path)
            except AssertionError:
                continue
            matches += 1
        if matches != 1:
            raise AssertionError(f"{path}: matched {matches} alternatives instead of one")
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
    if (isinstance(instance, (int, float)) and not isinstance(instance, bool)
            and "minimum" in schema and instance < schema["minimum"]):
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

    args.translator = str(Path(args.translator).resolve(strict=True))
    schemas = {}
    for p in sorted(SCHEMA_DIR.glob("*.schema.json")):
        doc = json.loads(p.read_text(encoding="utf-8"))
        assert doc.get("$schema") == "https://json-schema.org/draft/2020-12/schema", p.name
        schemas[p.name] = doc

    sys.path.insert(0, str(ROOT / "bindings" / "python"))
    from universal_translator import UniversalTranslator

    client = UniversalTranslator(args.lib)
    ver = client.version()
    validate_against_schema(ver, schemas["version-abi.schema.json"], "version-abi")

    corpus = (
        "kalora mepi tano.\nkalora pira tano.\nmepi pira tano.\n"
        "kalora mepi pirara.\nkaloti mepi tano.\npirara mepi tano.\n"
    )
    disc_ffi = client.discover_text(corpus)
    validate_against_schema(disc_ffi, schemas["discovery-text-report.schema.json"], "discover-ffi")

    with tempfile.TemporaryDirectory(prefix="ut-schema-") as td:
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
            text=True, encoding="utf-8",
        )
        receipt = json.loads(tr_res.stdout)
        validate_against_schema(receipt, schemas["translation-receipt.schema.json"], "receipt")

        disc_cli = subprocess.run(
            [args.translator, "discover", "text", str(disc_txt), "--json"],
            check=True,
            capture_output=True,
            text=True, encoding="utf-8",
        )
        validate_against_schema(
            json.loads(disc_cli.stdout), schemas["discovery-text-report.schema.json"], "discover-cli"
        )

        pack_out = tmp / "solari.pack.json"
        subprocess.run(
            [args.translator, "discover", "bench", "--seeds", "1", "--export-pack", str(pack_out), "--json"],
            check=True,
            capture_output=True,
            text=True, encoding="utf-8",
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
            text=True, encoding="utf-8",
        )
        manifest = json.loads(manifest_cli_path.read_text(encoding="utf-8"))
        assert manifest["source_sha256"] == hashlib.sha256(src_txt.read_bytes()).hexdigest()
        assert manifest["binary_sha256"] == hashlib.sha256(Path(args.translator).read_bytes()).hexdigest()
        validate_against_schema(manifest, schemas["run-manifest.schema.json"], "run-manifest")

        manifest_verify = subprocess.run(
            [
                args.translator,
                "manifest",
                "verify",
                str(manifest_cli_path),
                "--source",
                str(src_txt),
                "--out",
                str(out_txt),
                "--check-binary",
                "--json",
            ],
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
        )
        verify_doc = json.loads(manifest_verify.stdout)
        assert verify_doc["status"] == "verified"
        assert verify_doc["manifest_kind"] == "ut-run-manifest.v1"
        assert verify_doc["schema_version"] == 1
        assert verify_doc["binary_checked"] is True
        assert len(verify_doc["verified_artifacts"]) == 3
        assert verify_doc["unverified_declared_artifacts"] == []

        tampered_src = tmp / "sample.tampered.txt"
        tampered_src.write_text("Our train leaves at 09:31 from platform 4.\n", encoding="utf-8")
        tampered_verify = subprocess.run(
            [
                args.translator,
                "manifest",
                "verify",
                str(manifest_cli_path),
                "--source",
                str(tampered_src),
                "--json",
            ],
            check=False,
            capture_output=True,
            text=True,
            encoding="utf-8",
        )
        assert tampered_verify.returncode != 0
        tampered_doc = json.loads(tampered_verify.stdout)
        assert tampered_doc["status"] == "failed"

        self_test = subprocess.run(
            [args.translator, "serve", "--self-test", "--json"],
            check=True,
            capture_output=True,
            text=True, encoding="utf-8",
        )
        validate_against_schema(
            json.loads(self_test.stdout), schemas["health-status.schema.json"], "serve-self-test"
        )

        rpc_proc = subprocess.run(
            [args.translator, "serve", "--stdio"],
            input=json.dumps({"jsonrpc": "2.0", "id": 1, "method": "healthz"}) + "\n",
            check=True,
            capture_output=True,
            text=True, encoding="utf-8",
        )
        rpc_env = json.loads(rpc_proc.stdout.strip())
        validate_against_schema(rpc_env, schemas["service-envelope.schema.json"], "rpc-healthz-envelope")
        validate_against_schema(rpc_env["result"], schemas["health-status.schema.json"], "rpc-healthz-result")

        def cli(*parts, request=None):
            result = subprocess.run(
                [args.translator, *map(str, parts)], capture_output=True, check=True,
                encoding="utf-8", input=None if request is None else json.dumps(request) + "\n",
                cwd=tmp, timeout=60,
            )
            return json.loads(result.stdout) if "--json" in parts or request is not None else None

        def check(name, result):
            validate_against_schema(result, schemas[name + ".schema.json"], name)

        check("mcp-response", cli("mcp-serve", "--allow-root", tmp, request={
            "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}
        }))
        check("agent-rpc-response", cli("agent", "--rpc", "--ephemeral", request={"method": "tree"}))
        check("service-envelope", cli("serve", "--stdio", request={
            "jsonrpc": "2.0", "id": 2, "method": "jobs.delete"
        }))
        cli("fixtures", "generate", tmp / "fixtures")
        wav = tmp / "fixtures" / "interview-sample.wav"
        check("discovery-audio-report", cli("discover", "audio", wav, "--json"))
        check("discovery-visual-report", cli("discover", "visual", ROOT / "docs/eval/bank.png", "--json"))
        # Exercise both private media paths without redistributing any film material.
        import shutil
        image = tmp / "screen.png"
        shutil.copyfile(ROOT / "docs/eval/bank.png", image)
        clip = tmp / "tone.wav"
        shutil.copyfile(wav, clip)
        evidence = tmp / "evidence.json"
        rows = [
            {"source_id": kind, "file": path.name, "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
             "timestamp_ms": 0, "kind": kind, "origin": "synthetic"}
            for path, kind in ((image, "visual"), (clip, "audio"))
        ]
        evidence.write_text(json.dumps(rows), encoding="utf-8")
        cmd = [sys.executable, "-I", "-B", str(ROOT / "scripts/research/blade_vampire_lab.py"),
               "--translator", args.translator, "--evidence", str(evidence), "--json"]
        media = json.loads(subprocess.check_output(cmd, timeout=60))["local_evidence"]
        assert len(media) == 2 and media[1]["structure"]["abstained"]
        assert all(row["interpretation"] == "unverified" and not row["promoted_to_memory"] for row in media)
        reviews = [tmp / "one.json", tmp / "two.json"]
        for number, path in enumerate(reviews):
            entries = [{"sha256": row["sha256"], "gloss": "private words"} for row in rows]
            if number:
                entries[1]["gloss"] = "other words"
            path.write_text(json.dumps({"reviewer": f"private-{number}", "entries": entries}), encoding="utf-8")
        compared = subprocess.check_output([*cmd, "--reviews", *reviews], timeout=60)
        assert b"private" not in compared and b"other words" not in compared
        pairs = json.loads(compared)["review_comparison"]
        assert [p["comparison"] for p in pairs] == ["exact_match", "disagreement"]
        assert all(p["interpretation"] == "unverified" and not p["promoted_to_memory"] for p in pairs)
        duplicate = subprocess.run([*cmd, "--reviews", reviews[0], reviews[0]], capture_output=True, check=False, timeout=60)
        assert duplicate.returncode == 2 and b"distinct reviewer" in duplicate.stderr
        rows[0]["sha256"] = "0" * 64
        evidence.write_text(json.dumps(rows), encoding="utf-8")
        refused = subprocess.run(cmd, capture_output=True, check=False, timeout=60)
        assert refused.returncode == 2 and b"Changed" in refused.stderr
        known = tmp / "known.json"
        words = ["mati", "kalina", "dura", "spolu", "praga", "krov", "brat", "sila", "slovo", "noc", "svet", "znak"]
        known.write_text(json.dumps([{"word": w, "gloss": w} for w in words]), encoding="utf-8")
        check("cognate-report", cli("decipher", "cognates", disc_txt, "--known", known, "--json"))
        session = tmp / "encounter.json"
        cli("first-contact", "init", session)
        for tokens, interval, feedback in [
            ("ka ri", "400:600", "accepted"), ("ka lu", "0:400", "accepted"),
            ("ki &", "300:500", "rejected"), ("ka ro", "100:300", "accepted"),
        ]:
            cli("first-contact", "observe", session, "--signal", tokens, "--file", wav,
                "--audio-range", interval, "--action", "give", "--object", "water", "--feedback", feedback)
        check("first-contact-session", json.loads(session.read_text(encoding="utf-8")))
        cli("first-contact", "export", session, "--format", "elan", "--out", "sample.eaf")
        document = ET.parse(tmp / "sample.eaf")
        schema_hint = "{http://www.w3.org/2001/XMLSchema-instance}noNamespaceSchemaLocation"
        assert document.getroot().get(schema_hint) == "https://www.mpi.nl/tools/elan/EAFv3.0.xsd"
        slots = document.findall("TIME_ORDER/TIME_SLOT")
        assert [int(node.attrib["TIME_VALUE"]) for node in slots] == [0, 100, 300, 400, 500, 600]
        assert document.findtext("TIER[@TIER_ID='rejected']//ANNOTATION_VALUE") == "ki &"
        assert document.findtext("TIER[@TIER_ID='signals-2']//ANNOTATION_VALUE") == "ka ro"
        cli("first-contact", "export", session, "--format", "cldf", "--out", "tables")
        metadata = json.loads((tmp / "tables/cldf-metadata.json").read_text(encoding="utf-8"))
        columns = metadata["tables"][0]["tableSchema"]["columns"]
        csv = (tmp / "tables/examples.csv").read_text(encoding="utf-8").splitlines()
        assert csv[0].split(",") == [column["name"] for column in columns]
        assert "rejected,300,500," + hashlib.sha256(wav.read_bytes()).hexdigest() in csv[3]

    openapi = json.loads((SCHEMA_DIR / "openapi-local-v1.json").read_text(encoding="utf-8"))
    assert openapi.get("openapi") == "3.1.0", "openapi version"
    # A client downloading /v1/openapi.json must never need a second server.
    for name, filename in (("HealthStatus", "health-status"), ("ServiceEnvelope", "service-envelope")):
        schema = schemas[filename + ".schema.json"]
        embedded = {k: v for k, v in schema.items() if k not in ("$schema", "$id")}
        assert openapi["components"]["schemas"][name] == embedded, f"stale component {name}"
    for route, verb, component in (("/healthz", "get", "HealthStatus"),
                                   ("/readyz", "get", "HealthStatus"),
                                   ("/v1/rpc", "post", "ServiceEnvelope")):
        content = openapi["paths"][route][verb]["responses"]["200"]["content"]
        assert content["application/json"]["schema"] == {"$ref": "#/components/schemas/" + component}
    request_schema = openapi["paths"]["/v1/rpc"]["post"]["requestBody"]["content"]["application/json"]["schema"]
    assert set(request_schema["properties"]["method"]["enum"]) == set(rpc_env["result"]["supported_methods"])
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
