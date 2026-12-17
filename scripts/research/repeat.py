"""Fixed regression tests plus new compositional trials. Only local CLI and Python stdlib."""

import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
INSTALLED = (
    HERE.parent.parent / "bin" / ("translator.exe" if os.name == "nt" else "translator")
)
FIXED = 48
_summary = importlib.util.spec_from_file_location("summary", HERE / "summary.py")
summary = importlib.util.module_from_spec(_summary)
_summary.loader.exec_module(summary)


def save(path, value):
    temp = path.with_suffix(".part")
    temp.write_text(
        json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    temp.replace(path)


def validate(run, expected, seed):
    if run["seeds"] != expected or run["seed"] != seed:
        raise ValueError("The requested seed or trial count differs.")
    if run["conflicting_gloss"]["controls_withheld"] != 48 * expected:
        raise ValueError("Conflicting evidence did not stop the solver.")
    for mode in ("text", "printed"):
        scores = run[mode]
        for count in ("0", "1", "2", "4", "8"):
            row = scores[count]
            if (
                row["wrong"]
                or row["controls_guessed"]
                or row["controls_withheld"] != expected * 2
                or row["correct"] + row["abstained"] != expected * 46
            ):
                raise ValueError(
                    f"Unexpected reading or missing case at {mode} with {count} examples."
                )
        if scores["0"]["correct"] or scores["8"]["abstained"]:
            raise ValueError(f"Evidence or coverage failure for {mode}.")
    if run["text"] != run["printed"]:
        raise ValueError("Disagreement between printed and written trials.")
    return {
        "four": run["text"]["4"]["correct"],
        "fixed_four": run["fixed_four"]["correct"],
        "eight": run["text"]["8"]["correct"],
        "controls": run["text"]["8"]["controls_withheld"],
        "orders": run["word_orders"],
        "conflicts": run["conflicting_gloss"]["controls_withheld"],
    }


def run(a):
    tool = a.translator.resolve(strict=True)
    home = a.history.resolve()
    home.mkdir(parents=True, exist_ok=True)
    date = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    work = home / date
    work.mkdir()
    started = time.perf_counter()
    results = {
        "schema": 1,
        "state": "running",
        "timestamp": date,
        "seed": a.seed,
        "count": a.count,
        "api_calls": 0,
    }
    log = work / "run.json"
    save(log, results)
    print("Run", work, flush=True)

    def command(name, *args):
        p = subprocess.run(
            args,
            timeout=360,
            capture_output=True,
            cwd=work,
            env=dict(
                os.environ,
                UT_DB_PATH=str(work / "local.utdb"),
                UT_MODEL_DIR=str(work / "local-models"),
                PYTHONUTF8="1",
            ),
        )
        (work / (name + ".log")).write_bytes(p.stdout + b"\n" + p.stderr)
        if p.returncode:
            raise RuntimeError(f"{name} exited {p.returncode}. See {name}.log")
        return p.stdout

    def lab(name, seed, count):
        out = command(
            name,
            tool,
            "explore",
            "lab",
            "--seed",
            str(seed),
            "--seeds",
            str(count),
            "--out-dir",
            work / name,
            "--json",
        )
        return validate(json.loads(out), count, seed)

    try:
        results["phase"] = "startup"
        history = []
        for other in sorted(home.glob("*/run.json"), reverse=True):
            try:
                if (
                    other.is_symlink()
                    or not other.is_file()
                    or other.stat().st_size > 65536
                ):
                    continue
                item = json.loads(other.read_text(encoding="utf-8"))
                if (
                    item["schema"] == 1
                    and item.get("state") == "pass"
                    and type(item["fixed"]["four"]) is int
                    and isinstance(item.get("timestamp"), str)
                ):
                    history.append(item)
                    break
            except (ValueError, KeyError, OSError, TypeError):
                continue
        previous = history[0] if history else None
        results["previous_success"] = previous["timestamp"] if previous else None
        results["cli"] = json.loads(command("version", tool, "--version", "--json"))[
            "version"
        ]
        results["binary_sha256"] = hashlib.sha256(tool.read_bytes()).hexdigest()
        suite = (HERE.parent / "test-language-pipeline.py").resolve(strict=True)
        results["suite_sha256"] = hashlib.sha256(suite.read_bytes()).hexdigest()
        results["phase"] = "fixed examples"
        save(log, results)
        command(
            "examples",
            sys.executable,
            "-I",
            "-B",
            suite,
            "--translator",
            tool,
            "--out",
            work / "fixed",
            "--seeds",
            str(FIXED),
            *(["--interrupt"] if a.interrupt else []),
        )
        fixed = json.loads((work / "fixed" / "report.json").read_text(encoding="utf-8"))
        results["fixed"] = validate(fixed["generated"], FIXED, 2049)
        results["phase"] = "documents"
        save(log, results)
        command(
            "documents",
            sys.executable,
            "-I",
            "-B",
            HERE / "documents.py",
            tool,
            work / "documents",
        )
        results["documents"] = json.loads(
            (work / "documents" / "scores.json").read_bytes()
        )
        results["phase"] = "Linear B"
        save(log, results)
        command(
            "linear",
            sys.executable,
            "-I",
            "-B",
            HERE / "linear.py",
            tool,
            work / "linear",
        )
        results["phase"] = "rule research"
        save(log, results)
        command(
            "claim",
            sys.executable,
            "-I",
            "-B",
            HERE / "claims.py",
            "--seed",
            str(a.seed % (2**32)),
            "--archive",
            work / "families",
        )
        command(
            "verification",
            sys.executable,
            "-I",
            "-B",
            HERE / "claim_checks.py",
            "--archive",
            work / "families",
        )
        results["phase"] = "word patterns"
        save(log, results)
        command(
            "patterns",
            sys.executable,
            "-I",
            "-B",
            HERE / "claim_checks.py",
            "--translator",
            tool,
            "--work",
            work / "patterns",
            "--seed",
            str(a.seed),
            "--count",
            str(a.count),
        )
        results["patterns"] = json.loads(
            (work / "patterns" / "report.json").read_bytes()
        )
        results["phase"] = "unseen languages"
        save(log, results)
        try:
            results["fresh"] = lab("fresh", a.seed, a.count)
        except Exception:
            # Save the smallest single-seed counterexample we can reproduce.
            for i in range(a.count):
                seed = a.seed + i
                try:
                    validate(
                        json.loads(
                            command(
                                "probe",
                                tool,
                                "explore",
                                "lab",
                                "--seed",
                                str(seed),
                                "--seeds",
                                "1",
                                "--json",
                            )
                        ),
                        1,
                        seed,
                    )
                except Exception:
                    results["failed_seed"] = seed
                    save(log, results)
                    lab("failed-example", seed, 1)
                    break
            raise
        if previous:
            results["phase"] = "fixed comparison"
            results["change_at_four"] = (
                results["fixed"]["four"] - previous["fixed"]["four"]
            )
            if results["change_at_four"] < 0:
                raise ValueError("Coverage dropped on the fixed four-example test.")
        results["phase"] = "complete"
        results["state"] = "pass"
        print("Passed fixed, Maya, Navajo, Linear B, rule checks and fresh studies.")
        print(
            "Fixed comparisons recovered at four labels",
            results["fixed"]["four"],
            "change",
            results.get("change_at_four", "baseline"),
        )
        print("Word patterns", results["patterns"])
        print("New trial", results["fresh"])
    except Exception as exc:
        results.update(state="fail", error=str(exc))
        print("FAILED", results["phase"], str(exc), file=sys.stderr)
        print("Replay with --seed", a.seed, "--count", a.count, file=sys.stderr)
        raise
    finally:
        results["seconds"] = round(time.perf_counter() - started, 3)
        save(log, results)
        with (work / "summary.html").open("x", encoding="utf-8") as page:
            page.write(summary.report(results))
        print("Summary", work / "summary.html")
        print(results["seconds"], "seconds, no model or paid service")
    return work


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", type=Path, default=INSTALLED)
    parser.add_argument("--history", type=Path, default=Path.cwd() / "language-runs")
    parser.add_argument("--seed", type=int, default=secrets.randbelow(1 << 52) + 10000)
    parser.add_argument("--count", type=int, default=240)
    parser.add_argument(
        "--interrupt",
        action="store_true",
        help="Stop and resume only the runner's test process",
    )
    a = parser.parse_args()
    if not 1 <= a.count <= 1000 or not 0 <= a.seed < 2**64 - a.count:
        parser.error("Use 1 to 1000 seeds in the unsigned 64-bit range.")
    run(a)
