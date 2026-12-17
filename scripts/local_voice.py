"""Run local Parakeet and Piper on short WAV files. No downloads or audio device access."""
import argparse
import json
from pathlib import Path
import wave

import numpy as np
import sherpa_onnx as so

RATE = 16000
VOICES = {"en": "en_US-lessac-medium", "de": "de_DE-thorsten-medium", "fr": "fr_FR-siwis-medium"}
ASR = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"


def read_wav(path):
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
    if not len(samples) or not np.isfinite(samples).all():
        raise ValueError("Invalid audio.")
    audio = (np.clip(samples, -1, 1) * 32767).round().astype("<i2")
    with Path(path).open("xb") as f, wave.open(f, "wb") as out:
        out.setparams((1, 2, RATE, 0, "NONE", ""))
        out.writeframes(audio.tobytes())


class Speech:
    def __init__(self, root):
        self.root = Path(root)
        self.tts = {}
        self.asr = None

    def hear(self, samples):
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

    def say(self, text, lang):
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
    mode.add_argument("--hear", type=Path)
    mode.add_argument("--record", action="store_true", help="Record one deliberate five-second turn.")
    mode.add_argument("--play", action="store_true", help="Read UTF-8 text from stdin and speak it.")
    mode.add_argument("--speak", type=Path, help="New WAV to write. Read UTF-8 text from stdin.")
    args = p.parse_args()
    engine = Speech(args.models)
    if args.hear or args.record:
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
