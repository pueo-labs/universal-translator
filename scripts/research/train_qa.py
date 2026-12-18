"""Replay saved native outputs through the CLI. No model or network required."""

import argparse
from pathlib import Path
import json
import os
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--translator",
        type=Path,
        default=ROOT / "bin" / ("translator.exe" if os.name == "nt" else "translator"),
    )
    args = parser.parse_args()
    exe = args.translator.resolve(strict=True)
    data = json.loads(
        (ROOT / "docs" / "eval" / "train-qa.json").read_text(encoding="utf-8")
    )
    original = data["source"]
    changed = original.replace("09:30", "09:31")
    rows = data["translations"]
    if (
        changed == original
        or len(rows) != 45
        or len({r["to"] for r in rows}) != len(rows)
    ):
        raise ValueError("Unexpected sample or duplicate route")
    totals = {
        "routes": len(rows),
        "prior_number_warnings": 0,
        "number_warnings": 0,
        "edited_number_warnings": 0,
    }
    with tempfile.TemporaryDirectory() as folder:
        src = Path(folder) / "source.txt"
        tgt = Path(folder) / "target.txt"
        for row in rows:
            language = row["to"]
            totals["prior_number_warnings"] += int(row["old_number_warning"])
            target = row["output"].encode("utf-8")
            tgt.write_bytes(target)
            for text, expected, field in [
                (original, row["missing_departure"], "number_warnings"),
                (changed, True, "edited_number_warnings"),
            ]:
                source = text.encode("utf-8")
                src.write_bytes(source)
                raw = subprocess.run(
                    [
                        str(exe),
                        "review",
                        "check",
                        str(src),
                        str(tgt),
                        "--from",
                        "en",
                        "--to",
                        language,
                        "--json",
                    ],
                    check=True,
                    capture_output=True,
                    cwd=folder,
                    timeout=15,
                )
                result = json.loads(raw.stdout)
                if src.read_bytes() != source or tgt.read_bytes() != target:
                    raise ValueError(f"Modified input on {language}")
                codes = [w["code"] for w in result["warnings"]]
                found = "NUMBER_MISMATCH" in codes
                if found != expected:
                    raise ValueError(
                        f"Unexpected number decision on {language}, {field}"
                    )
                totals[field] += int(found)
    print(json.dumps(totals, indent=2))


if __name__ == "__main__":
    main()
