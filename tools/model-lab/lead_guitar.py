"""Experiment: split a guitar stem into lead and rhythm with listra92's Mel-Band RoFormer
lead-guitar checkpoint (the model predicts lead; rhythm = input - lead).

    uv run lead_guitar.py GUITAR.wav|flac OUT_DIR [--gain 1.0]

Downloads the checkpoint (via hf-mirror.com) into ../../models/ and checks its SHA-256.
Inference mirrors Sound Razor's tested procedure: 3 s windows, 50 % overlap, linear fades.
Prototype only: if the result is worth it, the network gets exported to ONNX and run from Rust.
"""
import argparse, hashlib, json, os, sys, time, urllib.request
from pathlib import Path

import numpy as np
import soundfile as sf
import torch

sys.path.insert(0, str(Path(__file__).parent))
from vendor.roformer.mel_band_roformer import MelBandRoformer  # noqa: E402

URL = "https://hf-mirror.com/noblebarkrr/mvsepless_resources/resolve/main/mel_band_roformer/mbr_lead_rhythm_guitar_listra92.ckpt"
SHA256 = "b3c47bca33609ca1ba0bb2d2076410bfd1eb941b051b72afc1f3e24d12b17eef"
CKPT = Path(__file__).resolve().parents[2] / "models" / "lead_rhythm_listra92.ckpt"


def checkpoint() -> Path:
    if not CKPT.exists():
        CKPT.parent.mkdir(parents=True, exist_ok=True)
        part = CKPT.with_suffix(".part")
        print(f"downloading {URL}", file=sys.stderr)
        urllib.request.urlretrieve(URL, part)
        part.rename(CKPT)
    h = hashlib.sha256(CKPT.read_bytes()).hexdigest()
    if h != SHA256:
        CKPT.unlink()
        sys.exit(f"checksum mismatch ({h}); deleted, try again")
    return CKPT


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("input")
    ap.add_argument("out")
    ap.add_argument("--device", default="mps" if torch.backends.mps.is_available() else "cpu")
    a = ap.parse_args()

    mix, sr = sf.read(a.input, dtype="float32", always_2d=True)
    assert sr == 44100 and mix.shape[1] == 2, "needs a 44.1 kHz stereo guitar stem"
    if a.input.endswith(".flac"):
        mix *= 2.0  # our stems are stored 6 dB down

    config = json.loads((Path(__file__).parent / "vendor/roformer/lead_rhythm.json").read_text())
    config["multi_stft_resolutions_window_sizes"] = tuple(config["multi_stft_resolutions_window_sizes"])
    model = MelBandRoformer(**config)
    model.load_state_dict(torch.load(checkpoint(), map_location="cpu", weights_only=True), strict=True)
    model.eval().to(a.device)
    print(f"params: {sum(p.numel() for p in model.parameters()) / 1e6:.1f} M, device {a.device}", file=sys.stderr)

    chunk, step, fade = 132300, 66150, 13230
    audio = torch.from_numpy(mix.T.copy())
    padded = audio.shape[-1] > 2 * step
    if padded:
        audio = torch.nn.functional.pad(audio, (step, step), mode="reflect")
    result = torch.zeros_like(audio)
    counter = torch.zeros(audio.shape[-1])
    window = torch.ones(chunk)
    window[:fade] = torch.linspace(0, 1, fade)
    window[-fade:] = torch.linspace(1, 0, fade)
    t0 = time.time()
    with torch.inference_mode():
        for start in range(0, audio.shape[-1], step):
            part = audio[:, start : start + chunk]
            size = part.shape[-1]
            part = torch.nn.functional.pad(part, (0, chunk - size), mode="reflect" if size > chunk // 2 else "constant")
            pred = model(part[None].to(a.device))[0, ..., :size].float().cpu()
            blend = window.clone()
            if start == 0:
                blend[:fade] = 1
            elif start + step >= audio.shape[-1]:
                blend[-fade:] = 1
            result[:, start : start + size] += pred * blend[:size]
            counter[start : start + size] += blend[:size]
        result /= counter
    if padded:
        result = result[:, step:-step]
    lead = result.numpy().T
    secs = time.time() - t0
    print(f"{len(mix) / sr:.0f} s of audio in {secs:.1f} s ({len(mix) / sr / secs:.1f}x realtime)", file=sys.stderr)

    os.makedirs(a.out, exist_ok=True)
    sf.write(os.path.join(a.out, "guitar-lead.wav"), lead, sr, subtype="FLOAT")
    sf.write(os.path.join(a.out, "guitar-rhythm.wav"), mix - lead, sr, subtype="FLOAT")
    e_l, e_r = (lead**2).sum(), ((mix - lead) ** 2).sum()
    print(f"energy: lead {100 * e_l / (e_l + e_r):.0f} %, rhythm {100 * e_r / (e_l + e_r):.0f} %", file=sys.stderr)


if __name__ == "__main__":
    main()
