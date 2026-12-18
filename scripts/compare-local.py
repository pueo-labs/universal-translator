"""Compare two isolated local routes, optionally translating each draft back with the other model."""

import argparse
from collections import Counter
from html import escape
import json
import os
from pathlib import Path
import re
import runpy
import stat
import subprocess
import tempfile
import time
import unicodedata


HERE = Path(__file__).resolve().parent
HELPER = HERE / "research" / "parallel.py"
API = runpy.run_path(str(HELPER))
INDEX, HY = "index:q4", "hy-mt3:7b"
LIMIT = 65536
CAP = 8 * 1024 * 1024
digest = API["digest"]
FAILURES = (
    OSError,
    ValueError,
    KeyError,
    IndexError,
    TypeError,
    RecursionError,
    subprocess.SubprocessError,
)


def hint(error):
    # Never echo raw exception text, model responses or source excerpts.
    if isinstance(error, subprocess.TimeoutExpired):
        return "The local job timed out. Split the input or check the runtime."
    if isinstance(error, OSError):
        return "Check access, free space and hard-link support in the work folder."
    if isinstance(error, (UnicodeError, json.JSONDecodeError, RecursionError)):
        return "Check UTF-8 input and saved JSON. Use a fresh work folder for damaged files."
    if type(error) is ValueError and str(error) in {
        "Expected a private file or folder without links",
        "Existing artifact differs",
        "Checkpoint too large",
        "Damaged or stale translation",
        "Use 1 to 256 LF or CRLF lines of UTF-8 text",
        "Input changed after polling",
        "Input changed during translation",
        "Restart after updating translator",
        "Source exceeds 64 KiB",
    }:
        return str(error)
    return "Check both installed models, language tags and the work folder."


def encoded(value):
    return json.dumps(
        value, sort_keys=True, ensure_ascii=False, allow_nan=False, indent=2
    ).encode()


def check_kind(path, directory=False):
    info = path.lstat()
    if (
        getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
        or not (stat.S_ISDIR if directory else stat.S_ISREG)(info.st_mode)
        or (not directory and info.st_nlink != 1)
    ):
        raise ValueError("Expected a private file or folder without links")


def read(path, size):
    check_kind(path)
    if size == LIMIT and path.stat().st_size > LIMIT:
        raise ValueError("Source exceeds 64 KiB")
    data = API["bounded"](path, size)
    if size == LIMIT:
        s = data.decode("utf-8-sig")
        if (
            not s.strip()
            or "\0" in s
            or len(s.splitlines()) > 256
            or any(
                c in s.replace("\r\n", "\n")
                for c in "\r\v\f\x1c\x1d\x1e\x85\u2028\u2029"
            )
        ):
            raise ValueError("Use 1 to 256 LF or CRLF lines of UTF-8 text")
    return data


def publish(path, raw):
    if len(raw) > CAP:
        raise ValueError("Checkpoint too large")
    if path.exists():
        if read(path, CAP) != raw:
            raise ValueError("Existing artifact differs")
        return
    with tempfile.TemporaryDirectory(dir=path.parent) as temp:
        tmp = Path(temp) / "new"
        with tmp.open("xb") as f:
            f.write(raw)
            f.flush()
            os.fsync(f.fileno())
        os.link(tmp, path)
    # No replace or deletion of an existing file, even after a race.


def step(folder, label, model, origin, target, data, job):
    path = folder / (label + ".json")
    key = dict(
        stage=label,
        run=folder.name,
        backend=model,
        origin=origin,
        target=target,
        input_sha256=digest(data),
    )
    if path.exists():
        try:
            record = json.loads(read(path, CAP))
        except RecursionError as exc:
            raise ValueError("Damaged or stale translation") from exc
        if not isinstance(record, dict) or not isinstance(record.get("body"), dict):
            raise ValueError("Damaged or stale translation")
        body = record["body"]
        if digest(encoded(body)) != record["sha256"] or body["key"] != key:
            raise ValueError("Damaged or stale translation")
        return body["result"]
    result = job(model, target, data, origin)
    body = dict(key=key, result=result)
    publish(path, encoded(dict(body=body, sha256=digest(encoded(body)))))
    return result


def flags(job, line):
    return [w for w in job["warnings"] if w["line"] == line]


def compare(original, first, second, back):
    rows = []
    draft = []
    source = original.decode("utf-8-sig")
    for i, chunk in enumerate(source.splitlines(keepends=True), 1):
        text = chunk.rstrip("\r\n")
        if not text.strip():
            draft.append(chunk)
            continue
        choices = [j["lines"][i - 1] for j in (first, second)]
        marks = [flags(j, i) for j in (first, second)]
        blocked = [any(w["severity"] == "blocking" for w in ws) for ws in marks]
        numbers = [any(w["code"] == "NUMBER_MISMATCH" for w in ws) for ws in marks]
        same = unicodedata.normalize("NFC", choices[0]) == unicodedata.normalize(
            "NFC", choices[1]
        )
        pick = 0
        if all(blocked):
            why = "original_kept"
            pick = None
        elif any(blocked):
            pick = int(blocked[0])
            why = "other_blocked"
        elif numbers[0] != numbers[1]:
            pick = int(numbers[0])
            why = "other_number_warning"
        elif same:
            why = "same_draft"
        else:
            why = "different_drafts"
        returns = [dict(text=j["lines"][i - 1], warnings=flags(j, i)) for j in back]
        review = not same or any(marks) or any(x["warnings"] for x in returns)
        draft.append((text if pick is None else choices[pick]) + chunk[len(text) :])
        rows.append(
            dict(
                line=i,
                source=text,
                drafts=choices,
                warnings=marks,
                returns=returns,
                picked=["index", "hy"][pick] if pick is not None else "source",
                reason=why,
                review=review,
            )
        )
    raw = ("".join(draft)).encode()
    if original.startswith(b"\xef\xbb\xbf"):
        raw = b"\xef\xbb\xbf" + raw
    return rows, raw


def review_page(rows, summary, origin, target):
    """Build a self-contained local view. Keep user text out of markup and URLs."""
    reasons = {
        "original_kept": "Both drafts blocked. Source kept.",
        "other_blocked": "One draft was blocked.",
        "other_number_warning": "One draft triggered a number warning.",
        "same_draft": "The drafts agree.",
        "different_drafts": "Different wording. Index is the default.",
    }
    labels = {
        "NUMBER_MISMATCH": "Check numbers and times",
        "CURRENCY_MUTATION": "Check currency",
        "POLARITY_SHIFT": "Check negation or obligation",
        "URL_OR_CODE_MISMATCH": "Check links, addresses or code",
        "UNTRANSLATED_LEAKAGE": "Check for untranslated text",
        "DEGRADED_FORMATTING": "Check line breaks or missing text",
    }

    def notices(items):
        return "".join(
            '<small class="warn">'
            + escape(labels.get(w["code"], w["code"].replace("_", " ").capitalize()))
            + (" (blocked)" if w["severity"] == "blocking" else "")
            + "</small>"
            for w in items
        )

    def passage(text, lang):
        return f'<bdi lang="{escape(lang)}" dir="auto">{escape(text)}</bdi>'

    page = [
        """<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Translation review</title>
<style>
:root{color-scheme:light dark;--paper:#f8f8f7;--card:#fff;--ink:#202229;--muted:#565965;--accent:#4c45a8;--chosen:#f2f1ff;--rule:#dedee5;--warning:#965009}
@media(prefers-color-scheme:dark){:root{--paper:#171719;--card:#222226;--ink:#efeff3;--muted:#c0c0ca;--accent:#bcb6ff;--chosen:#2d2944;--rule:#414146;--warning:#ffc078}}
*{box-sizing:border-box}body{margin:auto;max-width:1090px;padding:28px 24px 64px;background:var(--paper);color:var(--ink);font:16px/1.55 system-ui,sans-serif}
header,section{border-bottom:1px solid var(--rule);padding:12px 0 22px;margin-bottom:20px}
h1,h2{font-weight:600;letter-spacing:-.025em;line-height:1.25;margin:8px 0 12px}
h1{font-size:clamp(28px,5vw,44px)}h2{font-size:18px}small,summary{display:block;color:var(--muted);font-size:14px}
p{color:var(--muted);max-width:75ch;margin:10px 0}bdi{display:block;overflow-wrap:anywhere;white-space:pre-wrap;margin:10px 0 16px;unicode-bidi:plaintext}
input{accent-color:var(--accent);width:18px;height:18px;vertical-align:middle;margin-right:8px}label,summary{cursor:pointer}
input:checked~.agree{display:none}.pair{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:14px}
article{border:1px solid var(--rule);border-radius:14px;background:var(--card);padding:17px 20px}
.kept{border-color:var(--accent);background:var(--chosen)}strong,summary{color:var(--accent)}summary{display:list-item;margin-top:12px}
.warn{color:var(--warning)}@media(max-width:680px){body,article{padding:14px}.pair{grid-template-columns:1fr}}
</style></head><body><main><header><strong>Universal Translator</strong>
<h1>Translation review</h1>"""
    ]
    page.append(f"<b>{summary['review']} of {len(rows)} lines marked for review</b>")
    page.append(
        "<p>Selections are tentative. Both models can make the same mistake. Check the source before using the draft. Changes to your own copy of the draft will not update this page.</p>"
    )
    if rows and rows[0]["returns"]:
        page.append(
            "<p>Each return translates the other model’s draft back. A return may introduce errors of its own. Blocked passages may repeat the source.</p>"
        )
    page.append("</header>")
    if summary["review"] and summary["review"] < len(rows):
        page.append(
            '<input type="checkbox" id="only"><label for="only">Show only lines marked for review</label>'
        )
    for r in rows:
        status = "Review" if r["review"] else "Agreed"
        cls = "review" if r["review"] else "agree"
        page.append(f'<section class="{cls}"><h2>Line {r["line"]} · {status}</h2>')
        page.append("<small>Source</small>" + passage(r["source"], origin))
        page.append("<p>" + reasons[r["reason"]] + '</p><div class="pair">')
        for index, (code, label, other) in enumerate(
            [("index", "Index 9B", "Hy-MT3"), ("hy", "Hy-MT3 7B", "Index")]
        ):
            kept = r["picked"] == code
            cls = "kept" if kept else "alternative"
            title = label + (" · Selected" if kept else "")
            page.append(f'<article class="{cls}"><b>{title}</b>')
            page.append(passage(r["drafts"][index], target))
            page.append(notices(r["warnings"][index]))
            if r["returns"]:
                item = r["returns"][index]
                page.append(f"<details><summary>Translated back by {other}</summary>")
                page.append(
                    passage(item["text"], origin)
                    + notices(item["warnings"])
                    + "</details>"
                )
            page.append("</article>")
        page.append("</div></section>")
    page.append("</main></body></html>")
    return "\n".join(page).encode()


def process(path, work, origin, target, reverse, identity, job, expected=None):
    original = read(path, LIMIT)
    if expected is not None and digest(original) != expected:
        raise ValueError("Input changed after polling")
    details = dict(
        schema=1,
        source_sha256=digest(original),
        origin=origin,
        target=target,
        backcheck=reverse,
        identity=identity,
    )
    run = digest(encoded(details))
    folder = work / run
    folder.mkdir(mode=0o700, exist_ok=True)
    check_kind(folder, True)
    first = step(folder, "index", INDEX, origin, target, original, job)
    second = step(folder, "hy", HY, origin, target, original, job)
    back = []
    if reverse:
        for label, forward, other in [
            ("index-return", first, HY),
            ("hy-return", second, INDEX),
        ]:
            data = ("\n".join(forward["lines"]) + "\n").encode()
            back.append(step(folder, label, other, target, origin, data, job))
    rows, raw = compare(original, first, second, back)
    if read(path, LIMIT) != original:
        raise ValueError("Input changed during translation")
    summary = dict(
        run=run,
        lines=len(rows),
        review=sum(r["review"] for r in rows),
        reasons=dict(Counter(r["reason"] for r in rows)),
        draft_sha256=digest(raw),
    )
    page = review_page(rows, summary, origin, target)
    publish(folder / "draft.txt", raw)
    report = encoded(
        dict(
            plan=details,
            models=[first["model"], second["model"]],
            summary=summary,
            rows=rows,
        )
    )
    publish(folder / "comparison.json", report)
    publish(folder / "review.html", page)
    if read(path, LIMIT) != original:
        raise ValueError("Input changed during translation")
    publish(
        folder / "done.json",
        encoded(
            {**summary, "report_sha256": digest(report), "review_sha256": digest(page)}
        ),
    )
    return summary


def self_test():
    calls = []

    def mock(model, target, data, origin):
        calls.append(model)
        if len(calls) == 2:
            raise InterruptedError()
        result = dict(
            backend=model, model=model, lines=data.decode().splitlines(), warnings=[]
        )
        if target == "de":
            result["lines"] = [
                "07:00" if model == INDEX else "07:30",
                "",
                "Hallo",
                "Changed",
            ]
            result["warnings"] = [
                dict(line=4, code="CURRENCY_MUTATION", severity="blocking")
            ]
            if model == INDEX:
                result["warnings"].append(
                    dict(line=1, code="NUMBER_MISMATCH", severity="warning")
                )
        return result

    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        path = work / "input.txt"
        path.write_bytes(b"07:30\r\n\r\nHello\n13 dollars\n")

        def attempt():
            return process(path, work, "en", "de", True, "test", mock)

        try:
            attempt()
        except InterruptedError:
            pass
        else:
            raise AssertionError("interruption")
        r = attempt()
        assert calls == [INDEX, HY, HY, HY, INDEX] and r["review"] == 2
        folder = work / r["run"]
        assert (
            folder / "draft.txt"
        ).read_bytes() == b"07:30\r\n\r\nHallo\n13 dollars\n"
        assert attempt() == r and len(calls) == 5
        html = (folder / "review.html").read_bytes()
        assert (
            digest(html)
            == json.loads((folder / "done.json").read_bytes())["review_sha256"]
        )
        assert (
            "Hy-MT3 7B · Selected".encode() in html
            and b"Both drafts blocked" in html
            and b"Translated back by" in html
        )
        payload = json.loads((folder / "comparison.json").read_bytes())["rows"]
        for field in (payload[0]["drafts"], payload[1]["drafts"]):
            field[0] = '<script>alert("text")</script>'
        payload[0]["source"] = "<img src=x>"
        payload[0]["returns"][1]["text"] = "<iframe>"
        rendered = review_page(payload, r, "en", "de")
        assert (
            b"&lt;script&gt;" in rendered
            and b"&lt;img" in rendered
            and b"&lt;iframe" in rendered
        )
        assert (
            b"<script" not in rendered
            and b"<img" not in rendered
            and b"<iframe" not in rendered
        )
        assert b"default-src 'none'" in rendered
        bad = folder / "hy.json"
        bad.write_bytes(bad.read_bytes().replace(b"Hallo", b"Hello"))
        try:
            attempt()
        except ValueError:
            pass
        else:
            raise AssertionError("corrupt checkpoint")
        bad.write_bytes(b"[" * 8000 + b"]" * 8000)
        try:
            attempt()
        except ValueError:
            pass
        else:
            raise AssertionError("deeply nested JSON")
        assert "sensitive" not in hint(ValueError("sensitive"))
        path.write_bytes(b"07:30\r\n\r\nHello\n14 dollars\n")
        try:
            process(path, work, "en", "de", True, "test", mock, "outdated")
        except ValueError:
            assert len(calls) == 5
        else:
            raise AssertionError("unstable input")
        assert attempt()["run"] != r["run"]
        path.write_bytes(b"x" * (LIMIT + 1))
        try:
            attempt()
        except ValueError:
            return
        raise AssertionError("oversized source")


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--input", type=Path, help="Inbox for completed .txt files")
    p.add_argument("--work", type=Path, help="Private local output, outside the inbox")
    p.add_argument("--translator", type=Path, default=API["DEFAULT"])
    p.add_argument("--from", dest="origin")
    p.add_argument("--to", dest="target")
    p.add_argument("--backcheck", action="store_true")
    p.add_argument("--watch", type=int, metavar="SECONDS")
    p.add_argument("--self-test", action="store_true")
    args = p.parse_args()
    if args.self_test:
        if not __debug__:
            p.error("Run tests without -O")
        self_test()
        print("Comparison, interruption, recovery and integrity checks passed.")
        return
    if (
        not args.input
        or not args.work
        or not all(
            re.fullmatch("[a-zA-Z]{2,3}(-[a-zA-Z]{2,4})?", x or "")
            for x in (args.origin, args.target)
        )
        or args.origin.lower() == args.target.lower()
    ):
        p.error(
            "Provide separate --input and --work folders and two distinct explicit language tags"
        )
    if args.watch is not None and not 5 <= args.watch <= 86400:
        p.error("Choose a poll interval between 5 and 86400 seconds")
    work = args.work.resolve()
    check_kind(args.input, True)
    inbox = args.input.resolve(strict=True)
    if work == inbox or work in inbox.parents or inbox in work.parents:
        p.error("Use separate folders without nesting")
    work.mkdir(mode=0o700, parents=True, exist_ok=True)
    check_kind(args.work, True)
    cli = args.translator.resolve(strict=True)
    version = json.loads(
        subprocess.check_output([str(cli), "--version", "--json"], timeout=20)
    )
    if version["name"] != "universal-translator" or re.fullmatch(
        r"0\.1\.0-preview\.(?:[0-9]|1[0-2])", version["version"]
    ):
        p.error("Use Preview 13 or newer with line-level QA")
    identity = dict(
        binary=digest(cli.read_bytes()),
        script=digest(Path(__file__).read_bytes()),
        helper=digest(HELPER.read_bytes()),
        version=version["version"],
    )

    def job(*params):
        if digest(cli.read_bytes()) != identity["binary"]:
            raise ValueError("Restart after updating translator")
        return API["local_job"](cli, *params)

    retry = {}
    seen = {}
    while True:
        failures = 0
        try:
            check_kind(inbox, True)
            check_kind(work, True)
            files = sorted(f for f in inbox.iterdir() if f.suffix.lower() == ".txt")
        except (OSError, ValueError) as error:
            print(
                json.dumps(
                    dict(
                        error=type(error).__name__,
                        hint="Check both folders. Waiting for regular directories without links.",
                        retry_seconds=args.watch,
                    )
                ),
                flush=True,
            )
            if not args.watch:
                return 1
            retry.clear()
            seen.clear()
            time.sleep(args.watch)
            continue
        for path in files:
            fingerprint = None
            try:
                if args.watch:
                    info = path.lstat()
                    fingerprint = (info.st_ino, info.st_size, info.st_mtime_ns)
                    if path in retry:
                        deadline, _, prev = retry[path]
                        if prev != fingerprint:
                            retry.pop(path)
                        elif deadline > time.monotonic():
                            continue
                stamp = None
                if args.watch:
                    stamp = digest(read(path, LIMIT))
                    if seen.get(path) != stamp:
                        seen[path] = stamp
                        seen.pop((path, "done"), None)
                        continue
                    if (path, "done") in seen:
                        continue
                summary = process(
                    path,
                    work,
                    args.origin,
                    args.target,
                    args.backcheck,
                    identity,
                    job,
                    stamp,
                )
                retry.pop(path, None)
                print(json.dumps(dict(file=path.name, **summary)), flush=True)
                if args.watch:
                    seen[(path, "done")] = summary["run"]
            except FAILURES as e:
                failures += 1
                seen.pop(path, None)
                delay = min(
                    3600, max(args.watch or 0, 10, retry.get(path, (0, 0))[1] * 2)
                )
                retry[path] = (time.monotonic() + delay, delay, fingerprint)
                print(
                    json.dumps(
                        dict(
                            file=path.name,
                            error=type(e).__name__,
                            hint=hint(e),
                            retry_seconds=delay if args.watch else None,
                        )
                    ),
                    flush=True,
                )
        if not args.watch:
            return int(failures > 0)
        active = set(files)
        seen = {
            k: v
            for k, v in seen.items()
            if (k[0] if isinstance(k, tuple) else k) in active
        }
        retry = {k: v for k, v in retry.items() if k in active}
        time.sleep(args.watch)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except KeyboardInterrupt:
        raise SystemExit(130)
