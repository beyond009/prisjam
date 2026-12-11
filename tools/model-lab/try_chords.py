"""Runs the chord-recognition candidates on a song, as their authors' code does, and writes a
.lab file (start end chord) per model. Reference outputs before any port.

    uv run --with mir_eval --with pretty_midi --with h5py python try_chords.py btc|lvc AUDIO OUT.lab

The repos live in models/candidates/chords/{btc,lvc} (MIT; weights committed in the repos).
Checkpoints are loaded with weights_only=True: only tensors and a few plain numpy types allowed.
"""
import os
import sys
import time
from pathlib import Path

import numpy as np
import torch

# the repos predate NumPy 1.24, which removed these aliases of the builtins
for _name, _type in [("float", float), ("int", int), ("complex", complex), ("object", object)]:
    if not hasattr(np, _name):  # np.bool is back in NumPy 2 (as np.bool_): leave it
        setattr(np, _name, _type)

ROOT = Path(__file__).resolve().parents[2]
CAND = ROOT / "models/candidates/chords"

# BTC's legacy checkpoint stores mean/std as numpy scalars: allow exactly those types.
torch.serialization.add_safe_globals([
    (np._core.multiarray.scalar, "numpy.core.multiarray.scalar"),  # saved under numpy 1's module name
    np.dtype, np.dtypes.Float64DType, np.dtypes.Float32DType,
])
import codecs  # noqa: E402

torch.serialization.add_safe_globals([codecs.encode])

import yaml  # noqa: E402

_yaml_load = yaml.load
yaml.load = lambda f, Loader=None: _yaml_load(f, Loader=yaml.SafeLoader)  # the repos call yaml.load(f) (pre-5.1 API)


def btc(audio, out):
    os.chdir(CAND / "btc")
    sys.path.insert(0, str(CAND / "btc"))
    from btc_model import BTC_model
    from utils.hparams import HParams
    from utils.mir_eval_modules import audio_file_to_features, idx2voca_chord

    config = HParams.load("run_config.yaml")
    config.feature["large_voca"] = True
    config.model["num_chords"] = 170
    ck = torch.load("test/btc_model_large_voca.pt", map_location="cpu", weights_only=True)
    model = BTC_model(config=config.model)
    model.load_state_dict(ck["model"])
    model.eval()
    idx_to_chord = idx2voca_chord()

    feature, sec_per_frame, _ = audio_file_to_features(str(audio), config)
    feature = (feature.T - ck["mean"]) / ck["std"]
    n = config.model["timestep"]
    num_pad = n - (feature.shape[0] % n)
    frames = feature.shape[0]
    feature = np.pad(feature, ((0, num_pad), (0, 0)))
    x = torch.tensor(feature, dtype=torch.float32).unsqueeze(0)
    preds = []
    with torch.no_grad():
        for t in range(feature.shape[0] // n):
            h, _ = model.self_attn_layers(x[:, n * t : n * (t + 1), :])
            p, _ = model.output_layer(h)
            preds.extend(p.squeeze(0).tolist())
    preds = preds[:frames]
    write_lab(out, [idx_to_chord[i] for i in preds], sec_per_frame)


def lvc(audio, out):
    os.chdir(CAND / "lvc")
    sys.path.insert(0, str(CAND / "lvc"))
    import mir.nn.train as train

    if not getattr(train.torch.load, "safe", False):
        real_load = torch.load
        safe = lambda *a, **k: real_load(*a, **{**k, "weights_only": True})  # noqa: E731
        safe.safe = True
        train.torch.load = safe
    from chord_recognition import chord_recognition

    chord_recognition(str(audio), str(out))


def write_lab(out, labels, step):
    rows, start = [], 0
    for i in range(1, len(labels) + 1):
        if i == len(labels) or labels[i] != labels[start]:
            rows.append(f"{start * step:.3f} {i * step:.3f} {labels[start]}")
            start = i
    Path(out).write_text("\n".join(rows) + "\n")


if __name__ == "__main__":
    # AUDIO OUT.lab, or AUDIO_DIR OUT_DIR for every .wav in a folder (skipping done ones)
    which, src, dst = sys.argv[1], Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve()
    jobs = [(src, dst)]
    if src.is_dir():
        dst.mkdir(parents=True, exist_ok=True)
        jobs = [(w, dst / (w.stem + ".lab")) for w in sorted(src.glob("*.wav")) if not (dst / (w.stem + ".lab")).exists()]
    t = time.time()
    for i, (audio, out) in enumerate(jobs):
        {"btc": btc, "lvc": lvc}[which](audio, out)
        print(f"{which}: {i + 1}/{len(jobs)} {audio.name}", flush=True)
    print(f"{which}: {len(jobs)} files in {time.time() - t:.1f}s")
