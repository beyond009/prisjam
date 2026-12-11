"""Scores note transcriptions against GuitarSet's string-by-string note annotations (CC BY 4.0)
with mir_eval, separately for accompaniment ("comp") and solo takes.

    uv run eval_notes.py GUITARSET_DIR NAME=NOTES_DIR ...

NOTES_DIR holds <take>_mic.json as `prisjam notes DIR OUT_DIR` writes them:
[{"start": s, "end": s, "pitch": midi, ...}, ...].

Reported, as in the transcription literature (mir_eval.transcription, pitch within 50 cents):
  onset F    the note's onset within 50 ms (offsets ignored)
  on+off F   also the offset within 20% of the note's length (or 50 ms)
Scores are means over takes. Annotated pitches are rounded to the semitone (bends and vibrato
make them fractional).

Caution: Basic Pitch trained on most of GuitarSet (a random split by track), so its scores here
are optimistic, and better than on unseen recordings. Compare systems on the same footing.
"""
import json
import sys
from pathlib import Path

import mir_eval
import numpy as np


def reference(jam_path):
    j = json.loads(jam_path.read_text())
    iv, pitch = [], []
    for a in j["annotations"]:
        if a["namespace"] != "note_midi":
            continue
        for d in a["data"]:
            iv.append((d["time"], d["time"] + d["duration"]))
            pitch.append(round(d["value"]))
    return np.array(iv).reshape(-1, 2), np.array(pitch, dtype=float)


def estimate(path):
    notes = json.loads(path.read_text())
    iv = np.array([(n["start"], max(n["end"], n["start"] + 1e-3)) for n in notes]).reshape(-1, 2)
    return iv, np.array([n["pitch"] for n in notes], dtype=float)


def hz(midi):
    return 440.0 * 2 ** ((midi - 69) / 12)


def main():
    gs = Path(sys.argv[1])
    systems = dict(a.split("=", 1) for a in sys.argv[2:])
    jams_files = sorted((gs / "annotation").glob("*.jams"))
    print(f"{'system':<16} {'takes':>5}  {'onset P/R/F':>18}  {'on+off P/R/F':>18}")
    for name, d in systems.items():
        for kind in ("comp", "solo"):
            on, onoff, n = [], [], 0
            for jp in jams_files:
                if not jp.stem.endswith(f"_{kind}"):
                    continue
                est = Path(d) / f"{jp.stem}_mic.json"
                if not est.exists():
                    continue
                ri, rp = reference(jp)
                ei, ep = estimate(est)
                if len(ei) == 0:
                    on.append((0, 0, 0))
                    onoff.append((0, 0, 0))
                else:
                    on.append(mir_eval.transcription.precision_recall_f1_overlap(ri, hz(rp), ei, hz(ep), offset_ratio=None)[:3])
                    onoff.append(mir_eval.transcription.precision_recall_f1_overlap(ri, hz(rp), ei, hz(ep))[:3])
                n += 1
            if n:
                f = lambda xs: "/".join(f"{100 * v:.1f}" for v in np.mean(xs, axis=0))
                print(f"{name + ' ' + kind:<16} {n:>5}  {f(on):>18}  {f(onoff):>18}")


if __name__ == "__main__":
    main()
