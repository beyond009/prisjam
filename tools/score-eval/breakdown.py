"""Where the notes go wrong, from score_eval.py's work dir:  breakdown.py DATA_DIR [song...]

For the reference's guitar notes missed by Basic Pitch on the stem (onset 50 ms + pitch):
  no onset   nothing starts within 50 ms
  octave     a note 12 or 24 semitones off starts there
  other      something else starts there
and for our extra notes: octave (of a reference note), unmatched pitch at a reference onset, or
no reference onset near. Recall per reference track too."""
import json
import pathlib
import sys
from collections import Counter

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from score_eval import dedupe, match  # noqa: E402

data = pathlib.Path(sys.argv[1])
songs = sys.argv[2:] or sorted(p.name for p in (data / "work").iterdir() if (p / "ref.json").exists())
total = Counter()
for song in songs:
    w = data / "work" / song
    ref = json.loads((w / "ref.json").read_text())
    est = json.loads((w / "notes_stem.json").read_text())
    R = sorted({(round(n["time"], 3), n["pitch"]): n["track"] for n in ref["guitar"]}.items())
    rnotes = [k for k, _ in R]
    rtrack = [v for _, v in R]
    E = dedupe([(n["start"], n["pitch"]) for n in est])
    pairs = match(rnotes, E, 0.05)
    mr = {i for i, _ in pairs}
    me = {j for _, j in pairs}
    et = np.array([e[0] for e in E])
    rt = np.array([r[0] for r in rnotes])
    c = Counter()
    for i, (t, p) in enumerate(rnotes):
        if i in mr:
            continue
        near = [E[j][1] for j in range(*np.searchsorted(et, [t - 0.05, t + 0.05]))]
        if not near:
            c["miss: no onset"] += 1
        elif any(abs(q - p) in (12, 24) for q in near):
            c["miss: octave"] += 1
        else:
            c["miss: other pitch"] += 1
    for j, (t, p) in enumerate(E):
        if j in me:
            continue
        near = [rnotes[i][1] for i in range(*np.searchsorted(rt, [t - 0.05, t + 0.05]))]
        if not near:
            c["extra: no ref onset"] += 1
        elif any(abs(q - p) in (12, 24) for q in near):
            c["extra: octave"] += 1
        else:
            c["extra: other pitch"] += 1
    by_track = Counter(rtrack)
    hit = Counter(rtrack[i] for i in mr)
    total.update(c)
    total["ref"] += len(rnotes)
    total["est"] += len(E)
    total["match"] += len(pairs)
    print(f"{song}: {len(rnotes)} ref, {len(E)} ours, {len(pairs)} matched")
    print("   ", ", ".join(f"{k} {v}" for k, v in sorted(c.items())))
    print("    recall by track:", ", ".join(f"{k} {100 * hit[k] / v:.0f}% of {v}" for k, v in by_track.most_common()))
print("all:", dict(total))
