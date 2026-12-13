"""What becomes of the reference's power chords:  power.py DATA_DIR NOTES_NAME song...

A reference power chord is a group (same time) whose pitch classes are a root and its fifth.
For each, the notes we have starting within 60 ms: complete, or which of root / fifth / upper
root are missing or there an octave off, or a different chord (our lowest note not the root's
pitch class)."""
import json
import pathlib
import sys
from collections import Counter

import numpy as np

data, name = pathlib.Path(sys.argv[1]), sys.argv[2]
total = Counter()
for song in sys.argv[3:]:
    w = data / "work" / song
    ref = json.loads((w / "ref.json").read_text())
    est = json.loads((w / name).read_text())
    et = np.array([n["start"] for n in est])
    groups = {}
    for n in ref["guitar"]:
        groups.setdefault(round(n["time"], 2), set()).add(n["pitch"])
    c = Counter()
    for t, ps in groups.items():
        ps = sorted(ps)
        root = ps[0]
        pcs = {(p - root) % 12 for p in ps}
        if pcs != {0, 7} or len(ps) < 2:
            continue
        lo, hi = np.searchsorted(et, [t - 0.06, t + 0.06])
        got = {est[j]["pitch"] for j in range(lo, hi)}
        c["chords"] += 1
        if not got:
            c["nothing"] += 1
            continue
        if min(got) % 12 != root % 12:
            c["other lowest pc"] += 1
            if min(got) % 12 == (root + 7) % 12:
                c["  (lowest is the fifth)"] += 1
            continue
        if set(ps) <= got:
            c["complete"] += 1
        for label, p in (("root", root), ("fifth", root + 7), ("upper root", root + 12)):
            if p not in ps:
                continue
            if p not in got:
                c[f"no {label}"] += 1
                if p - 12 in got or p + 12 in got:
                    c[f"  {label} octave off"] += 1
        extra = got - set(ps)
        if extra:
            c["extra notes"] += 1
            if any(p - 12 in ps or p - 24 in ps for p in extra):
                c["  extra octave above"] += 1
    total.update(c)
    print(song, dict(c))
print("all", {k: f"{v} ({100 * v / total['chords']:.0f}%)" for k, v in total.items()})
