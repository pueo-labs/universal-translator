"""Measure one explicitly selected llama.cpp configuration and optional timed transcription."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import time

SENTENCE = "Review the budget of 125 euros."


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--translator", required=True, type=Path)
    p.add_argument("--recording", type=Path)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--device", default="auto")
    p.add_argument("--threads", type=int)
    p.add_argument("--backend", choices=["index:q4", "index:q6", "hy-mt3:7b"], default="index:q4")
    p.add_argument("--trials", type=int, default=2, choices=range(1, 21))
    p.add_argument("--speech-only", action="store_true")
    args = p.parse_args()
    if args.speech_only and not args.recording:
        p.error("Choose a recording for --speech-only")
    cli = args.translator.resolve(strict=True)
    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    env = dict(os.environ, UT_DB_PATH=str(out / "test.utdb"), UT_MODEL_DIR=str(out / "registry"),
               UT_LLAMA_DEVICE=args.device)
    if args.threads is not None:
        env["UT_LLAMA_THREADS"] = str(args.threads)

    def run(*params):
        data = subprocess.run([cli, *map(str, params), "--json"], stdout=subprocess.PIPE, env=env, timeout=2100)
        if data.returncode:
            raise RuntimeError(data.stdout.decode("utf8", errors="replace")[:1000])
        return json.loads(data.stdout)

    doctor = run("doctor")
    report = {k: doctor.get(k) for k in ("os", "arch", "cpu_threads", "total_ram_bytes", "memory_limit_bytes",
                                         "available_ram_bytes", "recording_models_found")}
    report.update(version=run("--version")["version"], kernel=platform.release(),
                  cli_sha256=hashlib.sha256(cli.read_bytes()).hexdigest())
    if args.recording:
        with args.recording.open("rb") as f:
            source = hashlib.file_digest(f, "sha256").hexdigest()
        start = time.monotonic()
        tr = run("transcribe", args.recording, "--from", "auto", "--asr", "parakeet",
                 "--out", out / "source.ut-transcript.json")["transcript"]
        elapsed = round((time.monotonic()-start)*1000)
        items = [x for x in tr["units"] if x["kind"] != "silence"]
        report["speech"] = dict(sha256=source, captions=len(items), elapsed_ms=elapsed,
                                duration_ms=tr["duration_ms"], real_time_factor=round(elapsed/max(1, tr["duration_ms"]), 3),
                                text_sha256=hashlib.sha256("\n".join(x["text"] for x in items).encode()).hexdigest())
    if not args.speech_only:
        options = ("--backend", args.backend, "--from", "en", "--to", "de")
        stats = run("eval", "quick", *options, "--trials", args.trials, "--text", SENTENCE)
        text = run("text", SENTENCE, *options)
        samples = stats["samples"]
        if (len(samples) != 3 * args.trials or any(x["matches_first"] is False or x["warning_count"] for x in samples)
                or "125" not in text["translation"] or text["warnings"]):
            raise RuntimeError("Inconsistent translation or QA warning")
        report.update(requested_device=args.device, worker_threads=env.get("UT_LLAMA_THREADS", "runtime default"),
                      backend=args.backend, translation=text["translation"], quick=stats)
    (out/"report.json").write_text(json.dumps(report, indent=2, ensure_ascii=False), encoding="utf8")
    print(out/"report.json")


if __name__ == "__main__":
    main()
