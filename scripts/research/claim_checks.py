"""Replay a research family and test the adapter boundary without live account use."""

from pathlib import Path
from contextlib import ExitStack
from types import SimpleNamespace
import argparse
import subprocess
import importlib.util
import json
import tempfile
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "claims", Path(__file__).resolve().with_name("claims.py")
)
c = importlib.util.module_from_spec(spec)
spec.loader.exec_module(c)


def read_record(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError("Choose an ordinary record file")
    with path.open("rb") as f:
        data = f.read(16385)
    if len(data) > 16384:
        raise ValueError("Oversized record")
    record = json.loads(data)
    if type(record.get("seed")) is not int or not 0 <= record["seed"] < 2**32:
        raise ValueError("Invalid seed")
    return record


def replay(path):
    record = read_record(path)
    pairs, tests = c.trial(record["seed"])
    prompt = c.prompt_for(pairs)
    if record.get("parent"):
        parent = next(
            (
                p
                for p in path.parent.glob("[0-9]*.json")
                if c.digest(read_record(p)) == record["parent"]
            ),
            None,
        )
        if parent is None:
            raise ValueError("Missing original proposal")
        prev = read_record(parent)
        if (
            prev.get("parent")
            or prev["seed"] != record["seed"]
            or prev["provider"] != "ollama"
            or record["provider"] != "ollama"
            or prev["model"] != record["model"]
            or replay(parent) != "refuted"
        ):
            raise ValueError("Invalid repair history")
        if prev["candidate"] != record["prior_rule"] or prev["status"] != "refuted":
            raise ValueError("Broken revision history")
        prompt = c.feedback(pairs, prev["candidate"])
    if (
        record["family"] != c.FAMILY
        or record["checker"] != c.CHECKER
        or record["training"] != pairs
        or c.digest(tests) != record["test_sha256"]
        or c.digest(prompt) != record["prompt_sha256"]
    ):
        raise ValueError("Evidence/checker mismatch")
    if record["status"] in ("unverified", "pending"):
        return record["status"]
    candidate = c.parse(json.dumps(record["candidate"]))
    verdict = c.grade(candidate, pairs, tests)
    for field, value in verdict.items():
        if value != record[field]:
            raise ValueError("Verdict mismatch")
    return verdict["status"]


def require_failure(call):
    try:
        call()
    except (ValueError, TypeError, RuntimeError, KeyError):
        return
    raise RuntimeError("Expected a refusal")


def check_runtime_limits():
    # Simulate a server with a remote alias or missing metadata. No prompt may be sent.
    def chat():
        return c.send_chat("ollama", c.LOCAL_MODELS[0], "synthetic")

    for extra in (
        {"remote_host": "external"},
        {"remote_model": "external"},
        {"modelfile": "REMOTE external"},
    ):
        with patch.object(
            c, "local_request", return_value={"details": {"format": "gguf"}, **extra}
        ) as request:
            require_failure(chat)
            request.assert_called_once_with(
                "/api/show", {"model": c.LOCAL_MODELS[0]}, 256 * 1024
            )
    with patch.object(c, "local_request", return_value={}) as request:
        require_failure(chat)
        request.assert_called_once()
    with patch.object(
        c,
        "local_request",
        side_effect=[
            {"details": {"format": "gguf"}},
            {"message": {"content": "reply"}},
        ],
    ) as request:
        require_failure(lambda: c.send_chat("ollama", "other", "synthetic"))
        require_failure(lambda: c.send_chat("unknown", c.LOCAL_MODELS[0], "synthetic"))
        request.assert_not_called()
        if chat() != "reply" or request.call_count != 2:
            raise ValueError("Unexpected call count or result")
        path, body, limit = request.call_args.args
        if (
            path != "/api/chat"
            or body["options"]["num_ctx"] != 4096
            or body["options"]["num_predict"] != 192
            or body["keep_alive"] != "30s"
            or body["stream"]
            or limit != 65536
        ):
            raise ValueError("Missing inference limits")
    with patch.object(c.http.client, "HTTPConnection") as create:
        conn = create.return_value
        conn.getresponse.return_value.status = 302
        require_failure(chat)
        create.assert_called_once_with("127.0.0.1", 11434, timeout=180)
        conn.request.assert_called_once()
        conn.close.assert_called_once()


def test():
    check_runtime_limits()
    for seed in range(1000):
        pairs, tests = c.trial(seed)
        rule = c.parse(c.local(pairs))
        grade = c.grade(rule, pairs, tests)
        if (
            grade["correct"] != 128
            or grade["status"] != "passed_tests"
            or grade["damaged_withheld"] != 2
        ):
            raise RuntimeError("Check failed on seed " + str(seed))
    for bad in [
        "{}",
        "null",
        "run shell",
        '{"edge":"prefix","old":"","new":"a","new":"a"}',
        '{"edge":"prefix","old":"","new":"abcdef"}',
        '{"edge":"prefix","old":"x","new":"b","tool":"exec"}',
    ]:
        require_failure(lambda: c.parse(bad))
    pairs, tests = c.trial(2049)
    text = c.local(pairs)
    if c.grade(c.parse(text), pairs, c.trial(1)[1])["status"] != "refuted":
        raise RuntimeError("Wrong rule was accepted")
    with ExitStack() as context:
        tmp = context.enter_context(tempfile.TemporaryDirectory())
        remote = context.enter_context(patch.object(c, "send_chat"))
        connect = context.enter_context(patch("socket.create_connection"))
        launch = context.enter_context(patch("subprocess.Popen"))
        folder = Path(tmp)
        answer = folder / "candidate.json"
        answer.write_text(text, encoding="utf-8")
        for provider in c.EXTERNAL:
            opt = SimpleNamespace(
                provider=provider,
                model="",
                archive=folder,
                repair=None,
                response=None,
                seed=2049,
            )
            if c.run(opt)["status"] != "exported":
                raise ValueError("External requests must be export-only")
            opt.response = answer
            if c.run(opt)["status"] != "passed_tests":
                raise ValueError("Local answer replay failed")
            opt.response = folder / "missing.json"
            require_failure(lambda: c.proposal(opt, pairs))
        opt.model = "unapproved"
        require_failure(lambda: c.run(opt))
        records = list(folder.glob("*/*/*.json"))
        for path in records:
            if replay(path) != "passed_tests":
                raise RuntimeError("Local replay changed the verdict")
        item = read_record(records[0])
        item["correct"] = 0
        records[0].write_text(json.dumps(item), encoding="utf-8")
        require_failure(lambda: replay(records[0]))
        remote.assert_not_called()
        connect.assert_not_called()
        launch.assert_not_called()
    print(
        "1,000 local rules, 128,000 held-out forms, 2,000 damaged cases and no-spend checks passed."
    )


def native_trials(exe, work, first, count):
    """Keep answers out of the solver process. Save the first mismatch as a study."""

    def run(*flags):
        result = subprocess.run(
            [exe, "explore", "patterns", *flags, "--json"],
            cwd=work,
            timeout=30,
            capture_output=True,
            check=True,
        )
        return json.loads(result.stdout)

    scores = []
    for stage, expected in enumerate([(2, 2, 0), (0, 0, 3), (3, 0, 0)]):
        output = run("--example", str(stage))
        score = tuple(output[k] for k in ("matched", "wrong", "abstained"))
        if score != expected:
            raise RuntimeError(f"Unexpected result after step {stage}, {score}")
        scores.append(score)
    for i in range(count):
        seed = (first + i) % (2**32)
        pairs, tests = c.trial(seed)
        study = dict(
            schema_version=1,
            examples="\n".join(" ".join(row) for row in pairs),
            queries="\n".join(x for x, _ in tests),
        )
        trial_file = work / "current-study.json"
        trial_file.write_text(json.dumps(study), encoding="utf-8")
        output = run("--study", trial_file.name)
        if i == 0:
            (work / "sample-study.json").write_text(
                json.dumps(study, indent=2), encoding="utf-8"
            )
        predictions = output["predictions"]
        if (
            [(p["form"], p["proposed"]) for p in predictions]
            != [tuple(t) for t in tests]
            or any(
                p["check"] != "unchecked" or p["lines"] != [1, 2, 3]
                for p in predictions[:-2]
            )
            or any(p["status"] != "unreadable" for p in predictions[-2:])
        ):
            study["references"] = "\n".join(f"{x} {y}" for x, y in tests if y)
            (work / f"failed-{seed}.json").write_text(
                json.dumps(study, indent=2), encoding="utf-8"
            )
            raise RuntimeError(
                f"Native check failed on seed {seed}. Open failed-{seed}.json in Word patterns."
            )
    trial_file.unlink()
    return {
        "first_seed": first % (2**32),
        "trials": count,
        "predictions": count * 128,
        "controls_withheld": count * 2,
        "swahili": scores,
    }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--archive", type=Path, default=Path.cwd() / "Families")
    p.add_argument("--translator", type=Path)
    p.add_argument("--work", type=Path)
    p.add_argument("--seed", type=int, default=2049)
    p.add_argument("--count", type=int, default=12)
    args = p.parse_args()
    if args.translator or args.work:
        if not (args.translator and args.work and 1 <= args.count <= 1000):
            p.error(
                "Supply --translator and a fresh --work directory with 1 to 1000 trials."
            )
        args.work.mkdir()
        report = native_trials(
            args.translator.resolve(strict=True), args.work, args.seed, args.count
        )
        (args.work / "report.json").write_text(
            json.dumps(report, indent=2), encoding="utf-8"
        )
        print(report)
        raise SystemExit(0)
    test()
    for path in sorted(args.archive.glob("*/*/*.json")):
        print(path.name, replay(path))
