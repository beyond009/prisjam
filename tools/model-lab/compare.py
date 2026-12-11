"""Compare the Rust engine's stems with the PyTorch reference stems.

SDR here is "how close is Rust to PyTorch" (higher = closer; > 60 dB means numerically
the same up to float noise), not separation quality.

Usage:  uv run compare.py ../../data/ref ../../data/rust
"""

import sys
from pathlib import Path

import numpy as np
import soundfile as sf


def main():
    ref_dir, test_dir = Path(sys.argv[1]), Path(sys.argv[2])
    worst = np.inf
    for ref_path in sorted(ref_dir.glob("*.wav")):
        if ref_path.name == "mix.wav":
            continue
        test_path = test_dir / ref_path.name
        if not test_path.exists():
            print(f"{ref_path.stem:>8}: MISSING in {test_dir}")
            worst = -np.inf
            continue
        ref, _ = sf.read(ref_path, dtype="float32", always_2d=True)
        test, _ = sf.read(test_path, dtype="float32", always_2d=True)
        if ref.shape != test.shape:
            print(f"{ref_path.stem:>8}: shape mismatch ref={ref.shape} rust={test.shape}")
            worst = -np.inf
            continue
        if not np.isfinite(test).all():
            print(f"{ref_path.stem:>8}: {np.count_nonzero(~np.isfinite(test))} non-finite samples in rust output")
            worst = -np.inf
            continue
        err = ref.astype(np.float64) - test
        sdr = 10 * np.log10(np.sum(ref.astype(np.float64) ** 2) / max(np.sum(err**2), 1e-20))
        worst = min(worst, sdr)
        print(f"{ref_path.stem:>8}: SDR(rust vs torch) = {sdr:6.1f} dB   max|diff| = {np.abs(err).max():.2e}")
    verdict = "PASS" if worst > 40 else "FAIL"
    print(f"{verdict}: worst stem {worst:.1f} dB (threshold 40 dB)")
    sys.exit(0 if verdict == "PASS" else 1)


if __name__ == "__main__":
    main()
