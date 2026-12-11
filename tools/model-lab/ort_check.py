"""Check an exported HTDemucs ONNX core against PyTorch with whatever onnxruntime is installed.

Usage:  uv run --with onnxruntime==1.31.0 ort_check.py --model htdemucs [--opt 0|1|2|99]
"""

import argparse
import time

import numpy as np
import onnxruntime as ort
import torch
from demucs.pretrained import get_model

from export_htdemucs import Core


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="htdemucs")
    ap.add_argument("--models-dir", default="../../models")
    ap.add_argument("--opt", type=int, default=99)
    args = ap.parse_args()
    torch.backends.mha.set_fastpath_enabled(False)

    m = get_model(args.model).models[0].eval()
    L = int(m.segment * m.samplerate)
    torch.manual_seed(0)
    mix = 0.1 * torch.randn(1, 2, L)
    with torch.no_grad():
        mag = m._magnitude(m._spec(mix))
        x, xt = Core(m)(mix, mag)

    so = ort.SessionOptions()
    so.graph_optimization_level = {
        0: ort.GraphOptimizationLevel.ORT_DISABLE_ALL,
        1: ort.GraphOptimizationLevel.ORT_ENABLE_BASIC,
        2: ort.GraphOptimizationLevel.ORT_ENABLE_EXTENDED,
    }.get(args.opt, ort.GraphOptimizationLevel.ORT_ENABLE_ALL)
    t0 = time.time()
    sess = ort.InferenceSession(f"{args.models_dir}/{args.model}.onnx", so, providers=["CPUExecutionProvider"])
    t_load = time.time() - t0
    t0 = time.time()
    ox, oxt = sess.run(None, {"mix": mix.numpy(), "mag": mag.numpy()})
    print(f"onnxruntime {ort.__version__} opt={args.opt}: load {t_load:.2f}s run {time.time() - t0:.2f}s")
    for name, a, b in (("x", ox, x.numpy()), ("xt", oxt, xt.numpy())):
        print(f"  {name}: non-finite {np.count_nonzero(~np.isfinite(a))}  max|diff| {np.nanmax(np.abs(a - b)):.2e}  max|ref| {np.abs(b).max():.2e}")


if __name__ == "__main__":
    main()
