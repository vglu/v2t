"""One-time generator of the golden fixtures of card 158 (not run by any test).

Needs: Python, `pip install sherpa-onnx numpy`, the WeSpeaker model
(wespeaker_en_voxceleb_resnet34_LM.onnx, the one the `speakers` component ships) and the raw
speech made with the Windows speech synthesizer (English voices; the "ru" and "uk" lines are
transliterated text read by an English voice, so they test other sounds, not native speech).

    python -I make_golden.py <raw_dir> <model.onnx> <this_dir>

It writes the WAV files and `golden.json` (sherpa-onnx's own embedding of each WAV).
The Rust test `golden_embeddings_match_sherpa` compares our fbank + onnxruntime with it.
"""
import json
import sys
import wave

import numpy as np
import sherpa_onnx

raw_dir, model, out_dir = sys.argv[1:4]


def load(name):
    with wave.open(f"{raw_dir}/{name}", "rb") as w:
        assert (w.getframerate(), w.getnchannels(), w.getsampwidth()) == (16000, 1, 2)
        return np.frombuffer(w.readframes(w.getnframes()), dtype=np.int16).astype(np.float64)


def save(name, samples):
    data = np.clip(np.round(samples), -32768, 32767).astype(np.int16)
    with wave.open(f"{out_dir}/{name}", "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(16000)
        w.writeframes(data.tobytes())
    return data


files = {
    "short.wav": load("raw_short.wav")[:int(0.9 * 16000)],
    "quiet.wav": load("raw_en_a.wav") * 0.02,
    "clipped.wav": load("raw_en_b.wav") * 12.0,
    "en.wav": load("raw_en_a.wav"),
    "ru.wav": load("raw_ru.wav"),
    "uk.wav": load("raw_uk.wav"),
    "long.wav": load("raw_long.wav")[: 12 * 16000],
}

config = sherpa_onnx.SpeakerEmbeddingExtractorConfig(model=model, num_threads=1, debug=False, provider="cpu")
extractor = sherpa_onnx.SpeakerEmbeddingExtractor(config)
golden = {}
for name, samples in files.items():
    data = save(name, samples)
    stream = extractor.create_stream()
    stream.accept_waveform(sample_rate=16000, waveform=(data.astype(np.float32) / 32768.0))
    stream.input_finished()
    golden[name] = [float(x) for x in extractor.compute(stream)]
    print(name, len(data), len(golden[name]))
with open(f"{out_dir}/golden.json", "w") as f:
    json.dump({"model": "wespeaker_en_voxceleb_resnet34_LM.onnx", "dim": 256, "embeddings": golden}, f)
