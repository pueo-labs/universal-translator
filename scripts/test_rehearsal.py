"""No voice packs, microphone, sound device or network needed."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import wave

spec = importlib.util.spec_from_file_location("voice", Path(__file__).with_name("local_voice.py"))
voice = importlib.util.module_from_spec(spec)
spec.loader.exec_module(voice)


class Rehearsal(unittest.TestCase):
    def test_reading_and_pause(self):
        self.assertEqual(
            voice.parse_script("A: {十分|じゅっぷん}です。\n\n[750] B：え？\nあ。", 90),
            [(0, "A", "十分です。", "じゅっぷんです。"), (750, "B", "え？", "え？"),
             (90, "", "あ。", "あ。")],
        )
        for raw in ["", "[wait] line", "[5001] no", "{x|}", "A: ", "a --> b",
                    "b" * 501, "line\n" * 121]:
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                voice.parse_script(raw, 0)
        with self.assertRaises(ValueError):
            voice.parse_script("a", -1)

    @unittest.skipUnless(importlib.util.find_spec("numpy"), "Optional audio environment")
    def test_frames_and_bundle(self):
        import numpy as np

        class Fixture:
            def say(self, line, lang):
                self.calls.append((line, lang))
                return np.full(1600, 0.25, dtype=np.float32)

        engine = Fixture()
        engine.calls = []
        script = "A: {甲|こう}\n[600] B: <乙>"
        audio, cues = voice.rehearse(engine, script, "ja", 0)
        self.assertEqual(engine.calls, [("こう", "ja"), ("<乙>", "ja")])
        self.assertEqual(len(audio), 12800)
        self.assertFalse(audio[1600:11200].any())
        partner = voice.practice_part(audio, cues, "A")
        self.assertFalse(partner[:11200].any())
        np.testing.assert_array_equal(partner[11200:], audio[11200:])
        self.assertTrue(audio[:1600].any())
        with self.assertRaises(ValueError):
            voice.practice_part(audio, cues[:1], "B")
        with tempfile.TemporaryDirectory() as root:
            folder = Path(root) / "show"
            voice.bundle(folder, script, "ja", audio, cues)
            with self.assertRaises(FileExistsError):
                voice.bundle(folder, script, "ja", audio, cues)
            with wave.open(str(folder / "rehearsal.wav")) as f:
                self.assertEqual(f.getnframes(), 12800)
            data = json.loads((folder / "cues.json").read_text(encoding="utf8"))
            self.assertEqual(data["cues"][1]["start_frame"], 11200)
            self.assertIn("Mei", data["voice"])
            vtt = (folder / "captions.vtt").read_text(encoding="utf8")
            self.assertIn("A: 甲", vtt)
            self.assertIn("00:00:00.700 --> 00:00:00.800", vtt)
            self.assertIn("B: &lt;乙&gt;", vtt)
            old = voice.previous_take(folder, "ja")
            engine.calls.clear()
            new, _ = voice.rehearse(engine, script.replace("[600]", "[250]").replace("<乙>", "新"), "ja", 0, old)
            self.assertEqual(engine.calls, [("新", "ja")])
            self.assertEqual(len(new), 7200)
            with self.assertRaises(ValueError):
                voice.previous_take(folder, "en")
            for field, bad in [("reading", "wrong"), ("pause_ms", -1), ("end_frame", 100.5),
                               ("role", "B"), ("text", "other")]:
                changed = dict(data, cues=[dict(data["cues"][0], **{field: bad}), data["cues"][1]])
                (folder / "cues.json").write_text(json.dumps(changed), encoding="utf8")
                with self.subTest(field=field), self.assertRaises(ValueError):
                    voice.previous_take(folder, "ja")
            data["cues"][0]["pcm_sha256"] = "stale"
            (folder / "cues.json").write_text(json.dumps(data), encoding="utf8")
            with self.assertRaises(ValueError):
                voice.previous_take(folder, "ja")


if __name__ == "__main__":
    unittest.main()
