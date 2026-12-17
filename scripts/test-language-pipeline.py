"""Offline, deterministic checks of the public CLI. See docs/language-lab.md for sources."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def check(condition, detail):
    if not condition:
        raise RuntimeError(detail)


def interruption(exe, root):
    """Kill only our own disposable comparison after the first published result."""
    incoming = root / "incoming"
    results = root / "checkpoints"
    incoming.mkdir()
    for index in range(512):
        (incoming / f"{index:03}.txt").write_text(f"AJAW missing{index}", encoding="utf-8")
    args = [exe, "explore", "batch", root / "palenque/packet.json", "--input-dir", incoming,
            "--out-dir", results, "--json"]
    with subprocess.Popen(args, cwd=root, stdout=subprocess.DEVNULL) as proc:
        deadline = time.monotonic() + 60
        try:
            while proc.poll() is None and time.monotonic() < deadline:
                if next(results.glob("*.json"), None):
                    break
                time.sleep(0.002)
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait(timeout=10)
    check(not (results / "summary.json").exists(), "Run finished before interruption")
    resumed = subprocess.run([*args, "--resume"], cwd=root, capture_output=True, check=True, timeout=180)
    report = json.loads(resumed.stdout)
    check(0 < report["reused"] < 512 and report["computed"] + report["reused"] == 512
          and report["status"] == "complete" and report["provisional"] == 512, report)
    print(f'Recovered {report["reused"]} after interruption, finished {report["computed"]} more.')


def exercise(exe, root, seeds, interrupt):
    env = dict(os.environ, UT_DB_PATH=str(root / "isolated.utdb"), UT_MODEL_DIR=str(root / "packs"))

    def cli(*args):
        result = subprocess.run(
            [exe, "explore", *map(str, args), "--json"], cwd=root,
            env=env, capture_output=True, encoding="utf-8", timeout=180,
        )
        if result.returncode:
            # A batch can return a nonzero status with per-file errors in JSON.
            detail = result.stderr.strip() or result.stdout[:2048]
            raise RuntimeError((args, result.returncode, detail))
        return json.loads(result.stdout)

    curve = cli("lab", "--seed", 2049, "--seeds", seeds, "--out-dir", "generated")
    check(curve["conflicting_gloss"]["controls_withheld"] == seeds * 48, curve)
    check(curve["fixed_four"]["wrong"] == 0, curve)
    for channel in ["text", "printed"]:
        scores = curve[channel]
        check(scores["0"]["abstained"] == 46 * seeds, scores)
        check(scores["8"]["correct"] == 46 * seeds, scores)
        for score in scores.values():
            check(score["controls_withheld"] == 2 * seeds and not score["wrong"]
                  and not score["controls_guessed"], score)

    def study(name, training, question, anchors, missing, added=None):
        # Keep the original evidence and spelling choices available for inspection.
        folder = root / name
        inputs = folder / "questions"
        inputs.mkdir(parents=True)
        source = folder / "evidence.txt"
        packet = folder / "packet.json"
        output = folder / "results"
        source.write_text(training, encoding="utf-8")
        (inputs / "query.txt").write_text(question, encoding="utf-8")
        cli("new", packet, "--file", source)

        def cite(token, gloss, line):
            cli("anchor", packet, "--document", 1, "--line", line,
                "--signal", token, "--meaning", gloss, "--kind", "glossary")

        def measure(resume, expected, unknown):
            before = packet.read_bytes()
            args = ["batch", packet, "--input-dir", inputs, "--out-dir", output]
            report = cli(*args, *(["--resume"] if resume else []))
            check(report["computed"] == 1 and report["total"] == 1, report)
            result = output / report["files"][0]["result"]
            rows = json.loads(result.read_text(encoding="utf-8"))["comparison"]["readings"]
            found = {r["signal"]: r["alternatives"] for r in rows if r["status"] == "provisional"}
            withheld = {r["signal"]: r["status"] for r in rows if r["status"] != "provisional"}
            check(withheld == unknown, rows)
            check(found == {token: {meaning: [[1, line]]} for token, meaning, line in expected
                            if token in question.split()}, rows)
            check(cli(*args, "--resume")["reused"] == 1, name)
            check(packet.read_bytes() == before, "A query changed the evidence")
            return {"proposals": found, "withheld": withheld}

        for anchor in anchors:
            cite(*anchor)
        stages = [measure(False, anchors, missing)]
        if added:
            cite(*added)
            stages.append(measure(True, anchors + [added], {}))
        return stages

    # Selected sign transcriptions, manually segmented, not images or independent translations.
    title = "K’UH AJAW KAN"
    raw = study("palenque", "K’UH(UL) to ko TAN AJAW", title,
                [("AJAW", "lord", 1), ("K’UH(UL)", "divine", 1)],
                {"K’UH": "unseen", "KAN": "unseen"})
    normalized = study("palenque-edited", "K’UH to ko TAN AJAW", title,
                       [("AJAW", "lord", 1), ("K’UH", "divine", 1)], {"KAN": "unseen"})
    # A shuffled list of nouns, not a Navajo sentence.
    navajo = study("navajo", "dibé\nayání\ngah", "gah dibé ayání",
                   [("dibé", "sheep", 1), ("ayání", "bison", 2)],
                   {"gah": "unanchored"}, ("gah", "rabbit", 3))
    report = {"generated": curve, "maya_raw": raw, "maya_edited": normalized, "navajo": navajo}
    text = json.dumps(report, indent=2, ensure_ascii=False)
    (root / "report.json").write_text(text + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2))
    if interrupt:
        interruption(exe, root)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", type=Path, required=True)
    parser.add_argument("--seeds", type=int, default=24)
    parser.add_argument("--out", type=Path, help="New folder for evidence, images, scores and checkpoints")
    parser.add_argument("--interrupt", action="store_true", help="Also force-stop and resume a 512-file run")
    opts = parser.parse_args()
    binary = opts.translator.resolve(strict=True)
    if opts.out:
        opts.out.mkdir(parents=True)
        exercise(binary, opts.out.resolve(), opts.seeds, opts.interrupt)
    else:
        with tempfile.TemporaryDirectory() as scratch:
            exercise(binary, Path(scratch), opts.seeds, opts.interrupt)
