"""No voice packs, microphone, sound device or network needed."""
import hashlib
import importlib.metadata
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import types
import unittest
from unittest import mock
import wave

SCRIPT = Path(__file__).with_name("local_voice.py")
spec = importlib.util.spec_from_file_location("voice", SCRIPT)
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

    def test_cli_check_script_and_missing_folder(self):
        proc = subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPT), "--check-script"],
            input="A: {10分|じゅっぷん}です。\n[600] B: え？".encode("utf8"),
            capture_output=True,
            check=True,
        )
        data = json.loads(proc.stdout.decode("utf8"))
        self.assertEqual(data, {"beats": 2, "roles": {"A": 1, "B": 1, "unassigned": 0}, "pause_ms": 600})
        bad = subprocess.run(
            [sys.executable, "-I", "-B", str(SCRIPT), "--check-script"],
            input=b"[9999] invalid",
            capture_output=True,
        )
        self.assertNotEqual(bad.returncode, 0)
        with tempfile.TemporaryDirectory() as root:
            with self.assertRaises(ValueError):
                voice.previous_take(Path(root) / "missing", "ja")

    def test_pure_stdlib_diff_bundles_without_numpy(self):
        with tempfile.TemporaryDirectory() as root:
            dir_a = Path(root) / "take_a"
            dir_b = Path(root) / "take_b"
            dir_a.mkdir()
            dir_b.mkdir()
            cues_a = {
                "version": 1,
                "gap_ms": 180,
                "language": "ja",
                "sample_rate": voice.RATE,
                "frames": 12800,
                "cues": [
                    {"role": "A", "text": "甲", "reading": "こう", "pause_ms": 0,
                     "pcm_sha256": "aaa", "start_frame": 0, "end_frame": 1600},
                    {"role": "B", "text": "乙", "reading": "おつ", "pause_ms": 600,
                     "pcm_sha256": "bbb", "start_frame": 11200, "end_frame": 12800},
                ],
            }
            cues_b = {
                "version": 1,
                "gap_ms": 180,
                "language": "ja",
                "sample_rate": voice.RATE,
                "frames": 11200,
                "cues": [
                    {"role": "A", "text": "甲", "reading": "こう", "pause_ms": 200,
                     "pcm_sha256": "aaa", "start_frame": 3200, "end_frame": 4800},
                    {"role": "B", "text": "丙", "reading": "へい", "pause_ms": 180,
                     "pcm_sha256": "ccc", "start_frame": 7680, "end_frame": 11200},
                ],
            }
            (dir_a / "cues.json").write_text(json.dumps(cues_a), encoding="utf8")
            (dir_b / "cues.json").write_text(json.dumps(cues_b), encoding="utf8")
            proc = subprocess.run(
                [sys.executable, "-I", "-B", str(SCRIPT), "--diff", str(dir_a), str(dir_b)],
                capture_output=True,
                check=True,
            )
            diff = json.loads(proc.stdout.decode("utf8"))
            self.assertEqual(diff["exact_pcm_reused"], 1)
            self.assertEqual(diff["changed_or_new_pcm"], 1)
            self.assertEqual(diff["retimed_beats"], 1)
            self.assertEqual(diff["reworded_beats"], 1)
            self.assertEqual(diff["delta_ms"], -100)
            with self.assertRaises(ValueError):
                voice.diff_bundles(dir_a, Path(root) / "missing")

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

        class BadEngine:
            def __init__(self, bad):
                self.bad = bad
            def say(self, line, lang):
                return self.bad

        for bad in [np.array([], dtype=np.float32), np.array([np.nan, 0.1], dtype=np.float32)]:
            with self.assertRaises(ValueError):
                voice.rehearse(BadEngine(bad), "A: はい", "ja", 0)

        # Boundary PCM round-trip stability across -1, 0, +1.
        boundary = np.array([-1.0, 0.0, 1.0], dtype=np.float32)
        boundary_audio, boundary_cues = voice.rehearse(BadEngine(boundary), "A: テスト", "ja", 0)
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

            # Partial bundle write failure must not leave a half-written folder behind.
            broken = Path(root) / "broken"
            with self.assertRaises(ValueError):
                voice.bundle(broken, "A: テスト", "ja", np.array([np.nan], dtype=np.float32), boundary_cues)
            self.assertFalse(broken.exists())
            edge = Path(root) / "edge"
            voice.bundle(edge, "A: テスト", "ja", boundary_audio, boundary_cues)
            self.assertEqual(len(voice.previous_take(edge, "ja")), 1)

    def test_compare_takes_cli_json_pure_stdlib(self):
        script_text = (
            "A: {10分|じゅっぷん}ごとに手を振るんだよ。\n"
            "[400] B: スイッチ買えよ。\n"
            "A: じゃあ、この人は？\n"
            "B: スイッチ押す係。\n"
        )
        with tempfile.TemporaryDirectory() as root:
            root_path = Path(root)
            script_path = root_path / "dialogue.txt"
            script_path.write_text(script_text, encoding="utf8")
            before_sha = hashlib.sha256(script_path.read_bytes()).hexdigest()

            proc = subprocess.run(
                [
                    sys.executable,
                    "-I",
                    "-B",
                    str(SCRIPT),
                    "--compare-takes",
                    str(script_path),
                    "--lang",
                    "ja",
                    "--take-a-speed",
                    "0.9",
                    "--take-b-speed",
                    "1.15",
                    "--take-a-gap",
                    "120",
                    "--take-b-gap",
                    "420",
                ],
                capture_output=True,
                check=True,
            )
            after_sha = hashlib.sha256(script_path.read_bytes()).hexdigest()
            self.assertEqual(before_sha, after_sha)

            report = json.loads(proc.stdout.decode("utf8"))
            self.assertEqual(report["schema_version"], 1)
            self.assertEqual(report["language"], "ja")
            self.assertEqual(report["timing_source"], "estimated")
            self.assertEqual(report["beat_count"], 4)
            take_a = report["take_a"]
            take_b = report["take_b"]
            self.assertLess(take_b["speech_duration_ms"], take_a["speech_duration_ms"])
            self.assertGreater(take_b["pause_duration_ms"], take_a["pause_duration_ms"])
            self.assertGreater(take_b["pause_ratio"], take_a["pause_ratio"])
            self.assertEqual(
                take_a["total_duration_ms"],
                take_a["speech_duration_ms"] + take_a["pause_duration_ms"],
            )
            self.assertEqual(
                take_b["total_duration_ms"],
                take_b["speech_duration_ms"] + take_b["pause_duration_ms"],
            )
            self.assertEqual(len(report["per_beat_deltas"]), 4)
            self.assertEqual(report["per_beat_deltas"][0]["pause_delta_ms"], 0)
            self.assertEqual(report["per_beat_deltas"][1]["pause_delta_ms"], 0)
            self.assertEqual(report["per_beat_deltas"][2]["pause_delta_ms"], 300)
            self.assertEqual(report["per_beat_deltas"][3]["pause_delta_ms"], 300)
            profiles_a = {p["role"]: p for p in take_a["voice_profiles"]}
            self.assertEqual(profiles_a["A"]["half_tone"], 0.0)
            self.assertEqual(profiles_a["B"]["half_tone"], -3.0)
            self.assertGreater(profiles_a["B"]["speed"], profiles_a["A"]["speed"])

            # Also supports .utset snapshots cleanly without playback devices.
            utset_path = root_path / "show.utset"
            utset_path.write_text(
                json.dumps({"version": 1, "format": 2, "script": script_text}),
                encoding="utf8",
            )
            utset_proc = subprocess.run(
                [sys.executable, "-I", "-B", str(SCRIPT), "--compare-takes", str(utset_path), "--lang", "ja"],
                capture_output=True,
                check=True,
            )
            self.assertEqual(json.loads(utset_proc.stdout.decode("utf8"))["beat_count"], 4)

            bad_speed = subprocess.run(
                [
                    sys.executable,
                    "-I",
                    "-B",
                    str(SCRIPT),
                    "--compare-takes",
                    str(script_path),
                    "--lang",
                    "ja",
                    "--take-a-speed",
                    "4.5",
                ],
                capture_output=True,
            )
            self.assertNotEqual(bad_speed.returncode, 0)

    def test_missing_pyopenjtalk_safety_preserves_script_and_leaves_no_partial_bundle(self):
        with tempfile.TemporaryDirectory() as root:
            root_path = Path(root)
            models_dir = root_path / "models"
            models_dir.mkdir()
            bundle_dir = root_path / "ja-bundle"
            script_path = root_path / "script.txt"
            script_text = "A: {10分|じゅっぷん}です。\n[300] B: え？"
            script_path.write_text(script_text, encoding="utf8")
            script_sha = hashlib.sha256(script_path.read_bytes()).hexdigest()

            with (
                mock.patch.dict(sys.modules, {"numpy": None}),
                mock.patch(
                    "importlib.metadata.version",
                    side_effect=importlib.metadata.PackageNotFoundError("pyopenjtalk-plus"),
                ),
            ):
                with self.assertRaises(ValueError) as ctx:
                    voice.japanese("テスト")
                self.assertIn("pyopenjtalk-plus", str(ctx.exception))
                with self.assertRaises(ValueError) as rehearse_ctx:
                    voice.rehearse(voice.Speech(models_dir), "A: テスト", "ja", 180)
                self.assertIn("pyopenjtalk-plus", str(rehearse_ctx.exception))

            if importlib.util.find_spec("pyopenjtalk") is None:
                proc = subprocess.run(
                    [
                        sys.executable,
                        "-I",
                        "-B",
                        str(SCRIPT),
                        "--models",
                        str(models_dir),
                        "--lang",
                        "ja",
                        "--bundle",
                        str(bundle_dir),
                    ],
                    input=script_path.read_bytes(),
                    capture_output=True,
                )
                self.assertNotEqual(proc.returncode, 0)
                stderr = proc.stderr.decode("utf8", errors="replace")
                self.assertIn("pyopenjtalk-plus", stderr)
                self.assertFalse(bundle_dir.exists())
                self.assertEqual(
                    hashlib.sha256(script_path.read_bytes()).hexdigest(),
                    script_sha,
                )

    @unittest.skipUnless(importlib.util.find_spec("numpy"), "Optional audio environment")
    def test_japanese_two_voice_profiles_kwargs_and_cache_isolation(self):
        import numpy as np

        tts_calls = []
        hts_calls = []

        def fake_tts(text, **kwargs):
            tts_calls.append((text, dict(kwargs)))
            speed = float(kwargs.get("speed", 1.0))
            half_tone = float(kwargs.get("half_tone", 0.0))
            n = max(4800, round(9600 / speed))
            t = np.arange(n, dtype=np.float64) / 48000.0
            freq = 220.0 * (2.0 ** (half_tone / 12.0))
            return np.sin(2.0 * np.pi * freq * t) * 16000.0, 48000

        class FakeHTSEngine:
            def __init__(self, voice_bytes):
                self.voice_bytes = voice_bytes
                self.speed = 1.0
                self.half_tone = 0.0

            def get_sampling_frequency(self):
                return 48000

            def set_speed(self, speed=1.0):
                self.speed = speed

            def add_half_tone(self, half_tone=0.0):
                self.half_tone = half_tone

            def synthesize(self, labels):
                hts_calls.append((self.voice_bytes, self.speed, self.half_tone, list(labels)))
                n = max(4800, round(9600 / self.speed))
                t = np.arange(n, dtype=np.float64) / 48000.0
                return np.cos(2.0 * np.pi * 180.0 * t) * 12000.0

        fake_jt = types.ModuleType("pyopenjtalk")
        fake_jt.tts = fake_tts
        fake_jt.HTSEngine = FakeHTSEngine
        fake_jt.extract_fullcontext = lambda txt: [f"lbl:{txt}"]

        with (
            mock.patch.dict(sys.modules, {"pyopenjtalk": fake_jt}),
            mock.patch("importlib.metadata.version", return_value="0.4.1.post11"),
            tempfile.TemporaryDirectory() as root,
        ):
            root_path = Path(root)
            models_dir = root_path / "models"
            models_dir.mkdir()
            engine = voice.Speech(models_dir)

            # Same Japanese reading spoken by Role A vs Role B produces distinct kwargs and PCM.
            same_word_dialogue = "A: はい\n[250] B: はい\n[200] A: ありがとう"
            audio, cues = voice.rehearse(engine, same_word_dialogue, "ja", 180)
            self.assertEqual(len(cues), 3)
            self.assertEqual(tts_calls[0], ("はい", {}))
            self.assertEqual(tts_calls[1], ("はい", {"speed": 1.06, "half_tone": -3.0}))
            self.assertEqual(tts_calls[2], ("ありがとう", {}))
            self.assertNotEqual(cues[0]["pcm_sha256"], cues[1]["pcm_sha256"])
            self.assertEqual(cues[0]["voice_profile"]["half_tone"], 0.0)
            self.assertEqual(cues[1]["voice_profile"]["half_tone"], -3.0)
            self.assertEqual(cues[1]["voice_profile"]["speed"], 1.06)

            bundle_dir = root_path / "ja-show"
            voice.bundle(bundle_dir, same_word_dialogue, "ja", audio, cues, 180)
            manifest = json.loads((bundle_dir / "cues.json").read_text(encoding="utf8"))
            self.assertEqual(manifest["version"], 1)
            self.assertIn("Mei", manifest["voice"])
            self.assertEqual(manifest["cues"][1]["voice_profile"]["half_tone"], -3.0)

            # Cache key isolation: (role, reading) reuses ("A", "はい") and ("B", "はい") distinctly.
            expected_same = {r: engine.profile_for("ja", role=r) for r in ("A", "B", "")}
            bank = voice.previous_take(bundle_dir, "ja", expected_profiles=expected_same)
            self.assertEqual(sorted(bank.keys()), [("A", "ありがとう"), ("A", "はい"), ("B", "はい")])
            tts_calls.clear()
            reused_script = "A: はい\n[250] B: はい\n[200] A: おしまい"
            _, new_cues = voice.rehearse(engine, reused_script, "ja", 180, bank)
            self.assertEqual(tts_calls, [("おしまい", {})])
            self.assertEqual(new_cues[0]["pcm_sha256"], cues[0]["pcm_sha256"])
            self.assertEqual(new_cues[1]["pcm_sha256"], cues[1]["pcm_sha256"])

            # Changing Role B semitones invalidates Role B reuse while keeping Role A cached.
            shifted_engine = voice.Speech(models_dir, role_b_semitones=-5.0)
            expected_shifted = {r: shifted_engine.profile_for("ja", role=r) for r in ("A", "B", "")}
            shifted_bank = voice.previous_take(bundle_dir, "ja", expected_profiles=expected_shifted)
            self.assertIn(("A", "はい"), shifted_bank)
            self.assertNotIn(("B", "はい"), shifted_bank)

            # compare_takes with synthesized Speech engine compares speeds/gaps cleanly.
            cmp_report = voice.compare_takes(
                same_word_dialogue,
                "ja",
                engine=engine,
                take_a_speed=0.9,
                take_b_speed=1.2,
                take_a_gap=100,
                take_b_gap=350,
            )
            self.assertEqual(cmp_report["timing_source"], "synthesized")
            self.assertEqual(cmp_report["beat_count"], 3)
            self.assertLess(
                cmp_report["take_b"]["speech_duration_ms"],
                cmp_report["take_a"]["speech_duration_ms"],
            )
            self.assertEqual(len(cmp_report["per_beat_deltas"]), 3)

            # Custom .htsvoice override path invokes HTSEngine and rejects invalid extensions.
            custom_voice = root_path / "takumi.htsvoice"
            custom_voice.write_bytes(b"HTS_VOICE_FIXTURE")
            bad_voice = root_path / "takumi.txt"
            bad_voice.write_text("not a voice", encoding="utf8")
            with self.assertRaises(ValueError):
                voice.Speech(models_dir, ja_voice_b=bad_voice)

            custom_engine = voice.Speech(models_dir, ja_voice_b=custom_voice)
            _, custom_cues = voice.rehearse(custom_engine, "A: はい\n[200] B: はい", "ja", 180)
            self.assertEqual(custom_cues[1]["voice_profile"]["voice"], "takumi.htsvoice")
            self.assertEqual(len(hts_calls), 1)
            self.assertEqual(hts_calls[0][1], 1.06)
            self.assertEqual(hts_calls[0][2], -3.0)


if __name__ == "__main__":
    unittest.main()
