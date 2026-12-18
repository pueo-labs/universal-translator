"""Compare automatic source labels on one sentence and on a longer passage.

A passage is up to eight consecutive sentences from a pinned treebank file. It
never crosses a document boundary where the file marks one. Languages without a
profile in the app measure false routes: the right answer for them is to
withhold. Only reads local, pinned data.
"""

import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import identification  # noqa: E402

PROFILED = {"es", "pt", "pl", "da", "no", "ca", "cs", "sv", "hr", "sl", "sk", "lv", "lt", "et", "hu", "af", "is", "gl"}
SENTENCES = 8
LIMIT = 40


def passages(folder, source):
    name = source["url"].rsplit("/", 1)[-1]
    data = (folder / name).read_bytes()
    if len(data) > 16_000_000 or hashlib.sha256(data).hexdigest() != source["sha256"]:
        raise ValueError(f"Expected the reference snapshot of {name}")
    blocks, current = [], []
    for line in data.decode("utf-8").splitlines():
        if line.startswith("# newdoc") and current:
            blocks.append(current)
            current = []
        if line.startswith("# text ="):
            text = line[len("# text =") :].strip()
            if text:
                current.append(text)
            if len(current) == SENTENCES:
                blocks.append(current)
                current = []
    if current:
        blocks.append(current)
    unique = {" ".join(block): block for block in blocks if len(block) >= 3}
    order = sorted(unique, key=lambda s: hashlib.sha256(("passages:" + s).encode()).digest())
    return [unique[key] for key in order[:LIMIT]]


def tally(code, guess, counts):
    if guess == "und":
        counts["withheld"] += 1
    elif guess == code:
        counts["match"] += 1
    else:
        counts["different"] += 1
        counts["as " + guess] += 1


def main():
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--translator", type=Path, default=identification.INSTALLED)
    parser.add_argument("--corpus", type=Path, required=True)
    args = parser.parse_args()
    exe = args.translator.resolve(strict=True)
    sources = json.loads((HERE / "identification-passages.json").read_text(encoding="utf-8"))
    report = {}
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        for source in sources:
            code = source["url"].rsplit("/", 1)[-1].split("_")[0]
            first, whole = Counter(), Counter()
            chosen = passages(args.corpus, source)
            for block in chosen:
                tally(code, identification.decision(exe, work, block[0]), first)
                tally(code, identification.decision(exe, work, " ".join(block)), whole)
            report[code] = {
                "profiled": code in PROFILED,
                "passages": len(chosen),
                "first_sentence": dict(sorted(first.items())),
                "passage": dict(sorted(whole.items())),
            }
    print(json.dumps(report, indent=1, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
