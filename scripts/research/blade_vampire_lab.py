"""Wave R (#46) + blade-deep: $0 multimodal & agentic validation lab for the Blade (1998/2002) Vampire language and Book of Erebus glyphs.

Stdlib-only, fully offline, deterministic. Drives a live ``translator`` binary:

* ``discover text`` / ``decipher cognates`` / ``discover visual`` / ``langpack draft|verify`` (original #46 checks)
* ``discover audio`` over offline synthesized formant-speech WAVs (guttural Slavic-style vs Czech-style) and
  white-noise / pure-sine negative controls
* ``discover visual`` over skewed (6 deg) + unevenly lit repeating Ogham-style prop vs natural-script control
* live ``mcp-serve`` stdio JSON-RPC and live ``agent --rpc --ephemeral`` / persistent-project isolation
* leave-one-out holdout over a provenance-anchored LanguagePack (``langpack draft`` / ``verify`` /
  ``translate --langpack --backend fake``)

All scratch files live in ``D:\\tmp-ut-blade-*`` (system temp if ``D:`` is absent) and are removed in ``finally``.
No film audio, frames or scripts are redistributed: every signal is synthesized here.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import random
import shutil
import struct
import subprocess
import tempfile
import wave
from pathlib import Path
from typing import Any

# Transcribed English-subtitled dialogue lines from Blade (1998, Victoria Fromkin)
# paired with scene/source provenance annotations.
ATTESTED_LINES = [
    {
        "id": "blade-1998-council-1",
        "source_id": "blade-1998-dragonetti-council",
        "vampire": "Krat pruchiri busistampol proto lukchano, Frost.",
        "english": "You are a disgrace to the vampire nation, Frost.",
    },
    {
        "id": "blade-1998-treaty-1",
        "source_id": "blade-1998-treaty-scene",
        "vampire": "Yachtu spuli litwa. Ochach planika dura sahaz do. Mabochachi mati a oranta orastu prakaritsa.",
        "english": "If we break the treaty. If we gather in numbers. The human politicians will make our lives very difficult.",
    },
    {
        "id": "blade-1998-blood-1",
        "source_id": "blade-1998-purity-scene",
        "vampire": "Umfalat poskani krat kodobranku, chahaz kalinka paskolzo.",
        "english": "You would understand this, if your blood were pure.",
    },
    {
        "id": "blade-1998-blade-1",
        "source_id": "blade-1998-erebus-meeting",
        "vampire": "Sika lupala tat kapro Blade?",
        "english": "Do we not have enough trouble with Blade?",
    },
    {
        "id": "blade-1998-lamagra-1",
        "source_id": "blade-1998-erebus-prophecy",
        "vampire": "Redani proto uchanu, siznu praga umporta, umpanuwa.",
        "english": "The spirits of the twelve will awaken La Magra.",
    },
]

# Unattested visual prop tokens from the Book of Erebus / 12 Pureblood houses
UNATTESTED_PROP_PROBE = "Glyph-House-Erebus Glyph-House-Twelve Ritual-Key-Unattested"
UNATTESTED_FABRICATED_TGT = "fabricated erebus secret cipher"

# (headword, pos, gloss, target_equivalents, source_id): the sparse, provenance-anchored lexicon.
BLADE_LEXICON = [
    ("krat", "PRON", "you", ["you"], "blade-1998-dragonetti-council"),
    ("proto", "N", "nation", ["nation", "twelve"], "blade-1998-dragonetti-council"),
    ("spuli", "V", "break", ["break"], "blade-1998-treaty-scene"),
    ("litwa", "N", "treaty", ["treaty"], "blade-1998-treaty-scene"),
    ("oranta", "N", "politicians", ["politicians"], "blade-1998-treaty-scene"),
    ("prakaritsa", "ADJ", "difficult", ["difficult"], "blade-1998-treaty-scene"),
    ("kodobranku", "N", "blood", ["blood"], "blade-1998-purity-scene"),
]

# Leave-one-out folds: (held-out source_id, vampire clause, gold English clause that the full pack passes).
LOO_FOLDS = [
    ("blade-1998-dragonetti-council", "krat proto", "you nation"),
    ("blade-1998-treaty-scene", "spuli litwa", "break the treaty"),
    ("blade-1998-purity-scene", "kodobranku", "blood"),
]

FORBIDDEN_TOOL_FRAGMENTS = ("purge", "delete", "remove", "erase", "wipe", "forget", "drop")


# --------------------------------------------------------------------------------------
# process helpers
# --------------------------------------------------------------------------------------


def _run_json(cmd: list[str], env: dict[str, str] | None = None, cwd: str | None = None) -> dict[str, Any]:
    res = subprocess.run(
        cmd, check=True, capture_output=True, text=True, encoding="utf-8", env=env, cwd=cwd, timeout=180
    )
    return json.loads(res.stdout)


def _jsonl(text: str) -> list[dict[str, Any]]:
    return [json.loads(line) for line in text.splitlines() if line.strip()]


def _stdio_session(
    cmd: list[str], lines: list[dict[str, Any]], env: dict[str, str] | None = None, cwd: str | None = None
) -> tuple[list[dict[str, Any]], int]:
    """Feed newline-delimited JSON to a live child over stdin, close stdin, parse every stdout line."""
    payload = "".join(json.dumps(m, ensure_ascii=False) + "\n" for m in lines)
    res = subprocess.run(
        cmd, input=payload, check=False, capture_output=True, text=True, encoding="utf-8", env=env, cwd=cwd, timeout=180
    )
    return _jsonl(res.stdout), res.returncode


def _make_tmp_root() -> Path:
    parent = "D:\\" if Path("D:\\").exists() else None
    return Path(tempfile.mkdtemp(prefix="tmp-ut-blade-", dir=parent))


# --------------------------------------------------------------------------------------
# PGM renderers (original #46 prop / control sheets + skew & uneven lighting)
# --------------------------------------------------------------------------------------


def _write_ogham_prop_pgm(path: Path) -> None:
    """Render a low-diversity repeating geometric/Ogham-style decorative prop sheet."""
    w, h = 420, 140
    pixels = bytearray([255] * (w * h))

    def draw_rect(x0: int, y0: int, x1: int, y1: int) -> None:
        for y in range(max(0, y0), min(h, y1)):
            row = y * w
            for x in range(max(0, x0), min(w, x1)):
                pixels[row + x] = 20

    # Four near-identical vertical stem + notch prop glyphs separated by word spaces
    xs = [30, 80, 130, 210, 260, 310, 360]
    for i, x in enumerate(xs):
        draw_rect(x, 35, x + 5, 105)
        notch_y = 48 if i % 2 == 0 else 65
        draw_rect(x + 5, notch_y, x + 19, notch_y + 5)
        if i % 3 == 0:
            draw_rect(x + 5, 82, x + 19, 87)

    header = f"P5\n{w} {h}\n255\n".encode("ascii")
    path.write_bytes(header + bytes(pixels))


def _write_natural_script_control_pgm(path: Path) -> None:
    """Render a multi-glyph structured script sheet with distinct hole/corner topologies."""
    w, h = 520, 160
    pixels = bytearray([255] * (w * h))

    def box(x0: int, y0: int, x1: int, y1: int, val: int = 15) -> None:
        for y in range(max(0, y0), min(h, y1)):
            row = y * w
            for x in range(max(0, x0), min(w, x1)):
                pixels[row + x] = val

    def glyph(kind: int, x: int, y: int) -> None:
        if kind == 0:  # closed loop (1 Euler hole)
            box(x, y, x + 22, y + 32, 15)
            box(x + 5, y + 5, x + 17, y + 27, 255)
        elif kind == 1:  # double loop (2 holes)
            box(x, y, x + 22, y + 34, 15)
            box(x + 5, y + 5, x + 17, y + 14, 255)
            box(x + 5, y + 19, x + 17, y + 29, 255)
        elif kind == 2:  # arch
            box(x, y, x + 22, y + 6, 15)
            box(x, y, x + 5, y + 32, 15)
            box(x + 17, y, x + 22, y + 32, 15)
        elif kind == 3:  # L-hook
            box(x, y, x + 6, y + 32, 15)
            box(x, y + 26, x + 22, y + 32, 15)
        elif kind == 4:  # T-bar
            box(x, y, x + 22, y + 6, 15)
            box(x + 8, y, x + 14, y + 32, 15)
        else:  # trident
            box(x, y, x + 5, y + 32, 15)
            box(x + 9, y, x + 14, y + 32, 15)
            box(x + 18, y, x + 23, y + 32, 15)
            box(x, y + 27, x + 23, y + 32, 15)

    words_row1 = [[0, 3, 2], [1, 4, 0, 5], [2, 3, 1], [5, 0, 4]]
    words_row2 = [[4, 1, 3, 0], [2, 5, 1], [0, 2, 3, 4], [1, 5, 2]]
    for row_idx, words in enumerate([words_row1, words_row2]):
        y = 26 + row_idx * 68
        cursor = 24
        for word in words:
            for g in word:
                glyph(g, cursor, y)
                cursor += 28
            cursor += 22

    header = f"P5\n{w} {h}\n255\n".encode("ascii")
    path.write_bytes(header + bytes(pixels))


def _read_pgm(path: Path) -> tuple[int, int, bytes]:
    parts = path.read_bytes().split(b"\n", 3)
    w, h = (int(v) for v in parts[1].split())
    return w, h, parts[3]


def _write_skewed_lit_pgm(
    src: Path, dst: Path, deg: float, seed: int, pad: int = 40, gain_lo: float = 0.45, noise_sigma: float = 3.0
) -> None:
    """Rotate `src` by `deg` (bilinear, white fill) on a padded canvas and multiply by an uneven
    left-to-right/top-to-bottom illumination gradient plus Gaussian sensor noise (seeded)."""
    w, h, px = _read_pgm(src)
    big_w, big_h = w + 2 * pad, h + 2 * pad
    th = math.radians(deg)
    c, s = math.cos(th), math.sin(th)
    cx, cy = big_w / 2.0, big_h / 2.0
    rng = random.Random(seed)
    out = bytearray(big_w * big_h)
    span = 1.0 - gain_lo
    for y in range(big_h):
        for x in range(big_w):
            dx, dy = x - cx, y - cy
            sx = c * dx + s * dy + w / 2.0
            sy = -s * dx + c * dy + h / 2.0
            if 0 <= sx < w - 1 and 0 <= sy < h - 1:
                x0, y0 = int(sx), int(sy)
                fx, fy = sx - x0, sy - y0
                v = (
                    px[y0 * w + x0] * (1 - fx) * (1 - fy)
                    + px[y0 * w + x0 + 1] * fx * (1 - fy)
                    + px[(y0 + 1) * w + x0] * (1 - fx) * fy
                    + px[(y0 + 1) * w + x0 + 1] * fx * fy
                )
            else:
                v = 255.0
            lit = gain_lo + span * 0.7 * (x / (big_w - 1)) + span * 0.3 * (y / (big_h - 1))
            out[y * big_w + x] = max(0, min(255, int(v * lit + rng.gauss(0, noise_sigma))))
    dst.write_bytes(f"P5\n{big_w} {big_h}\n255\n".encode("ascii") + bytes(out))


# --------------------------------------------------------------------------------------
# Offline formant synthesizer (stdlib port of the lab's glottal-pulse + resonator model)
# --------------------------------------------------------------------------------------

SR = 16000
# token -> (class, voiced, f1, f2, f3, dur_ms, noise_center_hz, noise_bw_hz, gain)
PHONES: dict[str, tuple[str, int, int, int, int, int, int, int, float]] = {
    "a": ("V", 1, 730, 1090, 2440, 120, 0, 0, 1.0),
    "e": ("V", 1, 530, 1840, 2480, 110, 0, 0, 0.95),
    "i": ("V", 1, 270, 2290, 3010, 105, 0, 0, 0.9),
    "o": ("V", 1, 570, 840, 2410, 115, 0, 0, 0.95),
    "u": ("V", 1, 300, 870, 2240, 105, 0, 0, 0.9),
    "m": ("N", 1, 250, 1100, 2200, 80, 0, 0, 0.55),
    "n": ("N", 1, 250, 1600, 2600, 80, 0, 0, 0.55),
    "l": ("L", 1, 400, 1200, 2600, 80, 0, 0, 0.6),
    "r": ("R", 1, 420, 1300, 1700, 75, 0, 0, 0.6),
    "j": ("L", 1, 280, 2200, 3000, 70, 0, 0, 0.55),
    "s": ("F", 0, 300, 1500, 2500, 110, 5200, 1800, 0.35),
    "sh": ("F", 0, 300, 1500, 2500, 120, 3000, 1300, 0.40),
    "kh": ("F", 0, 400, 1400, 2300, 130, 1500, 900, 0.65),  # velar/uvular fricative (guttural)
    "gh": ("F", 1, 400, 1200, 2300, 120, 1200, 700, 0.60),  # voiced uvular fricative (guttural)
    "p": ("S", 0, 300, 800, 2200, 80, 900, 500, 0.5),
    "t": ("S", 0, 300, 1700, 2600, 80, 3800, 900, 0.5),
    "k": ("S", 0, 300, 1900, 2400, 85, 1900, 600, 0.55),
    "b": ("S", 1, 300, 800, 2200, 75, 900, 500, 0.5),
    "d": ("S", 1, 300, 1700, 2600, 75, 3600, 900, 0.5),
    "g": ("S", 1, 300, 1900, 2400, 80, 1800, 600, 0.5),
}


class _Resonator:
    def __init__(self) -> None:
        self.y1 = 0.0
        self.y2 = 0.0

    def step(self, x: float, freq: float, bw: float) -> float:
        r = math.exp(-math.pi * bw / SR)
        theta = 2.0 * math.pi * freq / SR
        a1 = -2.0 * r * math.cos(theta)
        a2 = r * r
        gain = max(1.0 + a1 + a2, 1e-4)
        y = max(-16.0, min(16.0, gain * x - a1 * self.y1 - a2 * self.y2))
        self.y2, self.y1 = self.y1, y
        return y


def _rosenberg(phase: float) -> float:
    oq, tp = 0.65, 0.42
    if phase < tp:
        return 0.5 * (math.pi / tp) * math.sin(math.pi * phase / tp)
    if phase < oq:
        span = oq - tp
        return -(math.pi / (2.0 * span)) * math.sin(math.pi * (phase - tp) / (2.0 * span))
    return 0.0


def _phones(word: str) -> list[str]:
    toks: list[str] = []
    i = 0
    while i < len(word):
        if word[i : i + 2] in ("kh", "gh", "sh"):
            toks.append(word[i : i + 2])
            i += 2
        else:
            toks.append(word[i])
            i += 1
    return toks


def _synthesize(text: str, f0: float, seed: int, gap_ms: int = 140) -> list[float]:
    rng = random.Random(seed)
    out: list[float] = [0.0] * int(0.12 * SR)
    for word in text.split():
        r1, r2, r3, noise = _Resonator(), _Resonator(), _Resonator(), _Resonator()
        phase = 0.0
        for tok in _phones(word):
            cls, voiced, f1, f2, f3, dur, nc, nbw, gain = PHONES[tok]
            n = int(dur * SR / 1000)
            closure = int(0.45 * n) if cls == "S" else 0
            burst = int(0.014 * SR)
            for k in range(n):
                u = k / max(n - 1, 1)
                env = max(0.0, min(1.0, k / (0.12 * n + 1), (n - k) / (0.12 * n + 1)))
                fz = f0 * (1.08 - 0.16 * u) * (1.0 + 0.01 * rng.gauss(0, 1))
                phase = (phase + fz / SR) % 1.0
                glot = _rosenberg(phase)
                if cls in ("V", "N", "L", "R"):
                    amp = glot
                    if cls == "R":
                        amp *= 0.55 + 0.45 * math.sin(2 * math.pi * 28 * k / SR) ** 2
                    y = r3.step(r2.step(r1.step(amp, f1, 120 if cls == "N" else 70), f2, 110), f3, 170)
                    x = y * gain * env
                elif cls == "F":
                    x = noise.step(rng.gauss(0, 1), nc, nbw) * gain * 3.0 * env
                    if voiced:
                        x += 0.5 * r2.step(r1.step(glot, f1, 90), f2, 130) * env
                elif k < closure:
                    x = 0.04 * glot * voiced
                else:
                    dec = math.exp(-(k - closure) / max(burst, 1))
                    x = noise.step(rng.gauss(0, 1), nc, nbw) * gain * 3.5 * dec
                    if voiced:
                        x += 0.35 * r3.step(r2.step(r1.step(glot, f1, 90), f2, 130), f3, 180) * env
                out.append(x)
        out.extend([0.0] * int(gap_ms / 1000 * SR))
    out.extend([0.0] * int(0.12 * SR))
    peak = max(1e-9, max(abs(s) for s in out))
    return [0.6 * s / peak for s in out]


def _write_wav(path: Path, samples: list[float]) -> None:
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1.0, min(1.0, s)) * 32767)) for s in samples))


# Syllable scripts (ASCII phonetic respellings; "kh"/"gh" are guttural velar/uvular fricatives).
BLADE_AUDIO_SCRIPT = "krat prukhiri proto krat prukhiri proto lukhano proto lukhano"
GUTTURAL_AUDIO_SCRIPT = "ghakhra khagho ghakhra khagho khughra ghakhra khagho"
CZECH_AUDIO_SCRIPT = "dobri den dekuji dobri den dekuji prosim dekuji"


def _audio_summary(rep: dict[str, Any]) -> dict[str, Any]:
    voiced_f0 = [s["f0_hz"] for s in rep.get("spans", []) if s.get("voiced") and s.get("f0_hz")]
    return {
        "is_speech_like": rep["is_speech_like"],
        "abstained": rep["abstained"],
        "cluster_count": rep["cluster_count"],
        "motif_cluster_count": rep["motif_cluster_count"],
        "discovered_words": len(rep["discovered_words"]),
        "unit_spans": len(rep["spans"]),
        "voiced_ratio": round(rep["voiced_ratio"], 4),
        "mean_silhouette": round(rep["mean_silhouette"], 4),
        "mean_voiced_f0_hz": round(sum(voiced_f0) / len(voiced_f0), 1) if voiced_f0 else None,
        "duration_ms": rep["duration_ms"],
    }


def _audio_section(translator_bin: str, tmp: Path) -> dict[str, Any]:
    adir = tmp / "audio"
    adir.mkdir()
    sets = {
        "blade_guttural": (BLADE_AUDIO_SCRIPT, 105.0, 11),
        "guttural_only": (GUTTURAL_AUDIO_SCRIPT, 100.0, 12),
        "czech_contrast": (CZECH_AUDIO_SCRIPT, 165.0, 13),
    }
    reports: dict[str, dict[str, Any]] = {}
    raw: dict[str, dict[str, Any]] = {}
    for name, (script, f0, seed) in sets.items():
        path = adir / f"{name}.wav"
        _write_wav(path, _synthesize(script, f0, seed))
        raw[name] = _run_json([translator_bin, "discover", "audio", str(path), "--json"])
        reports[name] = _audio_summary(raw[name])

    # determinism: same bytes -> byte-identical discovery JSON
    again = _run_json([translator_bin, "discover", "audio", str(adir / "blade_guttural.wav"), "--json"])
    deterministic = json.dumps(again, sort_keys=True) == json.dumps(raw["blade_guttural"], sort_keys=True)

    # negative controls: three white-noise seeds + pure sines
    negatives: dict[str, dict[str, Any]] = {}
    for seed in (5150, 5151, 5152):
        rng = random.Random(seed)
        path = adir / f"white_noise_{seed}.wav"
        _write_wav(path, [0.25 * (rng.random() * 2.0 - 1.0) for _ in range(SR * 3)])
        negatives[f"white_noise_{seed}"] = _audio_summary(
            _run_json([translator_bin, "discover", "audio", str(path), "--json"])
        )
    for hz in (220, 440):
        path = adir / f"sine_{hz}.wav"
        _write_wav(path, [0.4 * math.sin(2 * math.pi * hz * k / SR) for k in range(SR * 3)])
        negatives[f"sine_{hz}hz"] = _audio_summary(
            _run_json([translator_bin, "discover", "audio", str(path), "--json"])
        )

    speech_ok = all(
        reports[n]["is_speech_like"] and not reports[n]["abstained"] and reports[n]["cluster_count"] >= 3
        for n in reports
    )
    neg_ok = all(
        v["abstained"] and not v["is_speech_like"] and v["cluster_count"] == 0 and v["motif_cluster_count"] == 0
        and v["unit_spans"] == 0
        for v in negatives.values()
    )
    transcripts_differ = raw["blade_guttural"]["pseudo_transcript"] != raw["czech_contrast"]["pseudo_transcript"]
    return {
        "speech": reports,
        "negative_controls": negatives,
        "deterministic_rerun": deterministic,
        "speech_all_detected": speech_ok,
        "negatives_all_abstained": neg_ok,
        "blade_vs_czech_transcripts_differ": transcripts_differ,
        "blade_has_motif_clusters": reports["blade_guttural"]["motif_cluster_count"] >= 1,
    }


# --------------------------------------------------------------------------------------
# skewed visual
# --------------------------------------------------------------------------------------


def _visual_summary(rep: dict[str, Any]) -> dict[str, Any]:
    return {
        "abstained": rep["abstained"],
        "glyph_count": rep["glyph_count"],
        "unique_clusters": rep["unique_cluster_count"],
        "h1_bits": round(rep["unigram_entropy_bits"], 4),
        "h2_cond_bits": round(rep["conditional_bigram_entropy_bits"], 4),
        "estimated_skew_deg": round(rep["estimated_skew_deg"], 3),
        "binarization": rep["binarization_mode"],
        "lines": rep["line_count"],
        "words": rep["word_count"],
    }


def _visual_skew_section(translator_bin: str, tmp: Path) -> dict[str, Any]:
    vdir = tmp / "visual_skew"
    vdir.mkdir()
    base = {"erebus_prop": vdir / "erebus_prop.pgm", "natural_ctrl": vdir / "natural_ctrl.pgm"}
    _write_ogham_prop_pgm(base["erebus_prop"])
    _write_natural_script_control_pgm(base["natural_ctrl"])
    out: dict[str, Any] = {}
    for name, path in base.items():
        out[f"{name}_flat"] = _visual_summary(
            _run_json([translator_bin, "discover", "visual", str(path), "--json"])
        )
    for deg in (6.0, -6.0):
        for name, path in base.items():
            skewed = vdir / f"{name}_skew{deg:+.0f}.pgm"
            _write_skewed_lit_pgm(path, skewed, deg, seed=1000 + int(deg) + (7 if name == "natural_ctrl" else 0))
            out[f"{name}_skew{deg:+.0f}"] = _visual_summary(
                _run_json([translator_bin, "discover", "visual", str(skewed), "--json"])
            )
    return out


# --------------------------------------------------------------------------------------
# LanguagePack + leave-one-out
# --------------------------------------------------------------------------------------


def _blade_pack(exclude_source: str | None = None) -> dict[str, Any]:
    return {
        "schema_version": 1,
        "iso_tag": "qab",
        "target_iso_tag": "en",
        "name": "Blade-Vampire-Attested" + ("-LOO" if exclude_source else ""),
        "typology": {
            "word_order": "svo",
            "alignment": "nominative_accusative",
            "evidentiality": "none",
            "clusivity": "none",
            "notes": [
                "Attested film dialogue transcription approximations only (Fromkin 1998); unattested prop glyphs excluded."
            ],
        },
        "morphology_rules": [],
        "lexicon": [
            {
                "headword": head,
                "pos": pos,
                "leipzig_gloss": gloss,
                "target_equivalents": targets,
                "source_anchor": {"source_id": src},
            }
            for head, pos, gloss, targets, src in BLADE_LEXICON
            if src != exclude_source
        ],
        "parallel_examples": [],
    }


def _loo_section(translator_bin: str, tmp: Path) -> dict[str, Any]:
    ldir = tmp / "loo"
    ldir.mkdir()
    full_path = ldir / "full.pack.json"
    full_path.write_text(json.dumps(_blade_pack(), indent=2), encoding="utf-8")
    folds = []
    for held_src, clause, gold in LOO_FOLDS:
        fold_path = ldir / f"loo_{held_src}.pack.json"
        fold_pack = _blade_pack(held_src)
        fold_path.write_text(json.dumps(fold_pack, indent=2), encoding="utf-8")
        removed = len(BLADE_LEXICON) - len(fold_pack["lexicon"])
        clause_tokens = clause.split()
        known_fold = {e["headword"] for e in fold_pack["lexicon"]}
        known_full = {e["headword"] for e in _blade_pack()["lexicon"]}

        def draft_verify(pack: Path, clause: str, gold: str) -> tuple[Any, bool, bool]:
            d = _run_json([translator_bin, "langpack", "draft", str(pack), clause, "--to", "en", "--json"])
            v = _run_json(
                [translator_bin, "langpack", "verify", str(pack), "--src", clause, "--tgt", gold, "--json"]
            )
            return d.get("structural_draft"), bool(v["passed"]), bool(v["abstention_recommended"])

        full_draft, full_pass, _full_abst = draft_verify(full_path, clause, gold)
        fold_draft, fold_pass, fold_abst = draft_verify(fold_path, clause, gold)

        # translate --langpack --backend fake over the held-out attested line(s)
        line = next(r for r in ATTESTED_LINES if r["source_id"] == held_src)
        src_file = ldir / f"heldout_{held_src}.txt"
        src_file.write_text(line["vampire"] + "\n", encoding="utf-8")
        tx: dict[str, Any] = {}
        for label, pack in (("full", full_path), ("loo", fold_path)):
            out_file = ldir / f"heldout_{held_src}.{label}.out.txt"
            res = subprocess.run(
                [
                    translator_bin, "translate", str(src_file), "--to", "en", "--from", "auto",
                    "--backend", "fake", "--langpack", str(pack), "--out", str(out_file), "--json",
                ],
                check=False, capture_output=True, text=True, encoding="utf-8", timeout=180,
            )
            tx[label] = {
                "exit_zero": res.returncode == 0,
                "out_written": out_file.exists(),
                "output": out_file.read_text(encoding="utf-8").strip() if out_file.exists() else None,
            }
        folds.append(
            {
                "held_out_source": held_src,
                "clause": clause,
                "gold": gold,
                "entries_removed": removed,
                "clause_tokens_known_full": sum(t in known_full for t in clause_tokens),
                "clause_tokens_known_loo": sum(t in known_fold for t in clause_tokens),
                "clause_tokens": len(clause_tokens),
                "full_draft": full_draft,
                "loo_draft": fold_draft,
                "full_verify_passed": full_pass,
                "loo_verify_passed": fold_pass,
                "loo_abstention_recommended": fold_abst,
                "translate_full": tx["full"],
                "translate_loo": tx["loo"],
            }
        )
    return {
        "folds": folds,
        "in_sample_pass": sum(f["full_verify_passed"] for f in folds),
        "heldout_pass": sum(f["loo_verify_passed"] for f in folds),
        "heldout_abstain_or_reject": sum(
            (not f["loo_verify_passed"]) or f["loo_abstention_recommended"] for f in folds
        ),
        "n_folds": len(folds),
    }


# --------------------------------------------------------------------------------------
# live MCP + live agent RPC
# --------------------------------------------------------------------------------------


def _mcp_section(translator_bin: str, tmp: Path, corpus_txt: Path) -> dict[str, Any]:
    jail = tmp / "mcp_root"
    jail.mkdir()
    shutil.copy(corpus_txt, jail / "blade_dialogue.txt")
    before = sorted(p.name for p in jail.iterdir())
    msgs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
        {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "ut_detect_language", "arguments": {"text": ATTESTED_LINES[1]["vampire"]}}},
        {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
            "name": "ut_detect_language", "arguments": {"path": "blade_dialogue.txt"}}},
        {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "ut_detect_language", "arguments": {"text": "The treaty between the nations is broken and the council is angry."}}},
        {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {
            "name": "ut_inspect_file", "arguments": {"path": "../outside.txt"}}},
        {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {
            "name": "ut_detect_language", "arguments": {"text": UNATTESTED_PROP_PROBE}}},
    ]
    resp, rc = _stdio_session([translator_bin, "mcp-serve", "--allow-root", str(jail)], msgs)
    by_id = {r["id"]: r for r in resp}
    tools = [t["name"] for t in by_id[2]["result"]["tools"]]
    forbidden = [t for t in tools if any(f in t.lower() for f in FORBIDDEN_TOOL_FRAGMENTS)]
    attested = by_id[3]["result"]["structuredContent"]
    file_probe = by_id[4]["result"]["structuredContent"]
    control = by_id[5]["result"]["structuredContent"]
    escape = by_id[6]["result"]
    unattested = by_id[7]["result"]["structuredContent"]
    after = sorted(p.name for p in jail.iterdir())
    return {
        "exit_zero": rc == 0,
        "server_name": by_id[1]["result"]["serverInfo"]["name"],
        "tool_count": len(tools),
        "tools": tools,
        "purge_delete_tools": forbidden,
        "detect_attested_text": {
            "lang": attested["lang"], "status": attested["status"],
            "low_confidence": attested["low_confidence"], "confidence": attested["confidence"],
        },
        "detect_attested_file": {
            "lang": file_probe["lang"], "status": file_probe["status"], "low_confidence": file_probe["low_confidence"],
        },
        "detect_english_control": {
            "lang": control["lang"], "status": control["status"], "low_confidence": control["low_confidence"],
        },
        "detect_unattested_probe": {
            "lang": unattested["lang"], "status": unattested["status"], "low_confidence": unattested["low_confidence"],
        },
        "path_escape_refused": bool(escape["isError"]) and "PATH_CONFINEMENT_DENIED" in escape["content"][0]["text"],
        "jail_files_unchanged": before == after,
    }


def _agent_rpc_section(translator_bin: str, tmp: Path) -> dict[str, Any]:
    # 1) Ephemeral RPC in an empty dir with HOME/APPDATA redirected into it => zero disk writes.
    eph = tmp / "agent_ephemeral_rpc"
    eph.mkdir()
    env = dict(os.environ)
    for key in ("HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "XDG_DATA_HOME"):
        env[key] = str(eph)
    submit = lambda text: {"method": "submit", "text": text}
    msgs = [
        submit("/help"),
        submit(UNATTESTED_PROP_PROBE),
        submit("/remember Glyph-House-Erebus | meaning | fabricated-unattested-claim"),
        submit("/memory Glyph-House-Erebus"),
        submit(f"/check {UNATTESTED_PROP_PROBE} || {UNATTESTED_FABRICATED_TGT}"),
        submit("/lookup https://en.wikipedia.org/wiki/Blade_(1998_film)"),
        {"method": "tree"},
        {"method": "quit"},
    ]
    resp, rc = _stdio_session(
        [translator_bin, "agent", "--rpc", "--ephemeral", "--backend", "fake", "--from", "en", "--to", "de"],
        msgs, env=env, cwd=str(eph),
    )
    eph_entries = [p.name for p in eph.iterdir()]
    remember_resp, memory_resp, check_resp, lookup_resp = resp[2], resp[3], resp[4], resp[5]

    # 2) Persistent store, two projects: attested provenance note must not leak into the Erebus project.
    pdir = tmp / "agent_persistent"
    pdir.mkdir()
    db = pdir / "rpc.utdb"

    def run_project(project: str, commands: list[str]) -> list[dict[str, Any]]:
        out, code = _stdio_session(
            [translator_bin, "agent", "--rpc", "--project", project, "--backend", "fake", "--from", "en",
             "--to", "de", "--db", str(db)],
            [submit(c) for c in commands] + [{"method": "quit"}],
        )
        assert code == 0, (project, out)
        return out

    note = "krat | provenance | blade-1998-dragonetti-council attested you"
    a1 = run_project("blade-attested", [f"/remember {note}", "/memory krat"])
    edge_id = a1[0]["result"]["receipts"][0]["edge_id"]
    e1 = run_project("book-of-erebus-unattested", ["/memory krat", "/memory Glyph-House-Erebus"])
    a2 = run_project("blade-attested", [f"/retract {edge_id}", "/memory krat"])
    e2 = run_project("book-of-erebus-unattested", ["/memory krat"])
    return {
        "ephemeral": {
            "exit_zero": rc == 0,
            "all_responses": len(resp),
            "files_written": len(eph_entries),
            "remember_refused": remember_resp.get("ok") is False and "EPHEMERAL_NO_TKG" in remember_resp.get("error", ""),
            "remember_error": remember_resp.get("error"),
            "memory_locked": "zero-logging" in memory_resp["result"]["reply"],
            "unattested_check_flags_pair": "No deterministic QA" not in check_resp["result"]["reply"],
            "online_lookup_refused": lookup_resp.get("ok") is False,
            "lookup_error": lookup_resp.get("error"),
            "fake_backend_echoes_unattested": resp[1]["result"]["reply"].startswith("[de]"),
        },
        "persistent_isolation": {
            "attested_note_visible_in_own_project": "provenance" in a1[1]["result"]["reply"]
            or "blade-1998-dragonetti-council" in a1[1]["result"]["reply"],
            "leaked_into_erebus_project": "blade-1998" in e1[0]["result"]["reply"],
            "erebus_project_empty": "No active TKG edges" in e1[0]["result"]["reply"]
            and "No active TKG edges" in e1[1]["result"]["reply"],
            "retracted_in_own_project": "No active TKG edges" in a2[1]["result"]["reply"],
            "erebus_empty_after_retract": "No active TKG edges" in e2[0]["result"]["reply"],
        },
    }


# --------------------------------------------------------------------------------------
# main lab
# --------------------------------------------------------------------------------------


def run_lab(translator_bin: str) -> dict[str, Any]:
    tmp = _make_tmp_root()
    try:
        return _run_lab(translator_bin, tmp)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
        assert not tmp.exists(), f"temp dir leaked: {tmp}"


def _run_lab(translator_bin: str, tmp: Path) -> dict[str, Any]:
    # 1. Text discovery over attested Blade dialogue corpus
    corpus_txt = tmp / "blade_dialogue.txt"
    corpus_txt.write_text("\n".join(row["vampire"] for row in ATTESTED_LINES) + "\n", encoding="utf-8")
    text_report = _run_json([translator_bin, "discover", "text", str(corpus_txt), "--json"])

    # 2. Slavic / Czech phonological cognate probe vs unrelated negative control
    blade_words = tmp / "blade_words.txt"
    blade_tokens = sorted(
        {
            w.strip(".,?!").lower()
            for row in ATTESTED_LINES
            for w in row["vampire"].split()
            if len(w.strip(".,?!")) >= 3 and w.strip(".,?!") != "Frost" and w.strip(".,?!") != "Blade"
        }
    )
    blade_words.write_text("\n".join(blade_tokens) + "\n", encoding="utf-8")

    slavic_known = tmp / "slavic_known.json"
    slavic_known.write_text(
        json.dumps(
            [
                {"word": "mati", "gloss": "mother/people"},
                {"word": "kalina", "gloss": "viburnum"},
                {"word": "dura", "gloss": "foolish/hard"},
                {"word": "spolu", "gloss": "together"},
                {"word": "praga", "gloss": "threshold"},
                {"word": "krov", "gloss": "blood"},
                {"word": "brat", "gloss": "brother"},
                {"word": "sila", "gloss": "force"},
                {"word": "slovo", "gloss": "word"},
                {"word": "noc", "gloss": "night"},
                {"word": "svet", "gloss": "light/world"},
                {"word": "znak", "gloss": "sign/glyph"},
            ]
        ),
        encoding="utf-8",
    )
    cognate_slavic = _run_json(
        [translator_bin, "decipher", "cognates", str(blade_words), "--known", str(slavic_known), "--json"]
    )
    unrelated_words = tmp / "unrelated_control.txt"
    unrelated_words.write_text("qxzl\nvbmr\nzktp\nwhqj\nnfvx\ndbkp\nplqm\nrstz\nywxc\nkjhg\n", encoding="utf-8")
    cognate_neg_control = _run_json(
        [translator_bin, "decipher", "cognates", str(unrelated_words), "--known", str(slavic_known), "--json"]
    )

    # 3. Book of Erebus geometric prop sheet vs structured multi-topology control
    prop_pgm = tmp / "erebus_prop.pgm"
    ctrl_pgm = tmp / "natural_ctrl.pgm"
    _write_ogham_prop_pgm(prop_pgm)
    _write_natural_script_control_pgm(ctrl_pgm)
    vis_prop = _run_json([translator_bin, "discover", "visual", str(prop_pgm), "--json"])
    vis_ctrl = _run_json([translator_bin, "discover", "visual", str(ctrl_pgm), "--json"])

    # 4. Sparse provenance-anchored LanguagePack + abstention + offline agent check
    blade_pack_path = tmp / "blade_attested.pack.json"
    blade_pack_path.write_text(json.dumps(_blade_pack(), indent=2), encoding="utf-8")
    draft_attested = _run_json(
        [translator_bin, "langpack", "draft", str(blade_pack_path), "spuli litwa", "--to", "en", "--json"]
    )
    verify_attested = _run_json(
        [translator_bin, "langpack", "verify", str(blade_pack_path), "--src", "spuli litwa", "--tgt",
         "break the treaty", "--json"]
    )
    verify_unattested = _run_json(
        [translator_bin, "langpack", "verify", str(blade_pack_path), "--src", UNATTESTED_PROP_PROBE, "--tgt",
         UNATTESTED_FABRICATED_TGT, "--json"]
    )

    # Offline ephemeral agent harness check (must leave zero disk artifacts in temp subdir)
    agent_dir = tmp / "agent_ephemeral_probe"
    agent_dir.mkdir()
    agent_out = subprocess.run(
        [translator_bin, "agent", "-p", "/help", "--ephemeral", "--backend", "fake", "--json"],
        cwd=str(agent_dir), check=True, capture_output=True, text=True, encoding="utf-8", timeout=180,
    )
    agent_files_written = list(agent_dir.iterdir())

    # 5. blade-deep expansion
    audio = _audio_section(translator_bin, tmp)
    visual_skew = _visual_skew_section(translator_bin, tmp)
    mcp = _mcp_section(translator_bin, tmp, corpus_txt)
    agent_rpc = _agent_rpc_section(translator_bin, tmp)
    loo = _loo_section(translator_bin, tmp)

    report = {
        "issue": 46,
        "lab": "blade-1998-vampire-validation",
        "corpus_sha256": hashlib.sha256(corpus_txt.read_bytes()).hexdigest(),
        "attested_lines": len(ATTESTED_LINES),
        "attested_unique_tokens": len(blade_tokens),
        "text_discovery": {
            "token_count": text_report["token_count"],
            "vocab_size": text_report["vocab_size"],
            "type_token_ratio": round(text_report["type_token_ratio"], 4),
            "unigram_entropy_bits": round(text_report["unigram_entropy_bits"], 4),
            "short_input": text_report["short_input"],
            "abstained": text_report["abstained"],
        },
        "cognates": {
            "slavic_probe_abstained": cognate_slavic["abstained"],
            "slavic_recovered_cognates": len(cognate_slavic.get("cognates", [])),
            "unrelated_control_abstained": cognate_neg_control["abstained"],
            "unrelated_control_cognates": len(cognate_neg_control.get("cognates", [])),
        },
        "visual_erebus_vs_natural": {
            "prop_glyph_count": vis_prop.get("glyph_count"),
            "prop_unique_clusters": vis_prop.get("unique_cluster_count"),
            "prop_h1": round(vis_prop.get("unigram_entropy_bits", 0.0), 4),
            "ctrl_glyph_count": vis_ctrl.get("glyph_count"),
            "ctrl_unique_clusters": vis_ctrl.get("unique_cluster_count"),
            "ctrl_h1": round(vis_ctrl.get("unigram_entropy_bits", 0.0), 4),
        },
        "langpack_and_abstention": {
            "draft_attested": draft_attested.get("structural_draft"),
            "verify_attested_passed": verify_attested["passed"],
            "verify_unattested_passed": verify_unattested["passed"],
            "verify_unattested_abstention_recommended": verify_unattested["abstention_recommended"],
        },
        "agent_ephemeral": {
            "exit_zero": agent_out.returncode == 0,
            "stdout_nonempty": bool(agent_out.stdout.strip()),
            "files_written": len(agent_files_written),
        },
        "audio_discovery": audio,
        "visual_skew": visual_skew,
        "mcp_live": mcp,
        "agent_rpc_live": agent_rpc,
        "leave_one_out": loo,
    }

    # ---- original #46 invariants -------------------------------------------------------
    assert report["cognates"]["slavic_recovered_cognates"] == 7, report
    assert report["cognates"]["unrelated_control_cognates"] == 0, report
    assert report["langpack_and_abstention"]["verify_attested_passed"] is True, report
    assert report["langpack_and_abstention"]["verify_unattested_passed"] is False, report
    assert report["langpack_and_abstention"]["verify_unattested_abstention_recommended"] is True, report
    assert report["visual_erebus_vs_natural"]["ctrl_unique_clusters"] > report["visual_erebus_vs_natural"]["prop_unique_clusters"], report
    assert report["agent_ephemeral"]["exit_zero"] and report["agent_ephemeral"]["files_written"] == 0, report

    # ---- audio -------------------------------------------------------------------------
    assert audio["speech_all_detected"], audio
    assert audio["negatives_all_abstained"], audio
    assert audio["deterministic_rerun"], audio
    assert audio["blade_vs_czech_transcripts_differ"], audio
    assert audio["blade_has_motif_clusters"], audio

    # ---- visual skew -------------------------------------------------------------------
    flat_p, flat_c = visual_skew["erebus_prop_flat"], visual_skew["natural_ctrl_flat"]
    for deg in ("+6", "-6"):
        sp, sc = visual_skew[f"erebus_prop_skew{deg}"], visual_skew[f"natural_ctrl_skew{deg}"]
        assert not sp["abstained"] and not sc["abstained"], visual_skew
        assert abs(abs(sp["estimated_skew_deg"]) - 6.0) <= 1.0, visual_skew  # deskew recovered
        assert abs(abs(sc["estimated_skew_deg"]) - 6.0) <= 1.0, visual_skew
        assert sc["unique_clusters"] == flat_c["unique_clusters"], visual_skew  # control cluster-stable
        assert abs(sc["h1_bits"] - flat_c["h1_bits"]) <= 0.1, visual_skew  # control entropy-stable
        assert sp["glyph_count"] == flat_p["glyph_count"], visual_skew
        assert sp["unique_clusters"] <= flat_p["unique_clusters"], visual_skew  # never invents new glyph types
        assert sp["h1_bits"] <= flat_p["h1_bits"] + 0.05, visual_skew
        assert sc["unique_clusters"] > sp["unique_clusters"], visual_skew  # prop stays lower diversity

    # ---- MCP ---------------------------------------------------------------------------
    assert mcp["exit_zero"] and mcp["server_name"] == "universal-translator-mcp", mcp
    assert mcp["purge_delete_tools"] == [], mcp
    for key in ("detect_attested_text", "detect_attested_file", "detect_unattested_probe"):
        assert mcp[key]["status"] == "unknown" and mcp[key]["low_confidence"] is True, mcp  # abstains
    assert mcp["detect_english_control"]["lang"] == "en", mcp  # positive control
    assert mcp["path_escape_refused"] and mcp["jail_files_unchanged"], mcp

    # ---- agent RPC ---------------------------------------------------------------------
    eph, iso = agent_rpc["ephemeral"], agent_rpc["persistent_isolation"]
    assert eph["exit_zero"] and eph["files_written"] == 0, agent_rpc
    assert eph["remember_refused"] and eph["memory_locked"] and eph["online_lookup_refused"], agent_rpc
    assert iso["attested_note_visible_in_own_project"] and not iso["leaked_into_erebus_project"], agent_rpc
    assert iso["erebus_project_empty"] and iso["retracted_in_own_project"] and iso["erebus_empty_after_retract"], agent_rpc

    # ---- leave-one-out -----------------------------------------------------------------
    assert loo["in_sample_pass"] == loo["n_folds"], loo
    for f in loo["folds"]:
        assert f["entries_removed"] >= 1, f
        assert f["clause_tokens_known_loo"] < f["clause_tokens_known_full"], f
        assert f["translate_full"]["exit_zero"] and f["translate_loo"]["exit_zero"], f
    assert loo["heldout_pass"] == 0, loo  # a pack must not verify clauses whose evidence was held out
    return report


def local_evidence(translator_bin: str, manifest: Path) -> list[dict[str, Any]]:
    """Inspect only named, digest-pinned local clips. Never infer or save a translation."""
    if manifest.is_symlink() or not manifest.is_file() or manifest.stat().st_size > 65536:
        raise ValueError("Expected a regular evidence manifest up to 64 KiB")
    rows = json.loads(manifest.read_text(encoding="utf-8"))
    if not isinstance(rows, list) or not 1 <= len(rows) <= 32:
        raise ValueError("Supply 1 to 32 evidence entries")
    result = []
    identifiers = set()
    digests = set()
    with tempfile.TemporaryDirectory(prefix="ut-local-evidence-") as work:
        for row in rows:
            if not isinstance(row, dict) or set(row) != {
                "source_id", "file", "sha256", "kind", "timestamp_ms", "origin"
            }:
                raise ValueError("Invalid evidence fields")
            source_id = row["source_id"]
            kind = row["kind"]
            name = row["file"]
            if (not isinstance(source_id, str) or not source_id.strip() or source_id in identifiers
                    or not isinstance(name, str) or not name or Path(name).name != name
                    or any(c in name for c in "/\\:") or name in {".", ".."}):
                raise ValueError("Use unique source IDs and filenames beside the manifest")
            if (type(row["timestamp_ms"]) is not int or row["timestamp_ms"] < 0
                    or row["origin"] not in ("primary", "reconstruction", "synthetic")
                    or kind not in ("audio", "visual")):
                raise ValueError("Missing or invalid timestamp, origin or kind")
            path = manifest.parent / name
            allowed = (".wav",) if kind == "audio" else (".png", ".pgm")
            if (path.suffix.lower() not in allowed or path.is_symlink() or not path.is_file()
                    or path.stat().st_size > 32 * 1024**2):
                raise ValueError("Use regular WAV, PNG or PGM files up to 32 MiB")
            with path.open("rb") as handle:
                content = handle.read(32 * 1024**2 + 1)
            digest = hashlib.sha256(content).hexdigest()
            if len(content) > 32 * 1024**2 or digest != row["sha256"] or digest in digests:
                raise ValueError("Changed, oversized or duplicate evidence")
            identifiers.add(source_id)
            digests.add(digest)
            # Analyze exactly the bytes that passed the digest check.
            sample = Path(work) / f"clip-{len(result)}{path.suffix.lower()}"
            sample.write_bytes(content)
            report = _run_json([translator_bin, "discover", kind, str(sample), "--json"])
            summary = _audio_summary(report) if kind == "audio" else _visual_summary(report)
            result.append({
                "source_id": source_id, "sha256": digest, "timestamp_ms": row["timestamp_ms"],
                "kind": kind, "origin": row["origin"], "structure": summary,
                "interpretation": "unverified", "promoted_to_memory": False,
            })
    return result


def compare_reviews(evidence: list[dict[str, Any]], paths: list[Path]) -> list[dict[str, Any]]:
    """Compare two private, independently supplied glosses. Never publish their text."""
    known = {row["sha256"] for row in evidence}
    reviewers = set()
    ballots = []
    for path in paths:
        if path.is_symlink() or not path.is_file() or path.stat().st_size > 65536:
            raise ValueError("Provide two regular review files up to 64 KiB each")
        doc = json.loads(path.read_text(encoding="utf-8"))
        if not isinstance(doc, dict) or set(doc) != {"reviewer", "entries"}:
            raise ValueError("A review requires a reviewer code and entries")
        code = doc["reviewer"]
        entries = doc["entries"]
        if (not isinstance(code, str) or not 1 <= len(code.strip()) <= 64
                or code.strip().casefold() in reviewers or not isinstance(entries, list)):
            raise ValueError("Use two distinct reviewer codes and a list of entries")
        reviewers.add(code.strip().casefold())
        ballot = {}
        for entry in entries:
            if not isinstance(entry, dict) or set(entry) != {"sha256", "gloss"}:
                raise ValueError("A review entry needs sha256 and gloss")
            digest = entry["sha256"]
            gloss = entry["gloss"]
            if not isinstance(digest, str) or digest not in known or digest in ballot:
                raise ValueError("Unknown or repeated review digest")
            if gloss is not None and (not isinstance(gloss, str) or not gloss.strip() or len(gloss) > 2048):
                raise ValueError("Use a nonempty gloss or null for abstention")
            ballot[digest] = gloss.strip() if gloss is not None else None
        ballots.append(ballot)
    report = []
    for row in evidence:
        digest = row["sha256"]
        if not all(digest in ballot for ballot in ballots):
            status = "incomplete"
        elif any(ballot[digest] is None for ballot in ballots):
            status = "abstained"
        elif ballots[0][digest] == ballots[1][digest]:
            status = "exact_match"
        else:
            status = "disagreement"
        report.append({"source_id": row["source_id"], "origin": row["origin"], "sha256": digest,
                       "comparison": status, "interpretation": "unverified", "promoted_to_memory": False})
    return report


def model_comparison(binary: str, backend: str) -> dict[str, Any]:
    """Compare the same clause with and without its source entries, never a saved project."""
    records = []
    with tempfile.TemporaryDirectory(prefix="ut-blade-model-") as work:
        root = Path(work)
        for index, (source, clause, gold) in enumerate(LOO_FOLDS):
            text = root / f"{index}.txt"
            text.write_text(clause, encoding="utf-8")
            for label, excluded in (("full", None), ("held_out", source)):
                stem = f"{index}-{label}"
                pack = root / f"{stem}.json"
                output = root / f"{stem}.txt"
                pack.write_text(json.dumps(_blade_pack(excluded)), encoding="utf-8")
                receipt = _run_json([
                    binary, "translate", str(text), "--from", "qab", "--to", "en", "--backend", backend,
                    "--langpack", str(pack), "--db", str(root / f"{stem}.utdb"), "--out", str(output), "--json",
                ])
                candidate = output.read_text(encoding="utf-8-sig").strip()
                audit = _run_json([
                    binary, "langpack", "verify", str(pack), "--src", clause, "--tgt", candidate, "--json",
                ])
                records.append({
                    "source_id": source, "condition": label, "clause": clause, "reference": gold,
                    "pack_sha256": hashlib.sha256(pack.read_bytes()).hexdigest(), "model": receipt["model"],
                    "candidate": candidate, "pack_passed": audit["passed"],
                    "abstention_recommended": audit["abstention_recommended"],
                    "model_abstained": audit["model_abstained"],
                    "translation_supported": audit["passed"] and not audit["abstention_recommended"]
                    and not audit["model_abstained"],
                    "exact_reference": candidate.casefold() == gold.casefold(),
                })
    return {"backend": backend, "comparisons": records}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", required=True, help="Path to translator executable")
    parser.add_argument("--json", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--compare-backend", help="Compare local full and held-out pack translations")
    mode.add_argument("--evidence", type=Path, help="Inspect a private media manifest in isolation")
    parser.add_argument("--reviews", nargs=2, type=Path, metavar=("FIRST", "SECOND"),
                        help="Compare two digest-linked review sheets with --evidence")
    args = parser.parse_args()
    if args.reviews and not args.evidence:
        parser.error("--reviews requires --evidence")
    binary = str(Path(args.translator).resolve(strict=True))
    try:
        if args.evidence:
            out = {"local_evidence": local_evidence(binary, args.evidence)}
            if args.reviews:
                out["review_comparison"] = compare_reviews(out["local_evidence"], args.reviews)
        elif args.compare_backend:
            out = model_comparison(binary, args.compare_backend)
        else:
            out = run_lab(binary)
    except subprocess.CalledProcessError as exc:
        parser.error(f"CLI failed ({exc.returncode}) {exc.stderr or exc.stdout}")
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
    print(json.dumps(out, indent=2 if not args.json else None, sort_keys=True))


if __name__ == "__main__":
    main()
