"""Local Parakeet, Silero and Piper. Only --record, --play and --play-cue use an audio device."""
import argparse
import hashlib
import json
from pathlib import Path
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
    p.add_argument("--models", type=Path, required=True)
    p.add_argument("--lang", choices=VOICES)
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--play-cue", action="store_true", help="Play at most 30 seconds of mono float32 LE audio.")
    mode.add_argument("--segments", action="store_true", help="Read mono float32 LE at 16 kHz from stdin.")
    mode.add_argument("--hear", type=Path)
    mode.add_argument("--record", action="store_true", help="Record one deliberate five-second turn.")
    mode.add_argument("--play", action="store_true", help="Read UTF-8 text from stdin and speak it.")
    mode.add_argument("--speak", type=Path, help="New WAV to write. Read UTF-8 text from stdin.")
    args = p.parse_args()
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
        text = sys.stdin.buffer.read(32001).decode("utf8").strip()
        if args.play:
            import sounddevice as sd
            if not text or len(text.encode("utf8")) > 32000:
                p.error("Select up to 32,000 bytes of text.")
            import textwrap
            for line in text.splitlines():
                for chunk in textwrap.wrap(line, width=450):
                    sd.play(engine.say(chunk, args.lang), RATE, blocking=True)
        else:
            save(args.speak, engine.say(text, args.lang))
