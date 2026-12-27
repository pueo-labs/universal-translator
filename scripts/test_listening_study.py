"""Generated fixtures exercise assignment and scoring, with no listener claims."""

import csv
import json
import sys
import tempfile
import unittest
import wave
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import listening_study as study


class ListeningStudy(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.out = Path(root.name) / "room"
        self.takes = {}
        for number, route in enumerate(study.ROUTES):
            path = self.out.parent / f"{route}.wav"
            with wave.open(str(path), "wb") as stream:
                stream.setnchannels(1)
                stream.setsampwidth(2)
                stream.setframerate(16000)
                stream.writeframes(bytes([number, 0]) * 128)
            self.takes[route] = path

    def test_balanced_order_and_missing_scores(self):
        study.prepare(self.out, self.takes, 6)
        key = json.loads((self.out / "private-key.json").read_text())
        orders = {tuple(entry["route"] for entry in clips.values()) for clips in key.values()}
        self.assertEqual(len(orders), 6)
        self.assertEqual(len(study.score(self.out)["missing"]), 108)
        for index, (listener, clips) in enumerate(key.items()):
            folder = self.out / listener
            self.assertEqual({file.name for file in folder.iterdir()}, {*clips, "ratings.csv", "listen.html"})
            with (folder / "ratings.csv").open("w", newline="", encoding="utf-8") as sheet:
                writer = csv.writer(sheet)
                writer.writerow(study.HEADER)
                for name, entry in clips.items():
                    writer.writerow([name, 1 if entry["route"] == "simple" else 3, 4, 2, 5,
                                     1 + index % 5, 0, "読み, pause"])
        report = study.score(self.out)
        self.assertFalse(report["missing"])
        self.assertEqual(report["routes"]["simple"]["meaning"]["median"], 1)
        self.assertEqual(report["routes"]["current"]["discomfort"]["range"], [1, 5])
        self.assertEqual(report["routes"]["preview15"]["repair_seconds"]["n"], 6)
        self.assertEqual(len(report["notes"]), 18)

    def test_player_returns_are_bound_to_listener_and_order(self):
        study.prepare(self.out, self.takes, 2)
        key = json.loads((self.out / "private-key.json").read_text())
        listener, clips = next(iter(key.items()))
        page = (self.out / listener / "listen.html").read_text(encoding="utf-8")
        self.assertNotIn("preview15", page)
        self.assertNotIn("private-key", page)
        self.assertNotIn("__LISTENER_PACKET__", page)
        self.assertIn(listener, page)
        returns = self.out.parent / "responses"
        returns.mkdir()
        rows = []
        for name, entry in clips.items():
            row = dict.fromkeys(study.HEADER, "")
            row["clip"] = name
            if entry["route"] != "preview15":
                row["meaning"] = "2" if entry["route"] == "simple" else "5"
                row["discomfort"] = "4" if entry["route"] == "simple" else "1"
            rows.append(row)
        packet = {**study._packet(listener, clips), "rows": rows}
        path = returns / "response.json"
        path.write_text(json.dumps(packet))
        result = study.score(self.out, returns)
        self.assertEqual(result["received"], 1)
        paired = result["current_minus_baseline"]
        self.assertEqual(paired["simple"]["meaning"]["median"], 3)
        self.assertEqual(paired["simple"]["discomfort"]["lower"], 1)
        self.assertEqual(paired["preview15"]["meaning"], {"n": 0})
        for change in [{"packet": "bad"}, {"listener": "a"*12}, {"rows": rows[:1]},
                       {"rows": [rows[0]] * 3}, {"rows": [None] * 3}]:
            path.write_text(json.dumps({**packet, **change}))
            with self.assertRaises(ValueError):
                study.score(self.out, returns)
        path.write_text(json.dumps(packet))
        duplicate = returns / "copy.json"
        duplicate.write_text(json.dumps(packet))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            study.score(self.out, returns)
        duplicate.unlink()
        sheet = self.out / listener / "ratings.csv"
        sheet.write_text(sheet.read_text().replace("1.wav,", "1.wav,2"))
        with self.assertRaisesRegex(ValueError, "both"):
            study.score(self.out, returns)

    def test_refuses_duplicates_bad_ratings_changes_and_collisions(self):
        with self.assertRaises(ValueError):
            study.prepare(self.out, dict.fromkeys(study.ROUTES, self.takes["simple"]), 1)
        study.prepare(self.out, self.takes, 1)
        with self.assertRaises(FileExistsError):
            study.prepare(self.out, self.takes, 1)
        sheet = next(self.out.glob("*/ratings.csv"))
        original = sheet.read_text()
        for invalid in (original.replace("2.wav", "1.wav"), original.replace("1.wav,", "1.wav,6")):
            sheet.write_text(invalid)
            with self.assertRaises(ValueError):
                study.score(self.out)
        sheet.write_text(original)
        sheet.with_name("1.wav").write_bytes(b"changed")
        with self.assertRaises(ValueError):
            study.score(self.out)


if __name__ == "__main__":
    unittest.main()
