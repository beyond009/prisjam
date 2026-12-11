"""Feed the inputs the Rust engine dumped (DEMUCS_DUMP=dir) through Python onnxruntime and
compare with the outputs Rust got for them.

Usage:  uv run dump_check.py ../../data/dump --model htdemucs
"""

import argparse
import json
from pathlib import Path

import numpy as np
import onnxruntime as ort


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dump")
    ap.add_argument("--model", default="htdemucs")
    ap.add_argument("--models-dir", default="../../models")
    args = ap.parse_args()
    d = Path(args.dump)
    meta = json.loads(Path(f"{args.models_dir}/{args.model}.json").read_text())
    L, F, T, S = meta["segment_len"], meta["freqs"], meta["frames"], len(meta["sources"])
    load = lambda n, shape: np.fromfile(d / f"{n}.f32", dtype="<f4").reshape(shape)
    mix, mag = load("mix", (1, 2, L)), load("mag", (1, 4, F, T))
    rx, rxt = load("x", (1, S, 4, F, T)), load("xt", (1, S, 2, L))
    sess = ort.InferenceSession(f"{args.models_dir}/{args.model}.onnx", providers=["CPUExecutionProvider"])
    px, pxt = sess.run(None, {"mix": mix, "mag": mag})
    print(f"python onnxruntime {ort.__version__} on Rust's inputs:")
    for name, p, r in (("x", px, rx), ("xt", pxt, rxt)):
        print(f"  {name}: python non-finite {np.count_nonzero(~np.isfinite(p))}, max|.| {np.abs(p).max():.3e}"
              f" | rust non-finite {np.count_nonzero(~np.isfinite(r))}, max|.| {np.nanmax(np.abs(r)):.3e}")


if __name__ == "__main__":
    main()
