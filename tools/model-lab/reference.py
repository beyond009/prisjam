"""Produce the reference ("ground truth") separation with the original PyTorch Demucs.

1. Decodes any input with ffmpeg to a 44.1 kHz stereo float32 WAV (`mix.wav`), which is
   also the input of the Rust engine, so both sides see identical samples.
2. Runs demucs exactly like `demucs.separate`, but deterministic (shifts=0).
3. Writes one float32 WAV per source.

Usage:  uv run reference.py INPUT --model htdemucs --out ../../data/ref --device cpu|mps
"""

import argparse
import subprocess
import time
from pathlib import Path

import soundfile as sf
import torch
from demucs.apply import apply_model
from demucs.pretrained import get_model


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("input")
    ap.add_argument("--model", default="htdemucs")
    ap.add_argument("--out", default="../../data/ref")
    ap.add_argument("--device", default="cpu")
    args = ap.parse_args()

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    mix_path = out / "mix.wav"
    subprocess.run(
        ["ffmpeg", "-v", "error", "-y", "-i", args.input, "-ac", "2", "-ar", "44100",
         "-c:a", "pcm_f32le", str(mix_path)],
        check=True,
    )
    data, sr = sf.read(mix_path, dtype="float32", always_2d=True)
    wav = torch.from_numpy(data.T.copy())
    print(f"mix: {wav.shape[1] / sr:.1f}s @ {sr} Hz -> {mix_path}")

    model = get_model(args.model)
    model.eval()

    ref = wav.mean(0)
    mean, std = ref.mean(), ref.std()
    wav = (wav - mean) / std

    t0 = time.time()
    with torch.no_grad():
        sources = apply_model(model, wav[None], device=args.device, shifts=0,
                              split=True, overlap=0.25, progress=False)[0]
    took = time.time() - t0
    sources = sources * std + mean
    print(f"pytorch demucs ({args.device}): {took:.1f}s")

    for name, src in zip(model.sources, sources):
        sf.write(out / f"{name}.wav", src.cpu().numpy().T, sr, subtype="FLOAT")
    print(f"wrote {', '.join(model.sources)} to {out}")


if __name__ == "__main__":
    main()
