"""Compare two audio files sample by sample (e.g. our decoder vs ffmpeg).

Usage:  uv run compare_wav.py A.wav B.wav
"""

import sys

import numpy as np
import soundfile as sf

a, sra = sf.read(sys.argv[1], dtype="float32", always_2d=True)
b, srb = sf.read(sys.argv[2], dtype="float32", always_2d=True)
print(f"A: {a.shape[0]} frames @ {sra} Hz, B: {b.shape[0]} frames @ {srb} Hz (diff {a.shape[0] - b.shape[0]} frames)")
n = min(len(a), len(b))
a, b = a[:n].astype(np.float64), b[:n].astype(np.float64)
err = a - b
sdr = 10 * np.log10(np.sum(a**2) / max(np.sum(err**2), 1e-20))
# best alignment within +-2000 samples, to tell an offset from a real difference
x, y = a[:200_000, 0], b[:200_000, 0]
lags = range(-2000, 2001)
best = max(lags, key=lambda k: float(np.dot(x[max(0, k):len(x) + min(0, k)], y[max(0, -k):len(y) - max(0, k)])))
print(f"SDR(A vs B) = {sdr:.1f} dB, max|diff| = {np.abs(err).max():.2e}, best alignment lag = {best} samples")
