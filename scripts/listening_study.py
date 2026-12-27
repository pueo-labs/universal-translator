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


def prepare(out, takes, listeners):
    if not 1 <= listeners <= 96:
        raise ValueError("Choose 1 to 96 listeners per room")
    audio = {route: _audio(takes[route]) for route in ROUTES}
    if len({fmt for fmt, _ in audio.values()}) != 1:
        raise ValueError("Match sample rate, channels and sample width across takes")
    if len({pcm for _, pcm in audio.values()}) != len(ROUTES):
        raise ValueError("Each route needs a distinct recording")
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
        with (folder / "ratings.csv").open("x", encoding="utf-8", newline="") as sheet:
            writer = csv.writer(sheet)
            writer.writerow(HEADER)
            for name in clips:
                writer.writerow([name, *([""] * (len(HEADER) - 1))])
    (out / "private-key.json").write_text(json.dumps(key, indent=2), encoding="utf-8")


def score(root):
    key = json.loads((root / "private-key.json").read_text(encoding="utf-8"))
    values = {route: {field: [] for field in FIELDS} for route in ROUTES}
    missing = []
    notes = []
    for listener, clips in key.items():
        if len(listener) != 12 or any(c not in "0123456789abcdef" for c in listener):
            raise ValueError("Invalid listener code")
        folder = root / listener
        if set(clips) != {"1.wav", "2.wav", "3.wav"} or {v["route"] for v in clips.values()} != set(ROUTES):
            raise ValueError("Invalid route assignment")
        with (folder / "ratings.csv").open(encoding="utf-8-sig", newline="") as sheet:
            reader = csv.DictReader(sheet)
            rows = list(reader)
            if reader.fieldnames != list(HEADER) or len(rows) != 3 or {r["clip"] for r in rows} != set(clips):
                raise ValueError(f"{listener}: expected each clip exactly once")
        for row in rows:
            name = row["clip"]
            if None in row or None in row.values():
                raise ValueError(f"{listener}: invalid column count")
            if hashlib.sha256((folder / name).read_bytes()).hexdigest() != clips[name]["sha256"]:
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
    return {
        "assigned": len(key),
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
    actions.add_parser("score").add_argument("room", type=Path)
    args = parser.parse_args()
    try:
        if args.action == "prepare":
            prepare(args.room, vars(args), args.listeners)
        else:
            print(json.dumps(score(args.room), indent=2))
    except (OSError, ValueError, wave.Error, EOFError, csv.Error) as exc:
        parser.error(str(exc))
