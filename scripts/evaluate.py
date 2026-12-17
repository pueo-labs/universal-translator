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


def score_segments(gold, detected):
    """Match by time only. Count unrecognized turns as deletions and extra words as insertions."""
    turns = [b for b in gold if b["text"]]
    speech = [b for b in detected if b["kind"] != "silence"]

    def overlap(a, b):
        return max(0, min(a["end_ms"], b["end_ms"]) - max(a["start_ms"], b["start_ms"]))

    def iou(a, b):
        span = max(a["end_ms"], b["end_ms"]) - min(a["start_ms"], b["start_ms"])
        return overlap(a, b) / max(1, span)

    candidates = sorted(((-iou(a, b), i, j) for i, a in enumerate(turns) for j, b in enumerate(speech)))
    matched, used = {}, set()
    for score, i, j in candidates:
        if -score >= 0.5 and i not in matched and j not in used:
            matched[i] = j
            used.add(j)

    def delta(key):
        offsets = sorted(abs(turns[i][key] - speech[j][key]) for i, j in matched.items())
        if not offsets:
            return None
        return {f"p{q}": offsets[(q * len(offsets) - 1) // 100] for q in (50, 95)}

    false_alarms = [a["id"] for a in gold if not a["text"] and any(overlap(a, b) for b in speech)]
    predicted = " ".join(b["text"] for b in speech if b["kind"] == "speech")
    return dict(expected=len(turns), observed=len(speech), matched=len(matched),
                missed=[a["id"] for i, a in enumerate(turns) if i not in matched],
                extra=len(speech) - len(used), controls_with_activity=false_alarms,
                start_abs_ms=delta("start_ms"), end_abs_ms=delta("end_ms"),
                errors=edits(" ".join(a["text"] for a in turns), predicted))


def validate(data):
    from local_voice import RATE, refine_intervals
    # A weak internal pause competes with a longer one half a second later.
    # Preserve the stronger break. Never split the short second caption.
    t = RATE
    coarse = [(0, 8*t), (9*t, 11*t)]
    fine = [(0, 2*t), (2*t+1000, 2*t+t//2), (3*t, 8*t), (9*t, 10*t), (10*t+200, 11*t)]
    if refine_intervals(coarse, fine) != [(0, 2*t+t//2), (3*t, 8*t), (9*t, 11*t)]:
        raise RuntimeError("Competing pause control failed")
    if refine_intervals(coarse, []) != coarse or refine_intervals([], fine):
        raise RuntimeError("Silence control failed")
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
    speech = dict(id="s", start_ms=0, end_ms=100, text="a b", kind="speech")
    blank = dict(id="b", start_ms=100, end_ms=200, text="", kind="silence")
    found = score_segments([speech, blank], [speech, speech, dict(blank, kind="inaudible")])
    if (found["matched"], found["extra"], found["controls_with_activity"], found["errors"]["edits"]) != (1, 2, ["b"], 2):
        raise RuntimeError("Segment precision control failed")
    empty = score_segments([speech], [blank])
    if empty["missed"] != ["s"] or empty["end_abs_ms"] is not None or empty["errors"]["edits"] != 2:
        raise RuntimeError("Missing turn control failed")


def compare_documents(archive, out, cli):
    """Predict from frozen, disjoint evidence. No query line or gloss is imported."""
    rows = archive["witnesses"]
    query = archive["heldout_line"] - 1
    evidence = [row for i, row in enumerate(rows) if i != query]
    if rows[query] in evidence:
        raise ValueError("Held-out line is present in training")
    mappings = (dict(), {"selo": "zim", "luki": "tor", "navo": "kei", "tari": "lep"})
    outcomes = []
    for trial, mapping in enumerate(mappings):
        def remap(text):
            return " ".join(mapping.get(s, s) for s in text.split())

        train = out / f"training-{trial}.txt"
        test = out / f"separate-{trial}.txt"
        train.write_bytes("\n".join(map(remap, evidence)).encode())
        test.write_bytes((remap(rows[query]) + "\nuna [?]").encode())
        for omit in [None, *range(len(archive["anchors"]))]:
            packet = out / f"training-{trial}-{omit}.json"
            cli("explore", "new", packet, "--file", train)
            omitted = None
            for i, (number, form, gloss) in enumerate(archive["anchors"]):
                if number == query + 1:
                    raise ValueError("Held-out anchor")
                if i == omit:
                    omitted = remap(form)
                    continue
                cli("explore", "anchor", packet, "--document", 1, "--line", number - (number > query + 1),
                    "--signal", remap(form), "--meaning", gloss, "--kind", "parallel")
            frozen = digest(packet)
            result = cli("explore", "compare", packet, "--file", test)
            forms = remap(rows[query]).split()
            expected = [[] if f == omitted else [g] for f, g in zip(forms, archive["expected"])] + [[], []]
            observed = [sorted(r["alternatives"]) for r in result["readings"]]
            statuses = [r["status"] for r in result["readings"]]
            correct = (frozen == digest(packet) and result["query_sha256"] == digest(test)
                       and expected == observed and statuses[-2:] == ["unseen", "unreadable"]
                       and result["provisional"] == sum(bool(x) for x in expected))
            outcomes.append(dict(trial=trial, omitted=omitted, ok=correct, result=result))
    return outcomes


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
    # An ambiguous, unspaced query, a missing form and an unreadable token.
    sample, path = out / "splits.txt", out / "splits.json"
    sample.write_text("kalu\nka lu\nkal u\nkazu\nk?lu", encoding="utf8")
    cli("explore", "new", path, "--file", sample)
    original = digest(path)
    splits = [cli("explore", "segment", path, "--document", 1, "--line", i, "--signal", s)
              for i, s in [(1, "kalu"), (4, "kazu"), (5, "k?lu")]]
    split_ok = (digest(path) == original and splits[0]["alternatives"] == [["ka", "lu"], ["kal", "u"]]
                and [s["status"] for s in splits] == ["ambiguous", "unresolved", "unreadable"]
                and not splits[1]["alternatives"] and not splits[2]["alternatives"])
    comparisons = compare_documents(archive, out, cli)
    ok = (all(c["ok"] for c in comparisons) and split_ok and all(r["ok"] for r in readings) and evidence_ok and score["restart_and_adapter_swap_invariant"]
          and score["tone_modality_verified"] and controls["bijective_relabel_invariance_ok"]
          and controls["negative_markov_abstention_rate"] == controls["isomorphism_abstention_rate"] == 1
          and controls["no_evidence_baseline_accuracy"] == 0
          and all(p["correction_recovery_ok"] and p["wrong_confident_rate"] == 0 for p in score["policies"]))
    return dict(ok=ok, comparisons=comparisons, segmentations=splits, identification=readings, benchmark=score, controls=controls,
                archive=dict(before=before, after=after, conflict=conflict, restored=restored, ok=evidence_ok))


def timing_trials(out, cli, engine, gold):
    """Reuse the original clips in another order, adding French and varying turn gaps."""
    import wave
    import numpy as np
    from local_voice import RATE, read_wav, save

    extra = ["La porte est fermée.", "Le prochain train pour Montréal part à midi.",
             "Je voudrais deux billets pour demain matin, s’il vous plaît.", "Le vol pour Paris est à l’heure."]
    order = "fare fr-0 name polarity switch fr-1 finance repeat gate fr-2 negative river positive fr-3 unit correction place noisy"
    root = out / "timing"
    root.mkdir()
    refs = {row["id"]: row["text"] for row in gold if row["text"]}
    clips = {key: read_wav(out / (key + ".wav")) for key in refs}
    for i, text in enumerate(extra):
        key = f"fr-{i}"
        refs[key] = text
        path = root / (key + ".wav")
        save(path, engine.say(text, "fr"))
        clips[key] = read_wav(path)
    cases = [key for key in order.split() if key in refs]
    if set(cases) != set(refs) or len(cases) != len(refs):
        raise ValueError("Missing or duplicated timing case")
    reports = {}
    for name, gap in [("shuffled", 500), ("fast", 40), ("stereo", 500), ("noisy", 500)]:
        reference, chunks = [], []
        offset = 0
        for key in cases:
            clip = clips[key]
            end = offset + len(clip)
            reference.append(dict(id=key, text=refs[key], start_ms=offset // 16, end_ms=end // 16))
            chunks.extend([clip, np.zeros(16 * gap, dtype=np.float32)])
            offset = end + 16 * gap
        samples = np.concatenate(chunks)
        file = root / (name + ".wav")
        if name == "stereo":
            resampled = np.repeat(samples, 3)
            both = np.column_stack([0.95 * resampled, resampled]).clip(-1, 1)
            with file.open("xb") as f, wave.open(f, "wb") as stream:
                stream.setparams((2, 2, 48000, 0, "NONE", ""))
                stream.writeframes((both * 32767).round().astype("<i2").tobytes())
        else:
            if name == "noisy":
                samples += np.random.default_rng(4902).normal(0, 0.012, len(samples))
            save(file, samples)
        start = time.perf_counter()
        tr = cli("transcribe", file, "--asr", "parakeet", "--from", "auto",
                 "--out", root / (name + ".ut-transcript.json"))["transcript"]
        score = score_segments(reference, tr["units"])
        score.update(elapsed_ms=round(1000 * (time.perf_counter() - start)), sha256=digest(file))
        reports[name] = dict(score=score, reference=reference)
        print(name, score, flush=True)
    write(root / "scores.json", reports)
    return {name: row["score"] for name, row in reports.items()}


def caption_sample(out):
    """Make the same three-caption editing exercise from the saved PCM, without re-encoding."""
    import wave
    with (out / "Journey.wav").open("xb") as handle, wave.open(handle, "wb") as dst:
        dst.setparams((1, 2, 16000, 0, "NONE", ""))
        for name in ("fare", "finance", "gate"):
            with wave.open(str(out / (name + ".wav")), "rb") as src:
                if (src.getnchannels(), src.getsampwidth(), src.getframerate()) != (1, 2, 16000):
                    raise ValueError("Unexpected audio format")
                dst.writeframes(src.readframes(src.getnframes()) + bytes(19200))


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
    if args.split == "all":
        caption_sample(out)
    recording = out / "conversation.wav"
    save(recording, np.concatenate(chunks))
    # A separate continuous pass exposes missing turns. No gold words go to the recognizer.
    continuous = engine.hear(np.concatenate(chunks))
    automatic, timing = None, None
    if args.auto_segments:
        start = time.perf_counter()
        transcript = cli("transcribe", recording, "--asr", "parakeet", "--from", "auto",
                         "--out", out / "automatic.ut-transcript.json")["transcript"]
        automatic = score_segments(gold, transcript["units"])
        automatic.update(elapsed_ms=round(1000 * (time.perf_counter() - start)), duration_ms=transcript["duration_ms"])
        write(out / "automatic.json", automatic)
        if args.timing_trials:
            timing = timing_trials(out, cli, engine, gold)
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
                asr=ASR, voices=VOICES, automatic=automatic, timing=timing, continuous=continuous, continuous_errors=edits(ref, continuous), cases=rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--models", type=Path)
    parser.add_argument("--backend")
    parser.add_argument("--split", choices=["dev", "test", "all"], default="dev")
    parser.add_argument("--auto-segments", action="store_true", help="Score automatic boundaries from audio alone")
    parser.add_argument("--timing-trials", action="store_true", help="Also test French, fast turns, stereo and noise")
    args = parser.parse_args()
    if args.timing_trials:
        args.auto_segments = True
    env = None
    if args.auto_segments:
        import os
        import sys
        if not args.models:
            parser.error("--auto-segments needs --models and --backend")
        env = dict(os.environ, UT_VOICE_MODELS=str(args.models.resolve()), UT_VOICE_PYTHON=sys.executable,
                   UT_VOICE_SCRIPT=str(Path(__file__).resolve().with_name("local_voice.py")))
    if bool(args.models) != bool(args.backend) or (args.backend or "").startswith("fake"):
        parser.error("Specify both --models and a real --backend, or neither for offline checks.")
    data = json.loads(DATA.read_text(encoding="utf8"))
    validate(data)
    args.out.mkdir(parents=True, exist_ok=False)
    binary = args.translator.resolve(strict=True)

    def cli(*params):
        return json.loads(subprocess.check_output([str(binary), *map(str, params), "--json"], timeout=900, env=env))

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
