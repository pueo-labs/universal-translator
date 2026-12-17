"""Compare three resource levels, one misleading parallel and its retraction.

The three synthetic documents in the query partition are never imported.
The oracle below belongs only to this test. No model or network is used.
"""

import json
from pathlib import Path
import subprocess
import sys

SOURCES = {
    "dictionary": "aru ke vin\n\nke ?",
    "parallel": "sel ke aru\nvin mor sel",
    "counterexample": "mor aru sel",
}
QUERIES = {
    "shipping.txt": "aru mor ke\nvin ke aru",
    "inventory.txt": "sel mor ?\naru-ti ke",
    "inland.txt": "vin sel\nke ? vin",
}
GLOSSARY = {"aru": "boat", "vin": "field"}
PARALLEL = {"mor": "harbor", "sel": "grain"}
ORACLE = {**GLOSSARY, **PARALLEL}


def require(ok, detail):
    if not ok:
        raise ValueError(detail)


def evaluate(exe, root):
    root.mkdir()
    (root / "held").mkdir()
    for filename, query in QUERIES.items():
        (root / "held" / filename).write_text(query, encoding="utf-8")

    packet = root / "packet.json"

    def call(*args, fail=False):
        result = subprocess.run(
            [exe, "explore", *args, "--json"], cwd=root, capture_output=True, timeout=30
        )
        if fail:
            require(result.returncode != 0, ["accepted invalid evidence", args])
            return
        require(result.returncode == 0, [args, result.stderr.decode(errors="replace")])
        return json.loads(result.stdout)

    def write_sheet(index, filename, values):
        call("worksheet", packet, "--document", str(index), "--out", filename)
        path = root / filename
        sheet = json.loads(path.read_bytes())
        for line in sheet["lines"]:
            for entry in line["entries"]:
                if entry["signal"] in values:
                    entry.update(meaning=values[entry["signal"]])
                if entry["signal"] == "ke" and index == 1:
                    entry.update(
                        kind="grammar", meaning="between items, function unknown"
                    )
                elif index == 1:
                    entry.update(kind="glossary")
        path.write_text(
            json.dumps(sheet, ensure_ascii=False, indent=2), encoding="utf-8"
        )
        return sheet

    for i, (name, source) in enumerate(SOURCES.items()):
        path = root / (name + ".txt")
        path.write_text(source, encoding="utf-8")
        call("add" if i else "new", packet, "--file", path)
    copy = root / "renamed.txt"
    copy.write_text("\ufeff  aru  ke vin\nke  ?\n", encoding="utf-8")
    require(
        len(call("add", packet, "--file", copy)["documents"]) == 3,
        "Duplicate inflated document count",
    )
    call("compare", packet, "--file", copy, fail=True)
    baseline = packet.read_bytes()
    sheet = write_sheet(1, "glossary.json", GLOSSARY)
    write_sheet(2, "matched.json", PARALLEL)
    write_sheet(3, "false.json", {"mor": "forest"})
    sheet["lines"][-1]["number"] = 1
    (root / "invalid.json").write_text(json.dumps(sheet), encoding="utf-8")
    call("import", packet, "--file", "invalid.json", fail=True)
    call("worksheet", packet, "--document", "1", "--out", "glossary.json", fail=True)
    require(packet.read_bytes() == baseline, "Invalid import changed evidence")
    call("new", "private.json", "--file", "dictionary.txt", "--no-export")
    call(
        "worksheet",
        "private.json",
        "--document",
        "1",
        "--out",
        "blocked.json",
        fail=True,
    )
    require(not (root / "blocked.json").exists(), "Restricted worksheet leaked")

    counts = {}

    def check(stage, expected, conflict=False):
        frozen = packet.read_bytes()
        batch = call("batch", packet, "--input-dir", "held", "--out-dir", stage)
        require(packet.read_bytes() == frozen, "Batch mutated the training packet")
        reports = {}
        proposed = 0
        n = 0
        for item in batch["files"]:
            filename = item["source"]
            comparison = json.loads((root / stage / item["result"]).read_bytes())[
                "comparison"
            ]
            readings = {r["signal"]: r for r in comparison["readings"]}
            reports[filename] = readings
            positions = {}
            for i, line in enumerate(QUERIES[filename].splitlines(), 1):
                for j, token in enumerate(line.split(), 1):
                    positions.setdefault(token, []).append([i, j])
            require(positions.keys() == readings.keys(), readings)
            for token, locations in positions.items():
                r = readings[token]
                require(r["occurrences"] == locations, r)
                n += len(locations)
                if token in expected:
                    require(
                        r["status"] == "provisional"
                        and set(r["alternatives"]) == {ORACLE[token]},
                        r,
                    )
                    proposed += len(locations)
                elif conflict and token == "mor":
                    require(
                        r["status"] == "conflict"
                        and set(r["alternatives"]) == {"harbor", "forest"},
                        r,
                    )
                else:
                    status = {"?": "unreadable", "aru-ti": "unseen"}.get(
                        token, "unanchored"
                    )
                    require(r["status"] == status and not r["alternatives"], r)
                for meaning, citations in r["alternatives"].items():
                    doc = 3 if meaning == "forest" else 1 if token in GLOSSARY else 2
                    source = list(SOURCES.values())[doc - 1]
                    expected_refs = [
                        [doc, i]
                        for i, line in enumerate(source.splitlines(), 1)
                        if token in line.split()
                    ]
                    require(citations == expected_refs and citations, r)
        require(reports.keys() == QUERIES.keys(), reports)
        counts[stage] = {"correct": proposed, "withheld": n - proposed, "wrong": 0}
        return reports

    check("unlabeled", {})
    result = call("import", packet, "--file", "glossary.json")
    require(
        result == call("import", packet, "--file", "glossary.json"),
        "Double import duplicated citations",
    )
    check("notes", GLOSSARY)
    call("import", packet, "--file", "matched.json")
    matched = check("parallels", ORACLE)
    call("import", packet, "--file", "false.json")
    disputed = check("misleading", set(ORACLE) - {"mor"}, True)
    for name, rows in matched.items():
        for token, reading in rows.items():
            if token != "mor":
                require(reading == disputed[name][token], "Unrelated reading changed")
    call("undo", packet)
    require(
        matched == check("restored", ORACLE),
        "Retraction did not restore prior readings",
    )
    (root / "scores.json").write_text(json.dumps(counts, indent=2), encoding="utf-8")
    return counts


if __name__ == "__main__":
    print(evaluate(Path(sys.argv[1]).resolve(strict=True), Path(sys.argv[2]).resolve()))
