"""Offline held-out forms. Inputs are licensed as specified by the data maintainers."""

from collections import Counter, defaultdict
from hashlib import sha256
from pathlib import Path
import json
import subprocess

import argparse

digests = {
    "eng": "20a191cefdc7cad6fa74b00f49d6f658684f17b14541aae372e5a3d5a8c15c67",
    "fin.1": "0aaebec5dfc5493840321b4457873a3b5b8d4ee0b507c4f13304de3c85a3095f",
    "fin.2": "94c4808def5f9ff60d1ff5b9051b7ace44ec55d818aff9cfd83896a1f4446cb3",
    "tur": "4ae44f4b039c344f7078d8073b968b0d67133d1e9d7e653ce8aba5ed24387957",
}
languages = {"eng": "English", "fin": "Finnish", "tur": "Turkish"}
manifest = {
    "eng": ("66e0e9e8e2dcd196da081a25a48e5c1fe3d8b49b", ["eng"], "N;PL"),
    "tur": ("6c179ace7d2f3d7f3484020e5304c1544d07bb6b", ["tur"], "N;NOM;PL"),
    "fin": ("fe0a2707244ed2ce2fe5d92a4a57c92271b32e1f", ["fin.1", "fin.2"], "N;NOM;PL"),
}


def require(test, why):
    if not test:
        raise ValueError(why)


def save(path, obj):
    path.write_text(json.dumps(obj, ensure_ascii=False, indent=2), encoding="utf-8")


def eligible(code, corpus):
    _, files, tag = manifest[code]
    words = defaultdict(set)
    for f in files:
        path = corpus / f
        require(
            path.is_file()
            and not path.is_symlink()
            and path.stat().st_size <= 65000000,
            f"Expected regular UniMorph input {f}",
        )
        with path.open("rb") as raw:
            digest = sha256()
            for block in iter(lambda: raw.read(1048576), b""):
                digest.update(block)
            require(
                digest.hexdigest() == digests[f],
                f"Unexpected version of {f}. Use the pinned raw file from docs/word-patterns.md.",
            )
            raw.seek(0)
            src = map(lambda line: line.decode("utf-8"), raw)
            for line in src:
                cols = line.rstrip("\n").split("\t")
                if len(cols) != 3 or cols[2] != tag:
                    continue
                a, b, _ = cols
                if all(w.isalpha() and w.islower() and len(w) <= 48 for w in [a, b]):
                    words[a].add(b)
    allowed = [(a, next(iter(bs))) for a, bs in words.items() if len(bs) == 1]
    allowed.sort(
        key=lambda row: sha256(("round-1|" + code + "|" + row[0]).encode()).digest()
    )
    unique = []
    taken = set()
    for a, b in allowed:
        if a in taken or b in taken:
            continue
        taken.update([a, b])
        unique.append((a, b))
    require(len(unique) >= 2048, ("too few for split", code, len(unique)))
    return unique


def pairs(rows):
    return "\n".join(" ".join(p) for p in rows)


def run(exe, folder, code, rows):
    def predict(mode, study):
        return json.loads(
            subprocess.check_output(
                [exe, "explore", "patterns", "--study", study, "--" + mode, "--json"],
                timeout=60,
            )
        )

    results = {}
    for n in [32, 192]:
        totals = {}
        for mode in ["strict", "adaptive"]:
            counts = Counter()
            for i in range(8):
                train = rows[i * 192 : i * 192 + n]
                query = rows[1536 + 64 * i : 1536 + 64 * (i + 1)]
                study = {
                    "schema_version": 1,
                    "adaptive": mode == "adaptive",
                    "examples": pairs(train),
                    "queries": "\n".join(q for q, _ in query) + "\n?\n□",
                }
                part = folder / f"split-{i + 1}"
                part.mkdir(exist_ok=True)
                name = f"{mode}-{n}"
                blank = part / f"{name}.json"
                save(blank, study)
                report = predict(mode, blank)
                preds = report["predictions"]
                require(
                    [p["form"] for p in preds] == [q for q, _ in query] + ["?", "□"],
                    "Unexpected evaluation partition",
                )
                require(
                    all(p["expected"] is None for p in preds),
                    "Unexpected answer in output",
                )
                require(
                    all(
                        p["status"] == "unreadable" and p["proposed"] is None
                        for p in preds[-2:]
                    ),
                    "Damaged form accepted",
                )
                for item, (_, answer) in zip(preds, query):
                    form = item["proposed"]
                    counts[
                        "correct"
                        if form == answer
                        else "withheld"
                        if form is None
                        else "wrong"
                    ] += 1
                save(part / f"{name}-results.json", report)
                save(part / f"{name}-review.json", dict(study, references=pairs(query)))
            totals[mode] = {
                key: counts[key] for key in ("correct", "wrong", "withheld")
            }
            print(languages[code], n, mode, totals[mode], flush=True)
        results[n] = totals
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", required=True, type=Path)
    parser.add_argument("--corpus", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--language", choices=sorted(languages), action="append")
    args = parser.parse_args()
    exe = args.translator.resolve(strict=True)
    args.out.mkdir()
    scores = {}
    for code in dict.fromkeys(args.language or languages):
        rows = eligible(code, args.corpus)
        root = args.out / code
        root.mkdir()
        scores[code] = dict(
            source="https://github.com/unimorph/" + code + "/tree/" + manifest[code][0],
            license="https://creativecommons.org/licenses/by-sa/3.0/",
            eligible=len(rows),
            results=run(exe, root, code, rows),
        )
        save(args.out / "scores.json", scores)


if __name__ == "__main__":
    main()
