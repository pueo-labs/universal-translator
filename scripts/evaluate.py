"""Frozen synthetic challenge set. The default pass requires only Python and the CLI."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import time

DATA = Path(__file__).resolve().parents[1] / "docs" / "eval" / "v1.json"


def digest(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def write(path, data):
    with path.open("x", encoding="utf8") as f:
        json.dump(data, f, ensure_ascii=False, indent=2)


def words(value):
    return re.findall(r"\w+", value.casefold())


def edits(expected, observed):
    """Word edit distance after punctuation and case normalization only."""
    source, target = words(expected), words(observed)
    row = list(range(len(target) + 1))
    for n, a in enumerate(source, 1):
        prev, row = row, [n]
        for i, b in enumerate(target):
            row.append(min(row[-1] + 1, prev[i + 1] + 1, prev[i] + (a != b)))
    return {"edits": row[-1], "words": len(source)}


def missing(case, text):
    return [pattern for pattern in case["checks"] if not re.search(pattern, text, re.I)]


def validate(data):
    if data["version"] != 1 or data["directions"] != {"A": ["en", "de"], "B": ["de", "en"]}:
        raise ValueError("Unknown suite version or direction")
    ids = set()
    sources = set()
    for case in data["cases"] + data["unknown"]:
        name = case["id"]
        if not re.fullmatch("[a-z0-9-]+", name) or name in ids:
            raise ValueError("Duplicate or unsafe case name")
        ids.add(name)
    for case in data["cases"]:
        if case["speaker"] not in data["directions"] or case["split"] not in {"dev", "test"}:
            raise ValueError("Invalid speaker or split")
        if "control" in case:
            if case["control"] not in {"silence", "noise"} or case.get("source"):
                raise ValueError("Invalid negative control")
            continue
        if not case["checks"] or missing(case, case["reference"]) or case["source"] in sources:
            raise ValueError(f"Check the reference and split for {case['id']}")
        sources.add(case["source"])
    if edits("A B", "A C D") != {"edits": 2, "words": 2}:
        raise RuntimeError("Distance control failed")


def run_unknown(data, out, cli):
    readings = []
    for case in data["unknown"]:
        result = cli("detect", case["text"])
        readings.append({"id": case["id"], "expected": case["lang"], "actual": result["lang"],
                         "status": result["status"], "ok": result["lang"] == case["lang"]})
    recipe = data["encounter"]
    score = cli("first-contact", "benchmark", "--seeds", recipe["seeds"], "--budget", recipe["budget"])
    controls = cli("first-contact", "contamination")
    # Use only cited training observations. Never pass expected glosses for the query.
    archive = data["archive"]
    source = out / "witness.txt"
    packet = out / "witness.json"
    source.write_text("\n".join(archive["witnesses"]), encoding="utf8")
    cli("explore", "new", packet, "--file", source)
    query = archive["heldout_line"]
    signals = archive["witnesses"][query - 1].split()

    def anchor(line, signal, gloss):
        if line == query:
            raise ValueError("Query leaked into evidence")
        cli("explore", "anchor", packet, "--document", 1, "--line", line,
            "--signal", signal, "--meaning", gloss, "--kind", "parallel")

    def probe():
        items = {f["signal"]: f for f in cli("explore", "report", packet)["findings"]}
        if items["[?]"]["status"] != "unreadable":
            raise RuntimeError("Damage was interpreted")
        return [items[s]["alternatives"] for s in signals]

    before = probe()
    for row in archive["anchors"]:
        anchor(*row)
    after = probe()
    anchor(3, "selo", "bring")
    conflict = probe()
    cli("explore", "undo", packet)
    restored = probe()
    evidence_ok = (before == [[], []] and after == [[s] for s in archive["expected"]]
                   and set(conflict[0]) == {"bring", "take"} and restored == after)
    ok = (all(r["ok"] for r in readings) and evidence_ok and score["restart_and_adapter_swap_invariant"]
          and score["tone_modality_verified"] and controls["bijective_relabel_invariance_ok"]
          and controls["negative_markov_abstention_rate"] == controls["isomorphism_abstention_rate"] == 1
          and controls["no_evidence_baseline_accuracy"] == 0
          and all(p["correction_recovery_ok"] and p["wrong_confident_rate"] == 0 for p in score["policies"]))
    return dict(ok=ok, identification=readings, benchmark=score, controls=controls,
                archive=dict(before=before, after=after, conflict=conflict, restored=restored, ok=evidence_ok))


def run_voice(data, out, cli, args):
    import numpy as np
    from local_voice import Speech, RATE, ASR, VOICES, save, read_wav
    from importlib.metadata import version

    engine = Speech(args.models)
    rng = np.random.default_rng(1701)
    selected = [c for c in data["cases"] if args.split == "all" or args.split == c["split"]]
    rows, chunks = {}, []
    # Both tracks reference the very same source samples and boundaries.
    gold, heard = [], []
    offset = 0
    for case in selected:
        name, speaker = case["id"], case["speaker"]
        lang, target = data["directions"][speaker]
        if "control" in case:
            signal = np.zeros(2 * RATE, dtype=np.float32)
        else:
            signal = engine.say(case["source"], lang)
        if "noise_db" in case or case.get("control") == "noise":
            signal += rng.normal(0, 10 ** (case.get("noise_db", -31) / 20), len(signal))
        path = out / (name + ".wav")
        save(path, signal)
        source = read_wav(path)
        start = time.perf_counter()
        prediction = engine.hear(source)
        row = rows[name] = dict(split=case["split"], lang=lang, target=target, transcript=prediction,
                                sha256=digest(path), asr_ms=round(1000 * (time.perf_counter() - start)))
        if "control" in case:
            row["abstention_ok"] = not prediction
        else:
            row["asr"] = edits(case["source"], prediction)
        timing = dict(id=name, speaker=speaker, start_ms=offset * 1000 // RATE,
                      end_ms=(offset + len(source)) * 1000 // RATE)
        gold.append(dict(**timing, text=case.get("source")))
        heard.append(dict(**timing, text=prediction or None))
        gap = np.zeros(RATE // 4, dtype=np.float32)
        chunks.extend((source, gap))
        offset += len(source) + len(gap)
    recording = out / "conversation.wav"
    save(recording, np.concatenate(chunks))
    # A separate continuous pass exposes missing turns. No gold words go to the recognizer.
    continuous = engine.hear(np.concatenate(chunks))
    ref = " ".join(c["source"] for c in selected if "source" in c)
    for route, blocks in [("text", gold), ("speech", heard)]:
        packet = out / (route + ".json")
        write(packet, dict(schema_version=1, mode="conversation", source_sha256=digest(recording),
                           recognizer="Synthetic source script" if route == "text" else ASR, blocks=blocks))
        start = time.perf_counter()
        result = cli("replay", packet, "--file", recording, "--from", "en", "--to", "de",
                     "--backend", args.backend, "--out", out / (route + ".vtt"))
        write(out / (route + "-results.json"), result)
        print(route, round(time.perf_counter() - start, 2), "s", flush=True)
        for case, block in zip(selected, result["blocks"], strict=True):
            name = case["id"]
            row = rows[name]
            if block["original"]["id"] != name or block["to"] != row["target"]:
                raise ValueError("Mismatched direction or turn")
            translated = block["translation"] or ""
            if "control" in case:
                if translated:
                    row["abstention_ok"] = False
                continue
            output = row[route] = {"translation": translated, "missed": missing(case, translated),
                                   "warnings": [w["code"] for w in block["warnings"]]}
            if translated:
                dest = out / (name + "-" + route + "-voice.wav")
                start = time.perf_counter()
                save(dest, engine.say(translated, row["target"]))
                output["synthesis_ms"] = round(1000 * (time.perf_counter() - start))
                decoded = engine.hear(read_wav(dest))
                output.update(sha256=digest(dest), readback=decoded, readback_missed=missing(case, decoded),
                              tts_asr=edits(translated, decoded))
    return dict(backend=args.backend, versions={p: version(p) for p in ["numpy", "sherpa-onnx", "piper-tts", "onnxruntime"]},
                asr=ASR, voices=VOICES, continuous=continuous, continuous_errors=edits(ref, continuous), cases=rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--models", type=Path)
    parser.add_argument("--backend")
    parser.add_argument("--split", choices=["dev", "test", "all"], default="dev")
    args = parser.parse_args()
    if bool(args.models) != bool(args.backend) or (args.backend or "").startswith("fake"):
        parser.error("Specify both --models and a real --backend, or neither for offline checks.")
    data = json.loads(DATA.read_text(encoding="utf8"))
    validate(data)
    args.out.mkdir(parents=True, exist_ok=False)
    binary = args.translator.resolve(strict=True)

    def cli(*params):
        return json.loads(subprocess.check_output([str(binary), *map(str, params), "--json"], timeout=900))

    report = dict(dataset=digest(DATA), binary=digest(binary), unknown=run_unknown(data, args.out, cli))
    write(args.out / "unknown.json", report["unknown"])
    if args.models:
        report["voice"] = run_voice(data, args.out, cli, args)
    write(args.out / "report.json", report)
    if not report["unknown"]["ok"]:
        raise SystemExit("Unknown-language check failed. See unknown.json.")
    print(args.out / "report.json")


if __name__ == "__main__":
    main()
