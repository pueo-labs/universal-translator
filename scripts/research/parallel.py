"""Local reference comparisons. No download, service client or reference in the prompt."""

import argparse
from collections import Counter
import hashlib
import json
import math
import os
from pathlib import Path
import random
import re
from statistics import mean
import subprocess
import tempfile
import unicodedata


HERE = Path(__file__).resolve().parent
MANIFEST = HERE / "parallel-sources.json"
DEFAULT = (
    HERE.parents[1] / "bin" / ("translator.exe" if os.name == "nt" else "translator")
)
MODELS = {"index:q4": "index-translate", "hy-mt3:7b": "hy-mt3"}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def bounded(path, limit):
    if not path.is_file() or path.is_symlink():
        raise ValueError(f"Expected a regular local file at {path}")
    with path.open("rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"File too large at {path}")
    return data


def references(folder, record, ids):
    code = record["code"]
    if not re.fullmatch("[a-z]{2}", code):
        raise ValueError("Invalid language")
    raw = bounded(folder / (code + ".conllu"), 16_000_000)
    if digest(raw) != record["sha256"]:
        raise ValueError(f"Different corpus snapshot for {code}")
    aligned = {}
    for block in raw.decode().replace("\r\n", "\n").split("\n\n"):
        if not block.strip():
            continue
        key = re.findall(r"^# sent_id = (\S+)$", block, re.M)
        text = re.findall(r"^# text = (.+)$", block, re.M)
        if len(key) != 1 or len(text) != 1 or key[0] in aligned:
            raise ValueError(f"Invalid alignment for {code}")
        aligned[key[0]] = text[0]
    if len(aligned) != 1000 or not set(ids).issubset(aligned):
        raise ValueError(f"Missing parallel data for {code}")
    return [aligned[i] for i in ids]


def chrf(hypothesis, reference):
    """Sentence chrF2. Case-sensitive NFC, no whitespace, effective orders 1 to 6."""
    a, b = (
        "".join(unicodedata.normalize("NFC", x).split())
        for x in (hypothesis, reference)
    )
    if not a or not b:
        return 0.0
    precision, recall = [], []
    for n in range(1, min(6, len(a), len(b)) + 1):

        def grams(s):
            return Counter(s[i : i + n] for i in range(len(s) - n + 1))

        overlap = sum((grams(a) & grams(b)).values())
        precision.append(overlap / (len(a) - n + 1))
        recall.append(overlap / (len(b) - n + 1))
    p, r = mean(precision), mean(recall)
    return 500 * p * r / (4 * p + r) if p and r else 0.0


def paired(first, second):
    """A paired bootstrap over the same source IDs, never over n-grams."""
    diffs = [x - y for x, y in zip(first, second, strict=True)]
    rng = random.Random(221)
    dist = sorted(mean(rng.choices(diffs, k=len(diffs))) for _ in range(2000))
    return [round(x, 2) for x in (mean(diffs), dist[49], dist[1949])]


def score(lines, refs):
    if len(lines) != len(refs) or any(not line.strip() for line in lines):
        raise ValueError("Missing or extra output lines. No positional comparison.")
    return {
        "scores": [chrf(x, y) for x, y in zip(lines, refs, strict=True)],
        "rotated": [
            chrf(x, y) for x, y in zip(lines, refs[1:] + refs[:1], strict=True)
        ],
    }


def local_job(cli, backend, lang, source, origin="en"):
    # Never allow an arbitrary provider or a fallback to the default backend.
    if backend not in MODELS or not all(
        re.fullmatch("[a-zA-Z]{2,3}(-[a-zA-Z]{2,4})?", x) for x in (lang, origin)
    ):
        raise ValueError("Expected an explicit local model and target")
    with tempfile.TemporaryDirectory(prefix="ut-parallel-") as tmp:
        root = Path(tmp)
        original = root / "source.txt"
        target = root / "target.txt"
        original.write_bytes(source)
        res = subprocess.run(
            [
                str(cli),
                "translate",
                str(original),
                "--out",
                str(target),
                "--from",
                origin,
                "--to",
                lang,
                "--backend",
                backend,
                "--db",
                str(root / "empty.db"),
                "--json",
            ],
            capture_output=True,
            cwd=root,
            timeout=480,
        )
        if res.returncode:
            raise ValueError(f"{backend} to {lang} failed with exit {res.returncode}")
        job = json.loads(res.stdout)
        model = job["model"]
        cov = job["coverage"]
        output = bounded(target, 512_000)
        if (
            job["status"] not in ("completed", "completed_with_warnings", "partial")
            or job["source_lang"] != origin
            or job["target_lang"] != lang
            or job["source_sha256"] != digest(source)
            or job["output_sha256"] != digest(output)
            or model["backend_id"] != MODELS[backend]
            or model["network_egress"] != "denied"
            or model["execution_mode"] != "local_isolated_worker"
            or cov["translated"] + cov["unchanged"] != cov["total_segments"]
            or cov["reused_ice"]
            or cov["reused_tm"]
        ):
            raise ValueError(f"Incomplete or unexpected job for {lang}")
        lines = output.decode("utf-8-sig").splitlines()
        if len(lines) != len(source.decode("utf-8-sig").splitlines()):
            raise ValueError("Output line count changed")
        warnings = [
            {
                "line": w["locator"]["line_number"],
                "code": w["code"],
                "severity": w["severity"],
            }
            for w in job["warnings"]
        ]
        if any(not 1 <= w["line"] <= len(lines) for w in warnings):
            raise ValueError("Invalid warning location")
        if (job["status"] == "partial") != any(
            w["severity"] == "blocking" for w in warnings
        ):
            raise ValueError("Inconsistent status")
        return {
            "lines": lines,
            "warnings": warnings,
            "backend": backend,
            "model": model["model_id"],
            "status": job["status"],
        }


def translate(cli, backend, lang, source, refs):
    job = local_job(cli, backend, lang, source)
    results = score(job["lines"], refs)
    results["blocked_lines"] = len(
        {w["line"] for w in job["warnings"] if w["severity"] == "blocking"}
    )
    results["warnings"] = len(job["warnings"])
    return results


def checkpoint(path, key, compute):
    def checksum(item):
        return digest(json.dumps(item, sort_keys=True, allow_nan=False).encode())

    if path.exists():
        saved = json.loads(bounded(path, 65536))
        item = saved["item"]
        if checksum(item) != saved["sha256"] or item["key"] != key:
            raise ValueError(
                "Changed run or damaged checkpoint. Choose a fresh history."
            )
        vals = item["values"]
        for field in ["scores", "rotated"]:
            if len(vals[field]) != key["count"] or not all(
                math.isfinite(n) and 0 <= n <= 100 for n in vals[field]
            ):
                raise ValueError("Invalid checkpoint scores")
        return vals
    item = {"key": key, "values": compute()}
    data = json.dumps(
        {"item": item, "sha256": checksum(item)}, allow_nan=False
    ).encode()
    # Publish a complete new file only. Concurrent processes cannot overwrite a run.
    with tempfile.TemporaryDirectory(dir=path.parent) as work:
        partial = Path(work) / "verified.json"
        partial.write_bytes(data)
        os.link(partial, path)
    return item["values"]


def self_test():
    assert chrf("é 7", "e\u0301 7") == 100 and chrf("abc", "xyz") == 0
    assert chrf("ab", "ac") == 25 and chrf("a", "ab") < chrf("ab", "a")
    assert chrf("a", "A") == 0 and chrf("", "a") == 0
    assert paired([4, 8], [1, 5]) == [3, 3, 3]
    values = score(["cat", "dog"], ["cat", "dog"])
    assert values == {"scores": [100, 100], "rotated": [0, 0]}
    with tempfile.TemporaryDirectory() as temp:
        p = Path(temp) / "pass.json"
        key = {"count": 2}
        assert checkpoint(p, key, lambda: values) == values
        assert checkpoint(p, key, None) == values
        for action in [
            lambda: checkpoint(p, {"count": 1}, None),
            lambda: score(["a"], ["a", "b"]),
            lambda: translate(None, "unknown", "en", b"", []),
        ]:
            try:
                action()
            except ValueError:
                continue
            raise AssertionError("Expected refusal")
        p.write_bytes(p.read_bytes().replace(b"100", b"101"))
        try:
            checkpoint(p, key, None)
        except ValueError:
            return
        raise AssertionError("Expected corrupt history refusal")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--self-test", action="store_true")
    p.add_argument("--corpus", type=Path)
    p.add_argument("--history", type=Path)
    p.add_argument("--translator", type=Path, default=DEFAULT)
    p.add_argument("--targets", nargs="+")
    args = p.parse_args()
    if args.self_test:
        self_test()
        print("Reference scoring, controls and recovery passed.")
        return
    if not args.corpus or not args.history:
        p.error("Provide --corpus and --history or use --self-test")
    snap = MANIFEST.read_bytes()
    source = json.loads(snap)
    ids = source["cases"]
    banks = {r["code"]: r for r in source["treebanks"]}
    langs = args.targets or [k for k in banks if k != "en"]
    if (
        not set(langs) <= set(banks) - {"en"}
        or len(set(langs)) != len(langs)
        or len(ids) != 24
        or len({k[:6] for k in ids}) != 24
    ):
        p.error("Choose distinct targets from the pinned sample")
    lines = references(args.corpus, banks["en"], ids)
    payload = "".join(x + "\n" for x in lines).encode()
    cli = args.translator.resolve(strict=True)
    args.history.mkdir(parents=True, exist_ok=True)
    identity = {
        "schema": 1,
        "count": len(ids),
        "manifest": digest(snap),
        "source": digest(payload),
        "binary": digest(cli.read_bytes()),
        "script": digest(Path(__file__).read_bytes()),
    }
    print(
        "Mean sentence chrF2. Delta is Index minus Hy. Bounds are paired 95% intervals."
    )
    for i, lang in enumerate(langs):
        refs = references(args.corpus, banks[lang], ids)
        row = {}
        for backend in list(MODELS)[:: 1 if i % 2 == 0 else -1]:
            key = {**identity, "model": backend, "target": lang}
            path = args.history / (lang + "-" + MODELS[backend] + ".json")
            row[backend] = checkpoint(
                path, key, lambda: translate(cli, backend, lang, payload, refs)
            )
        a, b = (row[m]["scores"] for m in MODELS)
        print(
            json.dumps(
                {
                    "target": lang,
                    "index": round(mean(a), 2),
                    "hy": round(mean(b), 2),
                    "delta_and_bounds": paired(a, b),
                    "blocked_lines": [row[m]["blocked_lines"] for m in MODELS],
                    "warnings": [row[m]["warnings"] for m in MODELS],
                    "rotated": [round(mean(row[m]["rotated"]), 2) for m in MODELS],
                }
            ),
            flush=True,
        )


if __name__ == "__main__":
    main()
