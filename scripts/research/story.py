"""Probe translation continuity with original fiction. No model required."""

import argparse
import json
from pathlib import Path
import runpy
import unicodedata


HERE = Path(__file__).resolve().parent
SAMPLE = HERE.parents[1] / "docs" / "eval" / "tide-archive.json"
chrf = runpy.run_path(str(HERE / "parallel.py"))["chrf"]


def probe(lines):
    """Narrow French checks. Unrecognized phrasing needs review, never an automatic correction."""
    a, b, c, d, e, f, g, h = [unicodedata.normalize("NFC", s).casefold() for s in lines]
    return {
        "handover": ("mira" in a and "à ivo" in a and "bleu" in a)
        if "à ivo" in a or "à mira" in a
        else None,
        "promise": ("jamais" in b and "toujours" not in b)
        if "ouvrir" in b and ("jamais" in b or "toujours" in b)
        else None,
        "spoiler": False if "ivo" in c else True if "ash" in c else None,
        "time": (("09:15" in d and "09:30" in e) if ":" in d and ":" in e else None),
        "reveal": ("ash" in f and "ivo" in f) if "ash" in f else None,
        "voice": ("miséricorde" in g and "dette" in h)
        if "miséricorde" in g or "dette" in g
        else None,
    }


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--draft", type=Path, help="Eight French lines in story order.")
    args = p.parse_args()
    data = json.loads(SAMPLE.read_bytes())
    gold = data["draft"]
    if not all(probe(gold).values()) or set(probe(gold)) != {
        item["id"] for item in data["controls"]
    }:
        raise ValueError("Missing controls")
    for pair in data["controls"]:
        values = []
        for field, expected in [("rewrite", True), ("change", False)]:
            trial = gold.copy()
            trial[pair["line"] - 1] = pair[field]
            flags = probe(trial)
            if flags.pop(pair["id"]) is not expected or not all(flags.values()):
                raise ValueError(f"Unexpected decision for {field} on {pair['id']}")
            values.append(round(chrf("\n".join(trial), "\n".join(gold)), 2))
        print(
            json.dumps(
                dict(test=pair["id"], rewrite=values[0], contradiction=values[1])
            )
        )
    if args.draft:
        if not args.draft.is_file() or args.draft.is_symlink():
            p.error("Use a regular text file.")
        with args.draft.open("rb") as f:
            raw = f.read(65537)
        if len(raw) > 65536 or b"\0" in raw:
            p.error("Use up to 64 KiB of UTF-8 text.")
        lines = raw.decode("utf-8-sig").splitlines()
        if len(lines) != len(gold) or any(not line.strip() for line in lines):
            p.error("Provide eight non-empty lines in story order.")
        print(
            json.dumps(
                {
                    k: ("matched" if x else "different") if x is not None else "review"
                    for k, x in probe(lines).items()
                }
            )
        )


if __name__ == "__main__":
    main()
