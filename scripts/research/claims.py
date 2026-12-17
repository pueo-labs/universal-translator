"""Offline language research pilot. Generated strings only. No corpus or user prompt input."""

import argparse
import hashlib
import http.client
import json
from pathlib import Path
import random
import re
import time
from datetime import datetime, timezone


EXTERNAL = ("codex", "agy", "grok", "openrouter")
ROUTES = ("local", "ollama", *EXTERNAL)
LOCAL_MODELS = ("qwen3.6:27b", "gemma4:e2b", "gemma4:26b", "ministral-3:8b")
FAMILY = "01-edge-changes"
CHECKER = 1


def digest(value):
    encoded = json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(encoded).hexdigest()


def trial(seed):
    rng = random.Random(seed)
    chars = list("bcdfghjklmnprstvwxyz")
    rng.shuffle(chars)
    edge = rng.choice(["prefix", "suffix"])
    old = rng.choice(["", chars.pop()])
    new = chars.pop() + rng.choice("aeiou")

    def form(affix, root):
        return affix + root if edge == "prefix" else root + affix

    examples = []
    for _ in range(3):
        root = chars.pop() + rng.choice("aeiou") + chars.pop()
        examples.append([form(old, root), form(new, root)])
    # Retain a separate set of stems. Test inputs do not appear in the prompt.
    used = {x for x, y in examples}
    tests = []
    while len(tests) < 128:
        root = "".join(
            rng.choice("abcdefghijklmnopqrstuvwxyz") for _ in range(rng.randint(3, 9))
        )
        a = form(old, root)
        if a in used:
            continue
        used.add(a)
        tests.append([a, form(new, root)])
    tests.extend([["?", None], [tests[0][0] + "?", None]])
    return examples, tests


def prompt_for(pairs):
    return (
        "Infer a shared rule from these invented form pairs. Return only a JSON object "
        'with exactly three string keys: "edge" (prefix or suffix), "old" and "new". '
        "Replace old at that edge by new. An empty old inserts new. Preserve every "
        "other letter unchanged. Affixes may contain zero to three lowercase ASCII letters. "
        "Do not use any tools, files, browser, shell or commands. Input pairs: "
        + json.dumps(pairs)
    )


def parse(text):
    if len(text) > 2048:
        raise ValueError("Excessive candidate size")

    def no_duplicate(pairs):
        if len(pairs) != len(dict(pairs)):
            raise ValueError("Repeated field")
        return dict(pairs)

    obj = json.loads(text, object_pairs_hook=no_duplicate)
    if (
        not isinstance(obj, dict)
        or set(obj) != {"edge", "old", "new"}
        or obj["edge"] not in ("prefix", "suffix")
        or not all(
            isinstance(obj[k], str) and re.fullmatch("[a-z]{0,3}", obj[k])
            for k in ("old", "new")
        )
    ):
        raise ValueError("Expected a single limited rule")
    return obj


def apply(rule, word):
    if not re.fullmatch("[a-z]+", word):
        return None
    orig, new = rule["old"], rule["new"]
    if len(word) <= len(orig):
        return None
    if rule["edge"] == "prefix":
        return new + word[len(orig) :] if word.startswith(orig) else None
    return word[: len(word) - len(orig)] + new if word.endswith(orig) else None


def local(pairs):
    options = []
    a, b = pairs[0]
    for edge in ("prefix", "suffix"):
        for i in range(4):
            for j in range(4):
                r = {
                    "edge": edge,
                    "old": a[:i] if edge == "prefix" else a[len(a) - i :],
                    "new": b[:j] if edge == "prefix" else b[len(b) - j :],
                }
                if all(apply(r, x) == y for x, y in pairs) and r not in options:
                    options.append(r)
    if len(options) != 1:
        raise ValueError("Multiple rules or no rule. Withhold.")
    return json.dumps(options[0])


def grade(candidate, examples, tests):
    observed = sum(apply(candidate, x) == y for x, y in examples)
    failed = []
    correct = withheld = wrong = controls = guessed = 0
    for x, y in tests:
        p = apply(candidate, x)
        if y is None:
            if p is None:
                controls += 1
            else:
                guessed += 1
        elif p is None:
            withheld += 1
        elif p == y:
            correct += 1
        else:
            wrong += 1
        if p != y and len(failed) < 4:
            failed.append({"input": x, "expected": y, "actual": p})
    return {
        "training_matches": observed,
        "correct": correct,
        "withheld": withheld,
        "wrong": wrong,
        "damaged_withheld": controls,
        "damaged_guessed": guessed,
        "counterexamples": failed,
        "status": "passed_tests"
        if observed == len(examples) and not failed
        else "refuted",
    }


def local_request(path, body, limit):
    # Fixed loopback connection, no automatic redirects, proxies or retries.
    conn = http.client.HTTPConnection("127.0.0.1", 11434, timeout=180)
    try:
        conn.request(
            "POST", path, json.dumps(body), {"Content-Type": "application/json"}
        )
        response = conn.getresponse()
        if response.status != 200:
            raise ValueError(
                f"Request failed (HTTP {response.status}). Stopped without retry."
            )
        raw = response.read(limit + 1)
        if len(raw) > limit:
            raise ValueError("Response too large")
        return json.loads(raw)
    finally:
        conn.close()


def send_chat(provider, model, prompt):
    if provider == "ollama":
        if model not in LOCAL_MODELS:
            raise ValueError("Use an installed local model from the allowlist")
        info = local_request("/api/show", {"model": model}, 256 * 1024)
        if (
            info.get("details", {}).get("format") != "gguf"
            or info.get("remote_host")
            or info.get("remote_model")
            or re.search(r"(?im)^\s*REMOTE\b", info.get("modelfile", ""))
        ):
            raise ValueError("Expected installed local GGUF weights")
        segment = {"type": "string", "pattern": "^[a-z]{0,3}$"}
        schema = {
            "type": "object",
            "properties": {
                "edge": {"type": "string", "enum": ["prefix", "suffix"]},
                "old": segment,
                "new": segment,
            },
            "required": ["edge", "old", "new"],
            "additionalProperties": False,
        }
        body = {
            "stream": False,
            "format": schema,
            "think": False,
            # Match the app worker even on runtimes that default to 256K.
            "keep_alive": "30s",
            "options": {"temperature": 0, "num_predict": 192, "num_ctx": 4096},
        }
    else:
        raise ValueError("Unknown API route")
    body.update(model=model, messages=[{"role": "user", "content": prompt}])
    return local_request("/api/chat", body, 65536)["message"]["content"]


def proposal(args, examples):
    if args.model and not re.fullmatch(
        "[a-zA-Z0-9][a-zA-Z0-9_./:-]{0,110}", args.model
    ):
        raise ValueError("Invalid model name")
    prompt = prompt_for(examples)
    if args.provider == "local":
        return local(examples)
    if args.provider == "ollama":
        return send_chat("ollama", args.model, prompt)
    if args.provider not in EXTERNAL or not args.response:
        raise ValueError("No locally supplied result for this client")
    # Answers are untrusted data. They cannot choose a command, endpoint or key.
    if args.response.is_symlink() or not args.response.is_file():
        raise ValueError("Expected a regular response file")
    with args.response.open("rb") as f:
        data = f.read(2049)
    if len(data) > 2048:
        raise ValueError("Excessive response size")
    return data.decode("utf-8-sig")


def feedback(pairs, previous):
    rule = parse(json.dumps(previous))
    failed = [
        dict(form=a, expected=b, previous_result=apply(rule, a))
        for a, b in pairs
        if apply(rule, a) != b
    ]
    if not failed:
        raise ValueError("No training error was found")
    return (
        prompt_for(pairs)
        + "\nYour proposal "
        + json.dumps(rule)
        + " failed these original pairs: "
        + json.dumps(failed)
        + ". Compare each pair letter by letter. Look for the unchanged letters. "
        "One shared edit must reproduce all the training pairs. Return a JSON rule only."
    )


def run(args):
    if args.provider not in ROUTES or (
        args.model and (args.provider != "ollama" or args.model not in LOCAL_MODELS)
    ):
        raise ValueError("Only allowlisted local models accept a model setting")
    previous = None
    if args.repair:
        if (
            args.provider != "ollama"
            or args.repair.is_symlink()
            or not args.repair.is_file()
            or args.repair.stat().st_size > 16384
        ):
            raise ValueError("Repair only supports an original local Ollama proposal")
        previous = json.loads(args.repair.read_text(encoding="utf-8"))
        if (
            previous["family"] != FAMILY
            or previous["provider"] != "ollama"
            or previous.get("parent")
            or previous.get("checker") != CHECKER
            or previous["status"] != "refuted"
            or previous["model"] not in LOCAL_MODELS
            or type(previous["seed"]) is not int
        ):
            raise ValueError("Choose a refuted local proposal")
        args.seed = previous["seed"]
        args.model = previous["model"]
    if not 0 <= args.seed < 2**32:
        raise ValueError("Use a nonnegative 32-bit seed")
    examples, tests = trial(args.seed)
    folder = args.archive / FAMILY / str(args.seed)
    folder.mkdir(parents=True, exist_ok=True)
    if args.provider in EXTERNAL and not args.response:
        request = folder / (args.provider + "-prompt.txt")
        prompt = prompt_for(examples)
        try:
            with request.open("x", encoding="utf-8") as out:
                out.write(prompt)
        except FileExistsError:
            if (
                request.is_symlink()
                or not request.is_file()
                or request.stat().st_size > 4096
                or request.read_text(encoding="utf-8") != prompt
            ):
                raise ValueError("Unexpected prompt file. Use another archive.")
        print("Saved locally. No requests or client launches.", request)
        return {"status": "exported"}
    now = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    target = folder / (now + ".json")
    record = dict(
        family=FAMILY,
        seed=args.seed,
        checker=CHECKER,
        prompt_sha256=digest(prompt_for(examples)),
        generator_sha256=hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
        test_sha256=digest(tests),
        training=examples,
        when=now,
        provider=args.provider,
        model=args.model
        or (
            "enumeration"
            if args.provider == "local"
            else "external label, not authenticated"
        ),
        status="pending",
    )
    if previous:
        if (
            previous["test_sha256"] != record["test_sha256"]
            or previous["training"] != examples
            or previous["prompt_sha256"] != record["prompt_sha256"]
        ):
            raise ValueError("Mismatched evidence")
        verdict = grade(parse(json.dumps(previous["candidate"])), examples, tests)
        if any(previous.get(k) != v for k, v in verdict.items()):
            raise ValueError("The recorded failure could not be reproduced")
        if args.repair.resolve().parent != folder.resolve():
            raise ValueError("Keep the original proposal in its archive for replay")
        request = feedback(examples, previous["candidate"])
        record.update(
            parent=digest(previous),
            prior_rule=previous["candidate"],
            prompt_sha256=digest(request),
        )
        target = folder / ("retry-" + record["parent"] + ".json")
    with target.open("x", encoding="utf-8") as out:
        json.dump(record, out)
    started = time.monotonic()
    try:
        phase = "provider"
        raw = (
            send_chat("ollama", args.model, request)
            if previous
            else proposal(args, examples)
        )
        phase = "schema"
        rule = parse(raw)
        record["candidate"] = rule
        record.update(grade(rule, examples, tests))
    except Exception as exc:
        # Keep provider errors, diagnostic messages and credentials out of archives.
        record.update(status="unverified", failure=type(exc).__name__, phase=phase)
    record["elapsed_ms"] = round(1000 * (time.monotonic() - started))
    temp = target.with_suffix(".part")
    with temp.open("x", encoding="utf-8") as out:
        json.dump(record, out, indent=2)
    temp.replace(target)
    print(target)
    print(
        record["status"],
        record.get("candidate", "No validated rule"),
        record.get("correct", 0),
        "of 128",
    )
    return record


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--provider", choices=ROUTES, default="local")
    p.add_argument(
        "--repair",
        type=Path,
        help="Revisit one refuted local result using its training failures only",
    )
    p.add_argument("--model", default="")
    p.add_argument(
        "--response",
        type=Path,
        help="Check an existing JSON response for a named external client. Without this option external routes only save a prompt.",
    )
    p.add_argument("--archive", type=Path, default=Path.cwd() / "Families")
    p.add_argument("--seed", type=int, default=2049)
    cmd = p.parse_args()
    if cmd.response and cmd.provider not in EXTERNAL:
        p.error("Use --response with a named external proposal only.")
    if cmd.provider == "ollama" and not cmd.model:
        cmd.model = LOCAL_MODELS[0]
    result = run(cmd)
    raise SystemExit(
        {"exported": 0, "passed_tests": 0, "refuted": 1}.get(result["status"], 2)
    )
