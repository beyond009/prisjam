"""Scores chord .lab files against GuitarSet's hand-labelled chords (CC BY 4.0) with mir_eval,
weighted by duration, separately for accompaniment ("comp") and solo takes.

    uv run --with mir_eval --with jams python eval_chords.py GUITARSET_DIR NAME=LAB_DIR ...
"""
import sys
from pathlib import Path

import jams
import mir_eval
import numpy as np

METRICS = ["root", "majmin", "thirds", "triads", "sevenths", "tetrads", "mirex"]


def reference(jam_path, which):
    """GuitarSet has two chord annotations per take: the lead sheet ('instructed') first and the
    chords as performed second. Score against what was played."""
    j = jams.load(str(jam_path), validate=False)
    anns = j.search(namespace="chord")
    ann = anns[{"played": 1, "sheet": 0}[which]]
    iv, lab = ann.to_interval_values()
    return np.array(iv), [str(x) for x in lab]


def main():
    gs = Path(sys.argv[1])
    systems = dict(a.split("=", 1) for a in sys.argv[2:])
    jams_files = sorted((gs / "annotation").rglob("*.jams"))
    for ref in ("played", "sheet"):
      print(f"against the chords {'as played' if ref == 'played' else 'on the lead sheet'}:")
      for name, d in systems.items():
        for kind in ("comp", "solo"):
            tot, den, n = {m: 0.0 for m in METRICS}, {m: 0.0 for m in METRICS}, 0
            for jp in jams_files:
                if f"_{kind}" not in jp.stem:
                    continue
                lab = Path(d) / f"{jp.stem}_mic.lab"
                if not lab.exists():
                    continue
                ref_iv, ref_lab = reference(jp, ref)
                est_iv, est_lab = mir_eval.io.load_labeled_intervals(str(lab))
                est_iv, est_lab = mir_eval.util.adjust_intervals(est_iv, est_lab, ref_iv.min(), ref_iv.max(),
                                                                 mir_eval.chord.NO_CHORD, mir_eval.chord.NO_CHORD)
                iv, r, e = mir_eval.util.merge_labeled_intervals(ref_iv, ref_lab, est_iv, est_lab)
                w = mir_eval.util.intervals_to_durations(iv)
                for m in METRICS:
                    comp = getattr(mir_eval.chord, m)(r, e)
                    tot[m] += w[comp > 0].sum()  # comp: 1 right, 0 wrong, -1 not scored by this metric
                    den[m] += w[comp >= 0].sum()
                n += 1
            if n:
                print(f"{name:>4} {kind:<4} ({n:>3} takes): " + "  ".join(f"{m} {100 * tot[m] / max(den[m], 1e-9):5.1f}" for m in METRICS))


if __name__ == "__main__":
    main()
