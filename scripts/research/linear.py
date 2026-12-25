"""Two documented selections with normalized spacing. See docs/research-families.md for the scope."""

from pathlib import Path
import json
import subprocess
import sys

exe = Path(sys.argv[1]).resolve(strict=True)
root = Path(sys.argv[2]).resolve()
root.mkdir(parents=True)


def run(*args):
    return json.loads(
        subprocess.check_output([exe, "explore", *args, "--json"], cwd=root)
    )


def write(filename, s):
    (root / filename).write_text(s + "\n", encoding="utf-8")


def cite(form, meaning):
    run(
        "anchor",
        "training.json",
        "--document",
        "1",
        "--line",
        "1",
        "--signal",
        form,
        "--meaning",
        meaning,
        "--kind",
        "glossary",
    )


def trial(out, expected):
    packet = (root / "training.json").read_bytes()
    result = run("batch", "training.json", "--input-dir", "test", "--out-dir", out)
    if packet != (root / "training.json").read_bytes():
        raise ValueError("Batch changed the original training packet")
    report = {}
    for row in result["files"]:
        detail = json.loads((root / out / row["result"]).read_bytes())["comparison"]
        report[row["source"]] = {
            r["signal"]: [r["status"], r["alternatives"]] for r in detail["readings"]
        }
        got = {r["signal"] for r in detail["readings"] if r["status"] == "provisional"}
        if got != expected[row["source"]]:
            raise ValueError(report)
    if report.keys() != expected.keys():
        raise ValueError("Missing results")
    sys.stdout.buffer.write(
        f"{out} {json.dumps(report, ensure_ascii=False)}\n".encode("utf-8")
    )
    sys.stdout.buffer.flush()
    return report


(root / "test").mkdir()
write("teaching.txt", "𐀴𐀪𐀡 𐃠 𐄇")
write("test/PY-Ta-641.txt", "𐀴𐀪𐀡𐀆 𐃠 𐄈")
write("test/control.txt", "𐀴𐀪𐀡 ? 𐄈")
run("new", "training.json", "--file", "teaching.txt")
none = {"PY-Ta-641.txt": set(), "control.txt": set()}
some = {"PY-Ta-641.txt": {"𐃠"}, "control.txt": {"𐀴𐀪𐀡"}}
bare = trial("structure", none)
cite("𐀴𐀪𐀡", "tripod")
cite("𐃠", "tripod vessel")
cite("𐄇", "one")
cited = trial("cited", some)
cite("𐃠", "cup (synthetic incorrect alternative)")
conflict = trial("conflict", dict(some, **{"PY-Ta-641.txt": set()}))
if (
    conflict["PY-Ta-641.txt"]["𐃠"][0] != "conflict"
    or conflict["control.txt"] != cited["control.txt"]
):
    raise ValueError("Conflicting evidence was not isolated")
run("undo", "training.json", "--anchor-id", "4")
if trial("restored", some) != cited:
    raise ValueError("Undo failed to restore the earlier results")
print("All stages passed")
