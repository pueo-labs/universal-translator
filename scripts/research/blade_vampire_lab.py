"""Wave R (#46): $0 multimodal & agentic validation lab for the Blade (1998/2002) Vampire language and Book of Erebus glyphs."""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import tempfile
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


def _run_json(cmd: list[str]) -> dict[str, Any]:
    res = subprocess.run(cmd, check=True, capture_output=True, text=True, encoding="utf-8")
    return json.loads(res.stdout)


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


def run_lab(translator_bin: str) -> dict[str, Any]:
    parent_dir = r"D:\\" if Path(r"D:\\").exists() else None
    with tempfile.TemporaryDirectory(prefix="tmp-ut-blade-", dir=parent_dir) as td:
        tmp = Path(td)

        # 1. Text discovery over attested Blade dialogue corpus
        corpus_txt = tmp / "blade_dialogue.txt"
        corpus_txt.write_text(
            "\n".join(row["vampire"] for row in ATTESTED_LINES) + "\n",
            encoding="utf-8",
        )
        text_report = _run_json([translator_bin, "discover", "text", str(corpus_txt), "--json"])

        # 2. Slavic / Czech phonological cognate probe vs shuffled negative control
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
            [
                translator_bin,
                "decipher",
                "cognates",
                str(blade_words),
                "--known",
                str(slavic_known),
                "--json",
            ]
        )

        # Unrelated synthetic negative control (should abstain / emit 0 high-confidence cognates)
        unrelated_words = tmp / "unrelated_control.txt"
        unrelated_words.write_text(
            "qxzl\nvbmr\nzktp\nwhqj\nnfvx\ndbkp\nplqm\nrstz\nywxc\nkjhg\n",
            encoding="utf-8",
        )
        cognate_neg_control = _run_json(
            [
                translator_bin,
                "decipher",
                "cognates",
                str(unrelated_words),
                "--known",
                str(slavic_known),
                "--json",
            ]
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
        blade_pack = {
            "schema_version": 1,
            "iso_tag": "qab",
            "target_iso_tag": "en",
            "name": "Blade-Vampire-Attested",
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
                    "headword": "krat",
                    "pos": "PRON",
                    "leipzig_gloss": "you",
                    "target_equivalents": ["you"],
                    "source_anchor": {"source_id": "blade-1998-dragonetti-council"},
                },
                {
                    "headword": "proto",
                    "pos": "N",
                    "leipzig_gloss": "nation",
                    "target_equivalents": ["nation", "twelve"],
                    "source_anchor": {"source_id": "blade-1998-dragonetti-council"},
                },
                {
                    "headword": "spuli",
                    "pos": "V",
                    "leipzig_gloss": "break",
                    "target_equivalents": ["break"],
                    "source_anchor": {"source_id": "blade-1998-treaty-scene"},
                },
                {
                    "headword": "litwa",
                    "pos": "N",
                    "leipzig_gloss": "treaty",
                    "target_equivalents": ["treaty"],
                    "source_anchor": {"source_id": "blade-1998-treaty-scene"},
                },
                {
                    "headword": "oranta",
                    "pos": "N",
                    "leipzig_gloss": "politicians",
                    "target_equivalents": ["politicians"],
                    "source_anchor": {"source_id": "blade-1998-treaty-scene"},
                },
                {
                    "headword": "prakaritsa",
                    "pos": "ADJ",
                    "leipzig_gloss": "difficult",
                    "target_equivalents": ["difficult"],
                    "source_anchor": {"source_id": "blade-1998-treaty-scene"},
                },
                {
                    "headword": "kodobranku",
                    "pos": "N",
                    "leipzig_gloss": "blood",
                    "target_equivalents": ["blood"],
                    "source_anchor": {"source_id": "blade-1998-purity-scene"},
                },
            ],
            "parallel_examples": [],
        }
        blade_pack_path.write_text(json.dumps(blade_pack, indent=2), encoding="utf-8")

        draft_attested = _run_json(
            [translator_bin, "langpack", "draft", str(blade_pack_path), "spuli litwa", "--to", "en", "--json"]
        )
        verify_attested = _run_json(
            [
                translator_bin,
                "langpack",
                "verify",
                str(blade_pack_path),
                "--src",
                "spuli litwa",
                "--tgt",
                "break the treaty",
                "--json",
            ]
        )
        verify_unattested = _run_json(
            [
                translator_bin,
                "langpack",
                "verify",
                str(blade_pack_path),
                "--src",
                UNATTESTED_PROP_PROBE,
                "--tgt",
                "fabricated erebus secret cipher",
                "--json",
            ]
        )

        # Offline ephemeral agent harness check (must leave zero disk artifacts in temp subdir)
        agent_dir = tmp / "agent_ephemeral_probe"
        agent_dir.mkdir()
        agent_out = subprocess.run(
            [translator_bin, "agent", "-p", "/help", "--ephemeral", "--backend", "fake", "--json"],
            cwd=str(agent_dir),
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
        )
        agent_files_written = list(agent_dir.iterdir())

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
        }

        # Honest validation invariants:
        # 1) Unrelated negative control must abstain or yield 0 false cognates.
        assert report["cognates"]["unrelated_control_cognates"] == 0, report
        # 2) Attested two-token clause succeeds while unattested Erebus prop probe is rejected & flagged for abstention.
        assert report["langpack_and_abstention"]["verify_attested_passed"] is True, report
        assert report["langpack_and_abstention"]["verify_unattested_passed"] is False, report
        assert report["langpack_and_abstention"]["verify_unattested_abstention_recommended"] is True, report
        # 3) Natural script control exhibits higher cluster diversity than repeating Ogham-style prop sheet.
        assert (
            report["visual_erebus_vs_natural"]["ctrl_unique_clusters"]
            > report["visual_erebus_vs_natural"]["prop_unique_clusters"]
        ), report
        # 4) Agentic ephemeral probe runs cleanly offline and writes zero files to disk.
        assert report["agent_ephemeral"]["exit_zero"] and report["agent_ephemeral"]["files_written"] == 0, report
        return report


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", required=True, help="Path to translator executable")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    out = run_lab(args.translator)
    print(json.dumps(out, indent=2 if not args.json else None, sort_keys=True))


if __name__ == "__main__":
    main()
