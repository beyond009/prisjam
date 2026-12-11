"""Try a community Mel-Band RoFormer checkpoint (MSST format: config.yaml + .ckpt) on a song,
before deciding whether it is worth exporting to ONNX.

    uv run try_roformer.py CONFIG.yaml MODEL.ckpt INPUT.wav OUT.wav [--device cpu]

Writes the target stem (the config's `training.target_instrument`). Inference follows MSST's
demix: windows of `audio.chunk_size`, `inference.num_overlap` overlaps, linear fades of a tenth of
a window, reflect padding at the song's ends.
"""
import argparse, inspect, sys, time
from pathlib import Path

import numpy as np
import soundfile as sf
import torch
import yaml

sys.path.insert(0, str(Path(__file__).parent))
from vendor.roformer.mel_band_roformer import MelBandRoformer  # noqa: E402


class Loader(yaml.SafeLoader):
    pass


# MSST configs tag tuples as python objects; read them as plain lists, nothing else unsafe
Loader.add_constructor("tag:yaml.org,2002:python/tuple", lambda l, n: tuple(l.construct_sequence(n)))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("config")
    ap.add_argument("ckpt")
    ap.add_argument("input")
    ap.add_argument("out")
    ap.add_argument("--device", default="cpu")
    a = ap.parse_args()

    cfg = yaml.load(Path(a.config).read_text(), Loader=Loader)
    accepted = inspect.signature(MelBandRoformer.__init__).parameters
    kwargs = {k: v for k, v in cfg["model"].items() if k in accepted}
    ignored = sorted(set(cfg["model"]) - set(kwargs))
    kwargs["flash_attn"] = False
    model = MelBandRoformer(**kwargs)
    state = torch.load(a.ckpt, map_location="cpu", weights_only=True)  # never unpickle code
    if isinstance(state, dict) and "state_dict" in state:
        state = state["state_dict"]
    model.load_state_dict(state, strict=True)
    model.eval().to(a.device)
    print(f"params {sum(p.numel() for p in model.parameters()) / 1e6:.1f} M; ignored config keys: {ignored}", file=sys.stderr)

    mix, sr = sf.read(a.input, dtype="float32", always_2d=True)
    assert sr == 44100 and mix.shape[1] == 2
    chunk = cfg["audio"]["chunk_size"]
    step = chunk // cfg["inference"].get("num_overlap", 2)
    fade = chunk // 10
    border = chunk - step

    audio = torch.from_numpy(mix.T.copy())
    padded = audio.shape[-1] > 2 * border and border > 0
    if padded:
        audio = torch.nn.functional.pad(audio, (border, border), mode="reflect")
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
            pred = model(part[None].to(a.device))
            pred = pred[0, 0] if pred.dim() == 4 else pred[0]  # (stems, 2, L) or (2, L)
            pred = pred[..., :size].float().cpu()
            blend = window.clone()
            if start == 0:
                blend[:fade] = 1
            elif start + step >= audio.shape[-1]:
                blend[-fade:] = 1
            result[:, start : start + size] += pred * blend[:size]
            counter[start : start + size] += blend[:size]
    result /= counter.clamp(min=1e-8)
    if padded:
        result = result[:, border:-border]
    out = result.numpy().T
    print(f"{len(mix) / sr:.0f} s of audio in {time.time() - t0:.0f} s", file=sys.stderr)
    sf.write(a.out, out.astype(np.float32), sr, subtype="FLOAT")


if __name__ == "__main__":
    main()
