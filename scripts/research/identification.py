"""Compare automatic labels with treebank labels. Only reads local, pinned data."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
INSTALLED = (
    HERE.parents[1] / "bin" / ("translator.exe" if os.name == "nt" else "translator")
)


def records(folder, source):
    name = source["url"].rsplit("/", 1)[-1]
    path = folder / name
    if path.stat().st_size > 16_000_000:
        raise ValueError(f"Unexpected size for {name}")
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != source["sha256"]:
        raise ValueError(f"Expected the reference snapshot of {name}")
    lines = {
        s[len("# text =") :].strip()
        for s in data.decode("utf-8").splitlines()
        if s.startswith("# text =")
    }
    return sorted(lines - {""}, key=lambda s: hashlib.sha256(s.encode()).digest())


def decision(exe, folder, text):
    # Pass a local file, never corpus contents as command switches or paths.
    sample = folder / "source.txt"
    original = text.encode("utf-8")
    sample.write_bytes(original)
    raw = subprocess.run(
        [str(exe), "detect", str(sample), "--json"],
        cwd=folder,
        capture_output=True,
        check=True,
        timeout=20,
    )
    result = json.loads(raw.stdout)
    if sample.read_bytes() != original or result["format"] != "txt":
        raise ValueError("The detector did not preserve the text input")
    end = 0
    for span in result["spans"]:
        if not end <= span["start"] < span["end"] <= len(original):
            raise ValueError("Invalid span boundaries")
        original[span["start"] : span["end"]].decode("utf-8")
        end = span["end"]
    if (result["lang"] != "und") != (result["status"] == "identified"):
        raise ValueError("Inconsistent automatic source status")
    return result["lang"]


def compare(exe, source, lines, prefix):
    code = source["url"].rsplit("/", 1)[-1].split("_")[0]
    counts = Counter(match=0, different=0, withheld=0)
    with tempfile.TemporaryDirectory() as directory:
        for line in lines:
            guess = decision(exe, Path(directory), line[:prefix] if prefix else line)
            counts[
                "withheld"
                if guess == "und"
                else "match"
                if guess == code
                else "different"
            ] += 1
    return code, counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", type=Path, default=INSTALLED)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--corpus", type=Path)
    group.add_argument("--self-test", action="store_true")
    parser.add_argument("--start", type=int, default=0)
    parser.add_argument("--count", type=int, default=100)
    parser.add_argument("--prefix", type=int, default=0)
    args = parser.parse_args()
    if args.start < 0 or args.count < 1 or not 0 <= args.prefix <= 4096:
        parser.error(
            "Use a positive count, nonnegative start and 0 to 4096 prefix characters."
        )
    exe = args.translator.resolve(strict=True)
    if args.self_test:
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            data = "# text = Tämä on uusi teksti.\n# text =Ääni Ääni Ääni Ääni\n# text = OK\n".encode()
            source = {
                "url": "fi_test.conllu",
                "sha256": hashlib.sha256(data).hexdigest(),
            }
            path = folder / source["url"]
            path.write_bytes(data)
            code, scores = compare(exe, source, records(folder, source), 0)
            if code != "fi" or scores != Counter(match=1, different=0, withheld=2):
                raise ValueError(f"Unexpected test labels {scores}")
            path.write_bytes(data + b"changed")
            try:
                records(folder, source)
            except ValueError:
                print(
                    "Source decisions, byte boundaries and snapshot validation passed."
                )
                return
            raise ValueError("A modified snapshot was accepted")
    manifest = (HERE / "identification-sources.json").read_bytes()
    tasks = []
    for src in json.loads(manifest):
        sample = records(args.corpus, src)[args.start : args.start + args.count]
        if len(sample) != args.count:
            parser.error(f"Sample exceeds available sentences for {src['url']}")
        tasks.append((exe, src, sample, args.prefix))
    with ThreadPoolExecutor(max_workers=4) as pool:
        results = dict(pool.map(lambda task: compare(*task), tasks))
    print(
        json.dumps(
            {
                "schema": 1,
                "binary_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
                "manifest_sha256": hashlib.sha256(
                    manifest.replace(b"\r\n", b"\n")
                ).hexdigest(),
                "start": args.start,
                "count": args.count,
                "prefix": args.prefix,
                "scores": results,
            },
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
