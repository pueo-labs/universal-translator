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
    if isinstance(error, subprocess.CalledProcessError):
        return "Check the media format, short recording duration and installed model files."
    if isinstance(error, FileNotFoundError):
        return "Check the source and all requested same-name evidence files."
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
        "Restart after updating the speech helper",
        "Source exceeds 64 KiB",
        "Expected PNG data",
        "Expected WAV data",
        "Unexpected speech interval",
        "No usable speech in this recording",
        "Use exactly one source line for paired media",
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


MEDIA_LIMITS = {"png": 8 * 1024 * 1024, "wav": 16 * 1024 * 1024}


def evidence_bytes(path, kinds):
    result = {}
    for kind in kinds:
        file = path.with_suffix("." + kind)
        data = read(file, MEDIA_LIMITS[kind])
        if kind == "png" and not data.startswith(b"\x89PNG\r\n\x1a\n"):
            raise ValueError("Expected PNG data")
        if kind == "wav" and (data[:4] != b"RIFF" or data[8:12] != b"WAVE"):
            raise ValueError("Expected WAV data")
        result[kind] = data
    return result


def snapshot(original, media):
    return digest(encoded([digest(original), {k: digest(v) for k, v in media.items()}]))


def checked_evidence(kind, receipt, raw, origin, target):
    if receipt["schema_version"] != 1:
        raise ValueError("Unexpected evidence version")
    if kind == "png":
        model = receipt["model"]
        if (
            receipt["source_sha256"] != digest(raw)
            or receipt["from"] != origin
            or receipt["to"] != target
            or model["backend_id"] != "index-translate"
            or model["execution_mode"] != "local_isolated_worker"
            or model["network_egress"] != "denied"
            or not receipt["translation"].strip()
            or len(receipt["translation"]) > 65536
        ):
            raise ValueError("Unexpected image result")
        return dict(text=receipt["translation"], model=model["model_id"])
    transcript = receipt["transcript"]
    duration = transcript["duration_ms"]
    if (
        kind != "wav"
        or transcript["recording_sha256"] != digest(raw)
        or transcript["demo"] is not False
        or transcript["source_lang"] != origin
        or type(duration) is not int
        or not 0 < duration <= 120000
        or len(transcript["units"]) > 1024
    ):
        raise ValueError("Unexpected speech result")
    prior = 0
    spans = []
    for unit in transcript["units"]:
        a, b = unit["start_ms"], unit["end_ms"]
        if (
            type(a) is not int
            or type(b) is not int
            or not 0 <= a < b <= duration
            or a < prior
        ):
            raise ValueError("Unexpected speech interval")
        prior = a
        if unit["kind"] == "speech" and unit["text"].strip():
            spans.append(
                dict(
                    start_ms=a, end_ms=b, text=unit["text"], overlap=unit["has_overlap"]
                )
            )
    text = " ".join(x["text"] for x in spans)
    if not text or len(text) > 65536:
        raise ValueError("No usable speech in this recording")
    return dict(
        text=text, spans=spans, model="Parakeet", warnings=len(transcript["warnings"])
    )


def media_job(cli, kind, lang, data, origin):
    with tempfile.TemporaryDirectory(prefix="ut-evidence-") as root:
        file = Path(root) / ("input." + kind)
        file.write_bytes(data)
        if kind == "png":
            opts = [
                "image",
                str(file),
                "--from",
                origin,
                "--to",
                lang,
                "--backend",
                INDEX,
            ]
        elif kind == "wav":
            opts = [
                "transcribe",
                str(file),
                "--from",
                origin,
                "--asr",
                "parakeet",
                "--out",
                str(Path(root) / "speech.ut-transcript.json"),
            ]
        else:
            raise ValueError("Unexpected evidence type")
        result = subprocess.run(
            [str(cli), *opts, "--json"],
            cwd=root,
            capture_output=True,
            timeout=480,
            check=True,
        )
        return checked_evidence(kind, json.loads(result.stdout), data, origin, lang)


def link_evidence(row, media):
    def normalize(s):
        return " ".join(unicodedata.normalize("NFC", s).split())

    if "wav" in media:
        item = media["wav"]
        item["same_words"] = (
            normalize(item["text"]).casefold() == normalize(row["source"]).casefold()
        )
        if (
            not item["same_words"]
            or item["warnings"]
            or any(s["overlap"] for s in item["spans"])
        ):
            row["review"] = True
    if "png" in media:
        item = media["png"]
        item["matches_drafts"] = [
            normalize(item["text"]) == normalize(x) for x in row["drafts"]
        ]
        # Inspect the original layout even when the direct translation agrees.
        row["review"] = True
    row["evidence"] = media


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
        media = r.get("evidence", {})
        if "wav" in media:
            item = media["wav"]
            page.append("<h2>Speech · Parakeet</h2>")
            page.append(
                "<small>Matches the source after spacing and case checks.</small>"
                if item["same_words"]
                else '<small class="warn">The transcript differs from the source. Check the recording.</small>'
            )
            if item["warnings"]:
                page.append(
                    '<small class="warn">The recognizer reported warnings.</small>'
                )
            for part in item["spans"]:
                overlap = " · Overlap" if part["overlap"] else ""
                page.append(
                    f"<small>{part['start_ms'] / 1000:.3f} to {part['end_ms'] / 1000:.3f} seconds{overlap}</small>"
                )
                page.append(passage(part["text"], origin))
        if "png" in media:
            item = media["png"]
            page.append("<h2>Direct image translation · Index</h2>")
            page.append(passage(item["text"], target))
            matches = [
                label
                for label, ok in zip(
                    ["Index", "Hy"], item["matches_drafts"], strict=True
                )
                if ok
            ]
            page.append(
                "<small>"
                + (
                    "Same wording as " + " and ".join(matches) + "."
                    if matches
                    else "Wording differs from both text drafts."
                )
                + " Check the image layout.</small>"
            )
        if media:
            page.append(
                "<h2>Text drafts</h2><small>Image and speech checks never replace the written source.</small>"
            )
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


def process(
    path, work, origin, target, reverse, identity, job, expected=None, kinds=()
):
    original = read(path, LIMIT)
    evidence = evidence_bytes(path, kinds)
    if evidence and len(original.decode("utf-8-sig").splitlines()) != 1:
        raise ValueError("Use exactly one source line for paired media")
    if expected is not None and snapshot(original, evidence) != expected:
        raise ValueError("Input changed after polling")
    details = dict(
        schema=1,
        evidence_sha256={k: digest(v) for k, v in evidence.items()},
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
    if evidence:
        readings = {
            kind: step(folder, kind, kind, origin, target, raw_media, job)
            for kind, raw_media in evidence.items()
        }
        link_evidence(rows[0], readings)
    if read(path, LIMIT) != original or evidence_bytes(path, kinds) != evidence:
        raise ValueError("Input changed during translation")
    summary = dict(
        run=run,
        lines=len(rows),
        review=sum(r["review"] for r in rows),
        reasons=dict(Counter(r["reason"] for r in rows)),
        draft_sha256=digest(raw),
    )
    if evidence:
        summary["evidence"] = {}
        if "wav" in readings:
            summary["evidence"]["speech_matches_source"] = readings["wav"]["same_words"]
        if "png" in readings:
            summary["evidence"]["image_matches_drafts"] = readings["png"][
                "matches_drafts"
            ]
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
    if read(path, LIMIT) != original or evidence_bytes(path, kinds) != evidence:
        raise ValueError("Input changed during translation")
    publish(
        folder / "done.json",
        encoded(
            {**summary, "report_sha256": digest(report), "review_sha256": digest(page)}
        ),
    )
    return summary


def test_evidence():
    image = b"\x89PNG\r\n\x1a\nfixture"
    wav = b"RIFF0000WAVE"
    img = dict(
        schema_version=1,
        source_sha256=digest(image),
        **{"from": "en", "to": "fr"},
        model=dict(
            backend_id="index-translate",
            execution_mode="local_isolated_worker",
            network_egress="denied",
            model_id="index",
        ),
        translation="Banque",
    )
    sample = dict(
        schema_version=1,
        transcript=dict(
            demo=False,
            duration_ms=500,
            recording_sha256=digest(wav),
            source_lang="en",
            units=[
                dict(
                    start_ms=20,
                    end_ms=410,
                    has_overlap=False,
                    kind="speech",
                    text="Bag",
                )
            ],
            warnings=[],
        ),
    )
    calls = []

    def trial(kind, target, data, origin):
        calls.append(kind)
        if kind in MEDIA_LIMITS:
            return checked_evidence(
                kind, img if kind == "png" else sample, data, origin, target
            )
        return dict(model=kind, lines=["Banque"], warnings=[])

    with tempfile.TemporaryDirectory() as tmp:
        source = Path(tmp) / "notice.txt"
        source.write_bytes(b"Bank")
        source.with_suffix(".png").write_bytes(image)
        sound = source.with_suffix(".wav")
        sound.write_bytes(wav)

        def run():
            return process(
                source,
                source.parent,
                "en",
                "fr",
                False,
                "check",
                trial,
                kinds=("png", "wav"),
            )

        result = run()
        assert (
            result == run()
            and calls == [INDEX, HY, "png", "wav"]
            and result["review"] == 1
        )
        folder = source.parent / result["run"]
        row = json.loads((folder / "comparison.json").read_bytes())["rows"][0]
        assert not row["evidence"]["wav"]["same_words"]
        assert row["evidence"]["png"]["matches_drafts"] == [True, True]
        assert (
            row["picked"] == "index"
            and (folder / "draft.txt").read_bytes() == b"Banque"
        )
        assert b"0.020 to 0.410 seconds" in (folder / "review.html").read_bytes()
        updated = wav + b"2"
        sound.write_bytes(updated)
        try:
            run()
        except ValueError:
            pass
        else:
            raise AssertionError("wrong audio digest")
        sample["transcript"].update(recording_sha256=digest(updated), demo=True)
        try:
            run()
        except ValueError:
            pass
        else:
            raise AssertionError("demo substitution")
        sample["transcript"]["demo"] = False
        sample["transcript"]["units"][0]["text"] = "<img src=x>"
        new = run()
        assert new["run"] != result["run"]
        assert (
            b"&lt;img src=x&gt;"
            in (source.parent / new["run"] / "review.html").read_bytes()
        )
        sample["transcript"]["units"][0]["end_ms"] = 501
        try:
            trial("wav", "fr", updated, "en")
        except ValueError:
            pass
        else:
            raise AssertionError("out-of-range timestamps")
        img["model"]["network_egress"] = "allowed"
        try:
            trial("png", "fr", image, "en")
        except ValueError:
            pass
        else:
            raise AssertionError("nonlocal image job")


def self_test():
    test_evidence()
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
    p.add_argument(
        "--evidence",
        choices=tuple(MEDIA_LIMITS),
        nargs="+",
        default=[],
        help="Require same-name .png and/or .wav for every single-line .txt",
    )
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
    kinds = tuple(sorted(set(args.evidence)))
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

    if "wav" in kinds:
        voice_helper = Path(
            os.environ.get(
                "UT_VOICE_SCRIPT", cli.parent.parent / "scripts" / "local_voice.py"
            )
        )
        if not voice_helper.is_absolute() or not voice_helper.is_file():
            p.error(
                "Use the installed speech helper or set an absolute UT_VOICE_SCRIPT"
            )
        identity["speech_helper"] = digest(voice_helper.read_bytes())

    def job(*params):
        if digest(cli.read_bytes()) != identity["binary"]:
            raise ValueError("Restart after updating translator")
        if (
            params[0] == "wav"
            and digest(voice_helper.read_bytes()) != identity["speech_helper"]
        ):
            raise ValueError("Restart after updating the speech helper")
        if params[0] in MEDIA_LIMITS:
            return media_job(cli, *params)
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
                    parts = [path] + [path.with_suffix("." + k) for k in kinds]
                    fingerprint = tuple(
                        (i.st_ino, i.st_size, i.st_mtime_ns)
                        for i in (f.lstat() for f in parts)
                    )
                    if path in retry:
                        deadline, _, prev = retry[path]
                        if prev != fingerprint:
                            retry.pop(path)
                        elif deadline > time.monotonic():
                            continue
                stamp = None
                if args.watch:
                    stamp = snapshot(read(path, LIMIT), evidence_bytes(path, kinds))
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
                    kinds,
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
