"""Compare the Rust beat tracker with PyTorch Beat This! on one song.

    uv run export_beat_this.py --reference SONG --out ../../data/beats_ref
    cargo run --release -p cli -- analyze ../../data/beats_ref/mono22k.wav --dump ../../data/beats_rust
    uv run compare_beats.py ../../data/beats_ref ../../data/beats_rust

Rust reads the same 22.05 kHz signal, so the log-mel and logits should agree to float noise
and the beat lists exactly. Pass: mel and logits within 1e-3, every beat within 1 ms.
"""
import json, sys
from pathlib import Path

import numpy as np


def main():
    ref, test = Path(sys.argv[1]), Path(sys.argv[2])
    ok = True
    mr, mt = (np.fromfile(d / "mel.f32", "<f4") for d in (ref, test))
    if mr.shape != mt.shape:
        print(f"mel: shape mismatch ref={mr.shape} rust={mt.shape}")
        sys.exit(1)
    d = np.abs(mr - mt).max()
    print(f"mel:      max |diff| {d:.2e}   (values up to {mr.max():.1f})")
    ok &= d < 1e-3
    for name in ("beat", "downbeat"):
        a, b = (np.fromfile(x / f"{name}.f32", "<f4") for x in (ref, test))
        d = np.abs(a - b).max()
        print(f"{name:9} max |logit diff| {d:.2e}")
        ok &= d < 1e-3
    jr, jt = (json.loads((x / "beats.json").read_text()) for x in (ref, test))
    for name in ("beats", "downbeats"):
        a, b = np.array(jr[name]), np.array(jt[name])
        if a.shape != b.shape:
            print(f"{name:9} count differs: torch {len(a)}, rust {len(b)}")
            ok = False
            continue
        d = np.abs(a - b).max() if len(a) else 0.0
        print(f"{name:9} {len(a)} identical within {d * 1000:.3f} ms")
        ok &= d < 1e-3
    print("PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
