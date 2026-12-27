"""Prepare and score a blinded three-way offline rehearsal comparison."""

import argparse
import csv
import hashlib
import itertools
import json
import secrets
import statistics
import wave
from pathlib import Path

ROUTES = ("simple", "preview15", "current")
SCALES = ("meaning", "surprise", "willing_to_perform", "delivery", "discomfort")
FIELDS = (*SCALES, "repair_seconds")
HEADER = ("clip", *FIELDS, "notes")


def _audio(path):
    """Read bounded PCM and discard source filenames, tags and ancillary chunks."""
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 64 * 1024**2:
        raise ValueError("Provide a regular PCM WAV up to 64 MiB")
    with wave.open(str(path), "rb") as src:
        fmt = src.getparams()[:3]
        frames = src.getnframes()
        if not frames or frames * fmt[0] * fmt[1] > 64 * 1024**2:
            raise ValueError("Invalid WAV duration")
        pcm = src.readframes(frames)
        if len(pcm) != frames * fmt[0] * fmt[1]:
            raise ValueError("Truncated WAV")
    return fmt, pcm


def _packet(listener, clips):
    # Bind returns to the listener and ordering without disclosing route names.
    order = "".join(clips[f"{i}.wav"]["sha256"] for i in range(1, 4))
    digest = hashlib.sha256((listener + order).encode("ascii")).hexdigest()
    return {"version": 1, "listener": listener, "packet": digest}


def prepare(out, takes, listeners):
    if not 1 <= listeners <= 96:
        raise ValueError("Choose 1 to 96 listeners per room")
    audio = {route: _audio(takes[route]) for route in ROUTES}
    if len({fmt for fmt, _ in audio.values()}) != 1:
        raise ValueError("Match sample rate, channels and sample width across takes")
    if len({pcm for _, pcm in audio.values()}) != len(ROUTES):
        raise ValueError("Each route needs a distinct recording")
    player = Path(__file__).with_name("listening_player.html").read_text(encoding="utf-8")
    out.mkdir(mode=0o700)
    rng = secrets.SystemRandom()
    key = {}
    orders = []
    for _ in range(listeners):
        if not orders:
            orders = list(itertools.permutations(ROUTES))
            rng.shuffle(orders)
        folder = out / secrets.token_hex(6)
        folder.mkdir()
        clips = {}
        for number, route in enumerate(orders.pop(), 1):
            path = folder / f"{number}.wav"
            (channels, width, rate), pcm = audio[route]
            with wave.open(str(path), "wb") as dest:
                dest.setnchannels(channels)
                dest.setsampwidth(width)
                dest.setframerate(rate)
                dest.writeframes(pcm)
            clips[path.name] = {"route": route, "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
        key[folder.name] = clips
        page = player.replace("__LISTENER_PACKET__", json.dumps(_packet(folder.name, clips)))
        (folder / "listen.html").write_text(page, encoding="utf-8")
        with (folder / "ratings.csv").open("x", encoding="utf-8", newline="") as sheet:
            writer = csv.writer(sheet)
            writer.writerow(HEADER)
            for name in clips:
                writer.writerow([name, *([""] * (len(HEADER) - 1))])
    (out / "private-key.json").write_text(json.dumps(key, indent=2), encoding="utf-8")


def _read_file(path, limit):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > limit:
        raise ValueError(f"Missing, linked or oversized file: {path.name}")
    return path.read_bytes()


def _returns(directory, key):
    if directory.is_symlink() or not directory.is_dir():
        raise ValueError("Choose a directory of downloaded JSON responses")
    results = {}
    for path in directory.iterdir():
        if path.suffix.lower() != ".json":
            continue
        record = json.loads(_read_file(path, 128 * 1024))
        if not isinstance(record, dict) or not isinstance(record.get("listener"), str):
            raise TypeError(f"{path.name}: invalid response")
        listener = record["listener"]
        if listener in results:
            raise ValueError(f"{listener}: duplicate response")
        rows = record.pop("rows", None)
        if listener not in key or record != _packet(listener, key[listener]):
            raise ValueError(f"{path.name}: wrong room or changed packet")
        if not isinstance(rows, list) or len(rows) != 3 or any(
            not isinstance(row, dict) or set(row) != set(HEADER)
            or any(not isinstance(v, str) for v in row.values()) for row in rows
        ):
            raise ValueError(f"{listener}: invalid response fields")
        results[listener] = rows
    if not results:
        raise ValueError("No JSON responses in this directory")
    return results


def score(root, returns=None):
    key = json.loads(_read_file(root / "private-key.json", 256 * 1024))
    if not isinstance(key, dict) or not 1 <= len(key) <= 96:
        raise ValueError("Invalid assignment key")
    for listener, clips in key.items():
        if len(listener) != 12 or any(c not in "0123456789abcdef" for c in listener):
            raise ValueError("Invalid listener code")
        if not isinstance(clips, dict) or set(clips) != {"1.wav", "2.wav", "3.wav"} or any(
            not isinstance(v, dict) or v.get("route") not in ROUTES
            or not isinstance(v.get("sha256"), str) or len(v["sha256"]) != 64
            for v in clips.values()
        ) or len({v["route"] for v in clips.values()}) != 3:
            raise ValueError("Invalid route assignment")
    responses = _returns(returns, key) if returns is not None else {}
    paired = {route: {field: [] for field in FIELDS} for route in ROUTES[:-1]}
    received = 0
    values = {route: {field: [] for field in FIELDS} for route in ROUTES}
    missing = []
    notes = []
    for listener, clips in key.items():
        folder = root / listener
        if folder.is_symlink() or not folder.is_dir():
            raise ValueError(f"{listener}: missing or linked packet")
        sheet = folder / "ratings.csv"
        _read_file(sheet, 128 * 1024)
        with sheet.open(encoding="utf-8-sig", newline="") as stream:
            reader = csv.DictReader(stream, strict=True)
            rows = list(reader)
            if reader.fieldnames != list(HEADER) or len(rows) != 3 or {r["clip"] for r in rows} != set(clips):
                raise ValueError(f"{listener}: expected each clip exactly once")
        if any(None in row or None in row.values() for row in rows):
            raise ValueError(f"{listener}: invalid column count")
        has_csv = any(row[field].strip() for row in rows for field in HEADER[1:])
        if listener in responses:
            if has_csv:
                raise ValueError(f"{listener}: both a CSV and a JSON response")
            rows = responses[listener]
            if {row["clip"] for row in rows} != set(clips):
                raise ValueError(f"{listener}: expected each clip exactly once")
        received += int(has_csv or listener in responses)
        by_route = {route: {} for route in ROUTES}
        for row in rows:
            name = row["clip"]
            if hashlib.sha256(_read_file(folder / name, 64 * 1024**2)).hexdigest() != clips[name]["sha256"]:
                raise ValueError(f"{listener}: changed audio for {name}")
            route = clips[name]["route"]
            if row["notes"]:
                notes.append({"listener": listener, "route": route, "notes": row["notes"]})
            for field in FIELDS:
                raw = row[field].strip()
                if not raw:
                    missing.append([listener, name, field])
                    continue
                if not raw.isdecimal() or (field in SCALES and not 1 <= int(raw) <= 5):
                    raise ValueError(f"{listener}: invalid {field} on {name}")
                values[route][field].append(int(raw))
                by_route[route][field] = int(raw)
        for baseline, fields in paired.items():
            for field in FIELDS:
                if field in by_route["current"] and field in by_route[baseline]:
                    fields[field].append(by_route["current"][field] - by_route[baseline][field])
    return {
        "assigned": len(key),
        "received": received,
        "current_minus_baseline": {
            route: {
                field: {"n": len(deltas), "median": statistics.median(deltas),
                        "lower": sum(x < 0 for x in deltas), "equal": deltas.count(0),
                        "higher": sum(x > 0 for x in deltas)}
                if deltas else {"n": 0}
                for field, deltas in fields.items()
            }
            for route, fields in paired.items()
        },
        "missing": missing,
        "notes": notes,
        "routes": {
            route: {
                field: {"n": len(data), "median": statistics.median(data), "range": [min(data), max(data)]}
                if data else {"n": 0}
                for field, data in fields.items()
            }
            for route, fields in values.items()
        },
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(required=True, dest="action")
    make = actions.add_parser("prepare")
    make.add_argument("room", type=Path)
    for route in ROUTES:
        make.add_argument("--" + route, type=Path, required=True)
    make.add_argument("--listeners", type=int, default=6)
    report = actions.add_parser("score")
    report.add_argument("room", type=Path)
    report.add_argument("--returns", type=Path, help="Folder of downloaded listener responses")
    args = parser.parse_args()
    try:
        if args.action == "prepare":
            prepare(args.room, vars(args), args.listeners)
        else:
            print(json.dumps(score(args.room, args.returns), indent=2))
    except (OSError, TypeError, ValueError, wave.Error, EOFError, csv.Error) as exc:
        parser.error(str(exc))
