"""Local Parakeet, Silero, Piper and Japanese rehearsal. Only --record, --play and --play-cue use an audio device."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import wave

RATE = 16000
VAD = "silero-vad-v6.3.onnx"
VAD_SHA = "f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31"
PCM_LIMIT = 30 * 60 * RATE * 4
VOICES = {"en": "en_US-lessac-medium", "de": "de_DE-thorsten-medium", "fr": "fr_FR-siwis-medium"}
ASR = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"


def read_wav(path):
    import numpy as np
    with wave.open(str(path), "rb") as stream:
        frames = stream.getnframes()
        if (stream.getnchannels(), stream.getsampwidth(), stream.getframerate()) != (1, 2, RATE):
            raise ValueError("Use a mono PCM16 WAV at 16 kHz.")
        if not 0 < frames <= 30 * RATE:
            raise ValueError("Choose a clip up to 30 seconds.")
        data = stream.readframes(frames)
        if len(data) != frames * 2:
            raise ValueError("Incomplete WAV.")
    return np.frombuffer(data, dtype="<i2").astype(np.float32) / 32768


def save(path, samples):
    import numpy as np
    if not len(samples) or not np.isfinite(samples).all():
        raise ValueError("Invalid audio.")
    audio = (np.clip(samples, -1, 1) * 32767).round().astype("<i2")
    with Path(path).open("xb") as f, wave.open(f, "wb") as out:
        out.setparams((1, 2, RATE, 0, "NONE", ""))
        out.writeframes(audio.tobytes())


def refine_intervals(coarse, fine):
    """Keep short captions intact. For longer ones, prefer wider pauses over nearby shorter ones."""
    gaps = [(a[1], b[0]) for a, b in zip(fine, fine[1:]) if a[1] < b[0]]
    result = []
    cursor = 0
    minimum = RATE * 4 // 5
    for start, end in coarse:
        pieces = [(start, end)]
        if end - start > 6 * RATE:
            candidates = []
            while cursor < len(gaps) and gaps[cursor][0] < end:
                left, right = gaps[cursor]
                cursor += 1
                if left - start >= minimum and end - right >= minimum:
                    candidates.append((left, right))
            # The coarse detector caps intervals at 20 seconds. Each cut must
            # leave at least 800 ms on both sides, bounding the search here.
            for left, right in sorted(candidates, key=lambda gap: gap[1] - gap[0], reverse=True):
                for i, (a, b) in enumerate(pieces):
                    if left - a >= minimum and b - right >= minimum:
                        pieces[i:i+1] = [(a, left), (right, b)]
                        break
        result.extend(pieces)
    if len(result) > 8192:
        raise ValueError("Too many speech intervals")
    return result


def japanese(text):
    import numpy as np
    from importlib.metadata import version, PackageNotFoundError
    try:
        version("pyopenjtalk-plus")
    except PackageNotFoundError as error:
        raise ValueError("Install pyopenjtalk-plus in the voice environment.") from error
    import pyopenjtalk
    samples, rate = pyopenjtalk.tts(text)
    if rate != 48000 or not np.isfinite(samples).all() or not np.any(samples):
        raise ValueError("Invalid Japanese audio.")
    # Low-pass before converting the bundled 48 kHz voice to the helper's 16 kHz.
    taps = np.arange(-48, 49)
    kernel = np.sinc(0.30 * taps) * np.hamming(len(taps))
    samples = np.convolve(samples, kernel / kernel.sum(), mode="same")[::3]
    return (samples / max(32768, np.max(np.abs(samples)))).astype(np.float32)


def parse_script(text, gap):
    """One spoken line per beat. Cues and pronunciation overrides are explicit."""
    import re
    if not 0 <= gap <= 5000:
        raise ValueError("Choose a pause from 0 to 5000 ms.")
    beats = []
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        pause = gap if beats else 0
        cue = re.match(r"^\[([0-9]{1,4})\]\s*", line)
        if cue:
            pause = int(cue[1])
            line = line[cue.end():]
        role = re.match(r"^([AB])[:：]\s*", line)
        if role:
            line = line[role.end():]
        pattern = r"\{([^{}|]+)\|([^{}|]+)\}"
        spoken = re.sub(pattern, r"\2", line)
        display = re.sub(pattern, r"\1", line)
        if (pause > 5000 or len(beats) >= 120 or len(line) > 500
                or not spoken.strip() or not display.strip()
                or any(c in spoken + display for c in "[]{}")
                or "-->" in display):
            raise ValueError("Check script line, [pause] and {text|reading}.")
        beats.append((pause, role[1] if role else "", display, spoken))
    if not beats:
        raise ValueError("Choose a script with spoken lines.")
    return beats


def _read_bundle_cues(folder):
    """Read and validate a saved rehearsal folder's cues.json without numpy."""
    if folder.is_symlink() or not folder.is_dir():
        raise ValueError("Choose a real local rehearsal folder.")
    cues_path = folder / "cues.json"
    if cues_path.is_symlink() or not cues_path.is_file():
        raise ValueError("A rehearsal folder must contain a regular cues.json file.")
    with cues_path.open("rb") as stream:
        raw = stream.read(4 * 1024 * 1024 + 1)
    if len(raw) > 4 * 1024 * 1024:
        raise ValueError("Oversized cue sheet.")
    data = json.loads(raw)
    if (not isinstance(data, dict) or data.get("version") != 1 or data.get("sample_rate") != RATE
            or type(data.get("frames")) is not int or not isinstance(data.get("cues"), list)):
        raise ValueError("Invalid rehearsal cues.json.")
    for cue in data["cues"]:
        if (not isinstance(cue, dict) or type(cue.get("start_frame")) is not int
                or type(cue.get("end_frame")) is not int or type(cue.get("pause_ms")) is not int
                or cue["start_frame"] > cue["end_frame"]):
            raise ValueError("Invalid cue timing in cues.json.")
    return data


def diff_bundles(before_dir, after_dir):
    """Compare two saved rehearsal folders pure-stdlib without loading numpy or audio models."""
    before = _read_bundle_cues(Path(before_dir))
    after = _read_bundle_cues(Path(after_dir))
    before_cues = before["cues"]
    after_cues = after["cues"]

    pcm_pool = {}
    for cue in before_cues:
        key = (cue.get("role", ""), cue.get("reading", ""), cue.get("pcm_sha256", ""))
        pcm_pool[key] = pcm_pool.get(key, 0) + 1

    exact_pcm_reused = 0
    for cue in after_cues:
        key = (cue.get("role", ""), cue.get("reading", ""), cue.get("pcm_sha256", ""))
        if pcm_pool.get(key, 0) > 0:
            pcm_pool[key] -= 1
            exact_pcm_reused += 1

    unchanged = retimed = reworded = added = removed = 0
    changes = []
    for idx in range(max(len(before_cues), len(after_cues))):
        b = before_cues[idx] if idx < len(before_cues) else None
        a = after_cues[idx] if idx < len(after_cues) else None
        if b is not None and a is not None:
            same_words = (b.get("role"), b.get("text"), b.get("reading")) == (
                a.get("role"), a.get("text"), a.get("reading")
            )
            b_dur = (b["end_frame"] - b["start_frame"]) * 1000 // RATE
            a_dur = (a["end_frame"] - a["start_frame"]) * 1000 // RATE
            if same_words and b["pause_ms"] == a["pause_ms"] and b.get("pcm_sha256") == a.get("pcm_sha256"):
                unchanged += 1
                kind = "unchanged"
            elif same_words and b.get("pcm_sha256") == a.get("pcm_sha256"):
                retimed += 1
                kind = "retimed"
            else:
                reworded += 1
                kind = "reworded"
            if kind != "unchanged":
                changes.append({
                    "beat": idx + 1,
                    "kind": kind,
                    "before_text": b.get("text", ""),
                    "after_text": a.get("text", ""),
                    "pause_delta_ms": a["pause_ms"] - b["pause_ms"],
                    "audio_delta_ms": a_dur - b_dur,
                })
        elif a is not None:
            added += 1
            a_dur = (a["end_frame"] - a["start_frame"]) * 1000 // RATE
            changes.append({
                "beat": idx + 1,
                "kind": "added",
                "before_text": None,
                "after_text": a.get("text", ""),
                "pause_delta_ms": a["pause_ms"],
                "audio_delta_ms": a_dur,
            })
        else:
            removed += 1
            b_dur = (b["end_frame"] - b["start_frame"]) * 1000 // RATE
            changes.append({
                "beat": idx + 1,
                "kind": "removed",
                "before_text": b.get("text", ""),
                "after_text": None,
                "pause_delta_ms": -b["pause_ms"],
                "audio_delta_ms": -b_dur,
            })

    before_ms = before["frames"] * 1000 // RATE
    after_ms = after["frames"] * 1000 // RATE
    return {
        "schema_version": 1,
        "before_beats": len(before_cues),
        "after_beats": len(after_cues),
        "before_duration_ms": before_ms,
        "after_duration_ms": after_ms,
        "delta_ms": after_ms - before_ms,
        "exact_pcm_reused": exact_pcm_reused,
        "changed_or_new_pcm": len(after_cues) - exact_pcm_reused,
        "unchanged_beats": unchanged,
        "retimed_beats": retimed,
        "reworded_beats": reworded,
        "added_beats": added,
        "removed_beats": removed,
        "changes": changes,
    }


def previous_take(folder, lang):
    """Only use explicitly selected, bounded local audio with matching cues."""
    if folder.is_symlink() or not folder.is_dir():
        raise ValueError("Choose a real local rehearsal folder.")
    for name in ("cues.json", "script.txt", "rehearsal.wav"):
        entry = folder / name
        if entry.is_symlink() or not entry.is_file():
            raise ValueError("A rehearsal requires three regular local files.")
    with (folder / "script.txt").open("rb") as stream:
        script = stream.read(64001)
    if len(script) > 64000:
        raise ValueError("Oversized script.")
    with (folder / "cues.json").open("rb") as stream:
        raw = stream.read(512001)
    if len(raw) > 512000:
        raise ValueError("Oversized cue sheet.")
    data = json.loads(raw)
    if (not isinstance(data, dict) or data.get("version") != 1 or data.get("language") != lang
            or data.get("sample_rate") != RATE or not isinstance(data.get("cues"), list)
            or not 1 <= len(data["cues"]) <= 120 or type(data.get("frames")) is not int):
        raise ValueError("Incompatible take.")
    gap = data.get("gap_ms", 180)
    if type(gap) is not int:
        raise ValueError("Invalid rehearsal gap.")
    beats = parse_script(script.decode("utf-8-sig"), gap)
    if len(beats) != len(data["cues"]):
        raise ValueError("Cue count does not match the saved script.")
    bank = {}
    with wave.open(str(folder / "rehearsal.wav")) as wav:
        if (wav.getframerate() != RATE or wav.getnchannels() != 1 or wav.getsampwidth() != 2
                or not 0 < wav.getnframes() <= 600 * RATE or wav.getnframes() != data["frames"]):
            raise ValueError("Invalid rehearsal audio.")
        end = 0
        for cue, beat in zip(data["cues"], beats, strict=True):
            if not isinstance(cue, dict):
                raise ValueError("Invalid cue.")
            start, stop = cue.get("start_frame"), cue.get("end_frame")
            pause = cue.get("pause_ms")
            if (type(pause) is not int or not 0 <= pause <= 5000
                    or (cue.get("role"), cue.get("text"), cue.get("reading")) != beat[1:]
                    or ("gap_ms" in data and pause != beat[0])):
                raise ValueError("Cue does not match the saved script.")
            if (type(start) is not int or type(stop) is not int
                    or start != end + pause * (RATE // 1000) or not start < stop <= wav.getnframes()):
                raise ValueError("Invalid cue boundaries.")
            if any(wav.readframes(start - end)):
                raise ValueError("Rehearsal pause is not silent.")
            pcm = wav.readframes(stop - start)
            if len(pcm) != (stop - start) * 2 or hashlib.sha256(pcm).hexdigest() != cue.get("pcm_sha256"):
                raise ValueError("Rehearsal audio changed.")
            import numpy as np
            key = (cue["role"], cue["reading"])
            bank.setdefault(key, []).append(np.frombuffer(pcm, dtype="<i2").astype(np.float32) / 32767)
            end = stop
        if end != data["frames"]:
            raise ValueError("Unaccounted audio after the last cue.")
    return bank


def rehearse(engine, text, lang, gap, previous=None):
    import numpy as np
    cues, chunks = [], []
    frames = 0
    for pause, role, display, spoken in parse_script(text, gap):
        takes = previous.get((role, spoken)) if previous else None
        audio = takes.pop(0) if takes else engine.say(spoken, lang)
        if not len(audio) or not np.isfinite(audio).all():
            raise ValueError("Invalid audio.")
        silence = pause * (RATE // 1000)
        start = frames + silence
        frames = start + len(audio)
        if frames > RATE * 600:
            raise ValueError("Choose a script under ten minutes.")
        chunks.extend([np.zeros(silence, dtype=np.float32), audio])
        pcm = (np.clip(audio, -1, 1) * 32767).round().astype("<i2")
        cues.append(dict(role=role, text=display, reading=spoken, pause_ms=pause,
                         pcm_sha256=hashlib.sha256(pcm.tobytes()).hexdigest(),
                         start_frame=start, end_frame=frames))
    return np.concatenate(chunks), cues


def practice_part(audio, cues, role):
    """Leave space for the performer, preserving the timing of the partner."""
    if role not in ("A", "B") or not {"A", "B"} <= {cue["role"] for cue in cues}:
        raise ValueError("Practice needs lines marked A: and B: in the script.")
    take = audio.copy()
    for cue in cues:
        if cue["role"] == role:
            take[cue["start_frame"]:cue["end_frame"]] = 0
    return take


def bundle(folder, text, lang, audio, cues, gap=180):
    import html

    def stamp(frame):
        seconds, ms = divmod(frame * 1000 // RATE, 1000)
        return f"00:{seconds // 60:02d}:{seconds % 60:02d}.{ms:03d}"

    captions = ["WEBVTT", ""]
    for cue in cues:
        label = cue["role"] + ": " if cue["role"] else ""
        captions.extend([f'{stamp(cue["start_frame"])} --> {stamp(cue["end_frame"])}',
                         label + html.escape(cue["text"]), ""])
    manifest = dict(version=1, gap_ms=gap, language=lang, sample_rate=RATE, frames=len(audio), cues=cues)
    if lang == "ja":
        manifest["voice"] = ("HTS Voice Mei, MMDAgent Project Team, copyright 2009-2013 Nagoya "
                             "Institute of Technology, Department of Computer Science. "
                             "https://creativecommons.org/licenses/by/3.0/ "
                             "Resampled and assembled with pauses.")
    else:
        manifest["voice"] = VOICES[lang]
    folder.mkdir()
    try:
        save(folder / "rehearsal.wav", audio)
        for name, data in [("script.txt", text), ("captions.vtt", "\n".join(captions)),
                           ("cues.json", json.dumps(manifest, ensure_ascii=False, indent=2))]:
            with (folder / name).open("x", encoding="utf8") as f:
                f.write(data)
    except Exception:
        shutil.rmtree(folder, ignore_errors=True)
        raise
    print(json.dumps({"beats": len(cues), "seconds": len(audio) / RATE}))


class Speech:
    def __init__(self, root):
        self.root = Path(root)
        self.tts = {}
        self.asr = None

    def hear(self, samples):
        import sherpa_onnx as so
        if self.asr is None:
            d = self.root / ASR
            self.asr = so.OfflineRecognizer.from_transducer(
                encoder=str(d / "encoder.int8.onnx"), decoder=str(d / "decoder.int8.onnx"),
                joiner=str(d / "joiner.int8.onnx"), tokens=str(d / "tokens.txt"),
                num_threads=4, model_type="nemo_transducer")
        stream = self.asr.create_stream()
        stream.accept_waveform(RATE, samples)
        self.asr.decode_stream(stream)
        return stream.result.text.strip()

    def segment(self, samples):
        """Find boundaries without a transcript or speaker labels. All times refer to the original clip."""
        import numpy as np
        import sherpa_onnx as so
        model = self.root / VAD
        with model.open("rb") as f:
            if hashlib.sha256(f.read(4 * 1024 * 1024)).hexdigest() != VAD_SHA or f.read(1):
                raise ValueError("Unexpected voice activity model")
        def find_intervals(pause):
            cfg = so.VadModelConfig()
            cfg.sample_rate = RATE
            cfg.silero_vad.model = str(model)
            cfg.silero_vad.min_silence_duration = pause
            cfg.silero_vad.min_speech_duration = 0.15
            cfg.silero_vad.max_speech_duration = 20
            if not cfg.validate():
                raise ValueError("Invalid detector settings")
            detector = so.VoiceActivityDetector(cfg, buffer_size_in_seconds=45)
            spans = []
            for i in range(0, len(samples), 512):
                block = samples[i:i+512]
                detector.accept_waveform(block if len(block) == 512 else np.pad(block, (0, 512-len(block))))
                if i + 512 >= len(samples):
                    detector.flush()
                while not detector.empty():
                    segment = detector.front
                    start = max(0, segment.start)
                    end = min(len(samples), segment.start + len(segment.samples))
                    if end > start:
                        spans.append((start, end))
                    detector.pop()
                    if len(spans) > 8192:
                        raise ValueError("Too many speech intervals")
            return spans

        bounds = find_intervals(0.30)
        # Brief pauses are useful in dense conversation but can split a word.
        # Only revisit long spans, retaining their outer edges.
        if any(end - start > 6 * RATE for start, end in bounds):
            bounds = refine_intervals(bounds, find_intervals(0.064))
        # Leave brief context for consonants without including another turn.
        for i, (start, end) in enumerate(bounds):
            left = (bounds[i-1][1] + start) // 2 if i else 0
            right = (end + bounds[i+1][0]) // 2 if i+1 < len(bounds) else len(samples)
            audio = samples[max(left, start-1600):min(end+1600, right)]
            yield dict(start_ms=start//16, end_ms=end//16, text=self.hear(audio))

    def say(self, text, lang):
        import numpy as np
        if not text.strip() or len(text) > 500:
            raise ValueError("Choose 1 to 500 characters.")
        if lang == "ja":
            return japanese(text)
        if lang not in self.tts:
            name = VOICES[lang]
            d = self.root / ("vits-piper-" + name)
            from piper_tts import PiperVoice
            self.tts[lang] = PiperVoice.load(d / (name + ".onnx"))
        from piper_tts import SynthesisConfig
        cfg = SynthesisConfig(noise_scale=0, noise_w_scale=0)
        chunks = list(self.tts[lang].synthesize(text, syn_config=cfg))
        samples = np.concatenate([a.audio_float_array for a in chunks]) if chunks else []
        if not len(samples) or np.max(np.abs(samples)) < 0.001:
            raise ValueError("No speech generated.")
        # Preserve a uniform, replayable PCM format for both directions.
        t = np.arange(0, len(samples), chunks[0].sample_rate / RATE)
        return np.interp(t, np.arange(len(samples)), samples).astype(np.float32)


if __name__ == "__main__":
    import sys
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--models", type=Path)
    p.add_argument("--lang", choices=[*VOICES, "ja"])
    p.add_argument("--rehearse", action="store_true", help="Use speaker, pause and reading cues.")
    p.add_argument("--practice", choices=("A", "B"), help="Leave this role silent for live practice.")
    p.add_argument("--reuse", type=Path, help="Reuse unchanged lines from a trusted rehearsal folder.")
    p.add_argument("--gap-ms", type=int, default=180)
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check-script", action="store_true", help="Validate script syntax on stdin offline without models.")
    mode.add_argument("--diff", nargs=2, type=Path, metavar=("BEFORE_DIR", "AFTER_DIR"),
                      help="Compare two saved rehearsal folders offline without numpy or models.")
    mode.add_argument("--play-cue", action="store_true", help="Play at most 30 seconds of mono float32 LE audio.")
    mode.add_argument("--segments", action="store_true", help="Read mono float32 LE at 16 kHz from stdin.")
    mode.add_argument("--hear", type=Path)
    mode.add_argument("--record", action="store_true", help="Record one deliberate five-second turn.")
    mode.add_argument("--play", action="store_true", help="Read UTF-8 text from stdin and speak it.")
    mode.add_argument("--speak", type=Path, help="New WAV to write. Read UTF-8 text from stdin.")
    mode.add_argument("--bundle", type=Path, help="New folder for script, WAV, cues and WebVTT.")
    args = p.parse_args()
    if args.check_script:
        raw = sys.stdin.buffer.read(32001)
        if len(raw) > 32000:
            p.error("Choose up to 32,000 bytes.")
        try:
            beats = parse_script(raw.decode("utf-8-sig").strip(), args.gap_ms)
        except (UnicodeDecodeError, ValueError) as error:
            p.error(str(error))
        roles = {
            "A": sum(1 for _, role, _, _ in beats if role == "A"),
            "B": sum(1 for _, role, _, _ in beats if role == "B"),
            "unassigned": sum(1 for _, role, _, _ in beats if not role),
        }
        print(json.dumps({"beats": len(beats), "roles": roles, "pause_ms": sum(b[0] for b in beats)}))
        raise SystemExit(0)
    if args.diff:
        try:
            report = diff_bundles(args.diff[0], args.diff[1])
        except (OSError, UnicodeDecodeError, ValueError, json.JSONDecodeError) as error:
            p.error(str(error))
        sys.stdout.buffer.write((json.dumps(report, ensure_ascii=False) + "\n").encode("utf-8"))
        sys.stdout.buffer.flush()
        raise SystemExit(0)
    if not args.models:
        p.error("--models is required.")
    if args.practice and not (args.rehearse and (args.play or args.speak)):
        p.error("--practice requires --rehearse and either --play or --speak.")
    if args.reuse and not args.bundle:
        p.error("--reuse requires a new --bundle destination.")
    engine = Speech(args.models)
    if args.segments or args.play_cue:
        import numpy as np
        limit = 30 * RATE * 4 if args.play_cue else PCM_LIMIT
        pcm = sys.stdin.buffer.read(limit + 1)
        if not pcm or len(pcm) > limit or len(pcm) % 4:
            p.error("Expected bounded float32 audio")
        signal = np.frombuffer(pcm, dtype="<f4")
        if not np.isfinite(signal).all():
            p.error("Invalid samples")
        if args.play_cue:
            import sounddevice as sd
            sd.play(np.clip(signal, -1, 1), RATE, blocking=True)
            print("[]")
        else:
            print(json.dumps(list(engine.segment(signal))))
    elif args.hear or args.record:
        if args.record:
            import sounddevice as sd
            samples = sd.rec(5 * RATE, samplerate=RATE, channels=1, dtype="float32", blocking=True)[:, 0]
        else:
            samples = read_wav(args.hear)
        text = engine.hear(samples)
        print(json.dumps({"transcript": text, "model": ASR}))
    elif not args.lang:
        p.error("Select a language for speech.")
    else:
        raw = sys.stdin.buffer.read(32001)
        if len(raw) > 32000:
            p.error("Choose up to 32,000 bytes.")
        text = raw.decode("utf-8-sig").strip()
        if args.rehearse or args.bundle:
            previous = previous_take(args.reuse, args.lang) if args.reuse else None
            audio, cues = rehearse(engine, text, args.lang, args.gap_ms, previous)
            if args.practice:
                audio = practice_part(audio, cues, args.practice)
            if args.play:
                import sounddevice as sd
                sd.play(audio, RATE, blocking=True)
            elif args.bundle:
                bundle(args.bundle, text, args.lang, audio, cues, args.gap_ms)
            else:
                save(args.speak, audio)
        elif args.play:
            import sounddevice as sd
            if not text or len(text.encode("utf8")) > 32000:
                p.error("Select up to 32,000 bytes of text.")
            import textwrap
            for line in text.splitlines():
                for chunk in textwrap.wrap(line, width=450):
                    sd.play(engine.say(chunk, args.lang), RATE, blocking=True)
        else:
            save(args.speak, engine.say(text, args.lang))
