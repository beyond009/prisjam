"""How well does HTDemucs' own _spec -> _ispec reconstruct a signal, at the edges vs inside?
(Reference for crates/separate/src/stft.rs tests.)"""

import numpy as np
import torch
from demucs.pretrained import get_model

m = get_model("htdemucs").models[0]
L = 20_000
t = np.arange(L) / 44_100
x = 0.5 * np.sin(2 * np.pi * 220 * t) + 0.2 * np.cos(2 * np.pi * 3000 * t)
xt = torch.tensor(x, dtype=torch.float32)[None, None]
y = m._ispec(m._spec(xt), L)[0, 0].numpy()
err = np.abs(x - y)
print(f"whole signal max err {err.max():.4f}")
for edge in (1024, 2048, 3072, 4096):
    print(f"ignoring {edge} samples at each end: max err {err[edge:-edge].max():.2e}")
print("first 4 samples x, y:", x[:4].round(4), y[:4].round(4))
