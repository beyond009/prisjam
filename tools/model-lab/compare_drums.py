"""Rust drum front end and model against export_adtof.py --reference.

    prisjam drums REF/mono44k.wav OUT/hits.json --dump OUT
    python compare_drums.py REF OUT
"""
import json, sys
from pathlib import Path

import numpy as np

ref, out = Path(sys.argv[1]), Path(sys.argv[2])
for name, width in (("spect", 84), ("act", 5)):
    a = np.fromfile(ref / f"{name}.f32", np.float32).reshape(-1, width)
    b = np.fromfile(out / f"{name}.f32", np.float32).reshape(-1, width)
    print(f"{name}: frames {len(a)} / {len(b)}, max |diff| {np.abs(a - b).max():.2e}, mean {np.abs(a - b).mean():.2e}")
cl = ["BD", "SD", "TT", "HH", "CY"]
r = {(round(h["time"], 2), h["class"]) for h in json.loads((ref / "hits.json").read_text())}
o = {(round(h["time"], 2), cl[h["class"]]) for h in json.loads((out / "hits.json").read_text())}
print(f"hits: {len(r)} reference, {len(o)} rust, {len(r & o)} the same")
