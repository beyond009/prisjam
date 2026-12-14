"""Compare drum transcriptions of real recordings with the drum tracks of published Guitar Pro scores.

    uv run --with librosa --with soundfile python drum_eval.py DATA_DIR MODEL [MODEL...] [--only id,id] [--redo]

DATA_DIR is laid out as for score_eval.py, plus stems6/<id>/drums.wav (the drum stem). A MODEL's
transcriptions are DATA_DIR/work/<id>/drums_<MODEL>_<src>.json, src = stem or mix, each a list of
{"time": seconds, "class": "BD"|"SD"|"TT"|"HH"|"CY"} or of {"time", "pitch": GM key}.

For each song, every score with a drum track is aligned to the recording as score_eval.py does
(chroma DTW of the pitched parts, then the beats refined onto onsets, kick and snare weighted); the
best aligned one is the reference, saved as work/<id>/drumref.json. Its hits are moved onto the
strongest onset of the drum stem within 40 ms (scores are on the grid, drummers aren't). Hits are
then matched per class within 50 ms, inside the span the score covers.

Crowd-written drum parts simplify (fills, ghost notes, hi-hat openings, cymbal choice), so absolute
scores are low-ish; the numbers are for comparing models and before/after.
"""

import argparse
import json
import pathlib
import sys

import numpy as np

from score_eval import (
    ENV_HOP, HOP, SR, audio_chroma, dtw, local_fit, match, onset_env, prf, read_score, refine, scaled, score_chroma, snap, warp_fn,
)

CLASSES = ["BD", "SD", "TT", "HH", "CY"]
GM = {}
for keys, c in [((35, 36), "BD"), ((37, 38, 39, 40), "SD"), ((41, 43, 45, 47, 48, 50), "TT"), ((42, 44, 46), "HH"),
                ((49, 51, 52, 53, 55, 57, 59), "CY")]:
    for k in keys:
        GM[k] = c


def drum_track(sc):
    def sane(t):
        # some scores map the kit oddly (the kick on a tom key): a rock part has kicks and snares
        cl = [GM.get(n["pitch"]) for n in t["notes"]]
        return all(cl.count(c) >= 0.05 * len(cl) for c in ("BD", "SD"))

    tracks = [t for t in sc["tracks"] if t.get("percussion") and len(t["notes"]) >= 100 and sane(t)]
    return max(tracks, key=lambda t: len(t["notes"])) if tracks else None


def audio_ibi(data, song, work):
    p = work / "tab_ours.json"
    if p.exists():
        return float(np.median(np.diff(json.loads(p.read_text())["beats"])))
    import librosa
    y, _ = librosa.load(data / f"{song}.flac", sr=SR, mono=True)
    _, b = librosa.beat.beat_track(y=y, sr=SR, units="time")
    return float(np.median(np.diff(b)))


def prepare(song, data, work, log):
    out = work / "drumref.json"
    if out.exists():
        return json.loads(out.read_text())
    ibi = audio_ibi(data, song, work)
    coarse = 4
    ac, dur = audio_chroma(data / f"{song}.flac", HOP * coarse)
    best = None
    for path in sorted(data.glob(f"tabs/{song}--*.gp*")):
        try:
            sc = read_score(path, work)
        except RuntimeError:
            continue
        dt = drum_track(sc)
        if dt is None or not any(not t.get("percussion") and t["notes"] for t in sc["tracks"]):
            continue
        length = max(n["end"] for t in sc["tracks"] for n in t["notes"])
        score_ibi = float(np.median(np.diff(sc["beats"])))
        for f in (ibi / score_ibi * m for m in (1, 2, 0.5)):
            if not 0.6 * dur < length * f < 1.15 * dur:
                continue
            s2 = scaled(sc, f)
            c = score_chroma(s2, HOP * coarse / SR)
            for shift in range(-3, 4):
                cost, _ = dtw(np.roll(c, shift, axis=0), ac)
                if best is None or cost < best[0]:
                    best = (cost, path, shift, s2, f)
        log(f"  {path.name}: drums {len(dt['notes'])}, best so far {best[1].name if best else '-'}")
    if best is None:
        raise RuntimeError("no score with drums fits")
    cost, path, shift, sc, scale = best
    acf, _ = audio_chroma(data / f"{song}.flac", HOP)
    c = np.roll(score_chroma(sc, HOP / SR), shift, axis=0)
    cost, wp = dtw(c, acf)
    us, ua = warp_fn(wp, HOP / SR, HOP / SR)
    bar_s = [b["time"] for b in sc["bars"]]
    bar_len = np.median(np.diff(bar_s)) if len(bar_s) > 1 else 2.0
    beats = local_fit(us, ua, sc["beats"], 4 * bar_len)
    env = onset_env(data / f"{song}.flac")
    beats = refine(sc, beats, env, bar_len, reach=0.3, half_bars=4)
    beats = refine(sc, beats, env, bar_len, reach=0.08, half_bars=2)
    hits = []
    for n in drum_track(sc)["notes"]:
        cl = GM.get(n["pitch"])
        if cl:
            hits.append({"time": float(np.interp(n["time"], sc["beats"], beats)), "class": cl, "pitch": n["pitch"]})
    denv = onset_env(data / "stems6" / song / "drums.wav")
    lag = global_lag(hits, denv)
    for h in hits:
        h["time"] += lag
    moved = snap(hits, denv, reach=0.04)
    log(f"  reference {path.name} shift {shift:+d} x{scale:.2f} cost {cost:.3f}, lag {1000 * lag:+.0f} ms, "
        f"snapped median {1000 * np.median(np.abs(moved)):.0f} ms")
    ref = {"score": path.name, "cost": round(float(cost), 4), "span": [beats[0] - 0.5, beats[-1] + 0.5],
           "hits": sorted(hits, key=lambda h: h["time"])}
    out.write_text(json.dumps(ref))
    return ref


def global_lag(hits, env, reach=0.15):
    """the shift of the whole drum part that puts kick and snare on the most drum-stem onset strength"""
    fps = SR / ENV_HOP
    t = np.array([h["time"] for h in hits if h["class"] in ("BD", "SD")])
    shifts = np.arange(-reach, reach + 1e-9, 0.005)
    idx = np.clip(np.round((t[None, :] + shifts[:, None]) * fps).astype(int), 0, len(env) - 1)
    return float(shifts[int(env[idx].sum(1).argmax())])


def load_est(p):
    out = []
    for h in json.loads(p.read_text()):
        cl = h["class"] if isinstance(h.get("class"), str) else GM.get(h.get("pitch", h.get("key")))
        if cl:
            out.append((h["time"], cl))
    return sorted(out)


def dedupe(hits, tol=0.03):
    out, last = [], {}
    for t, c in hits:
        if c in last and t - last[c] < tol:
            continue
        last[c] = t
        out.append((t, c))
    return out


def evaluate(ref, est, tol=0.05):
    lo, hi = ref["span"]
    r = dedupe(sorted((h["time"], h["class"]) for h in ref["hits"]))
    e = dedupe([h for h in est if lo <= h[0] <= hi])
    res = {"all": prf(len(r), len(e), len(match(r, e, tol)))}
    for c in CLASSES:
        rc, ec = [h for h in r if h[1] == c], [h for h in e if h[1] == c]
        res[c] = prf(len(rc), len(ec), len(match(rc, ec, tol)))
        res[c]["n"] = len(rc)
    # hi-hat, ride and crash as one: scores swap them freely
    m = lambda hs: dedupe(sorted((t, "CY" if c == "HH" else c) for t, c in hs))
    res["3cl"] = prf(len(m(r)), len(m(e)), len(match(m(r), m(e), tol)))
    # kit-agnostic onsets
    ro = sorted({round(t, 2) for t, _ in r})
    eo = sorted({round(t, 2) for t, _ in e})
    res["onsets"] = prf(len(ro), len(eo), len(match([(t, 0) for t in ro], [(t, 0) for t in eo], tol)))
    return res


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data", type=pathlib.Path)
    ap.add_argument("models", nargs="+")
    ap.add_argument("--only")
    ap.add_argument("--redo", action="store_true", help="realign the references")
    a = ap.parse_args()
    log = lambda s: print(s, file=sys.stderr, flush=True)
    songs = sorted(p.stem for p in a.data.glob("*.flac"))
    if a.only:
        songs = [s for s in songs if s in a.only.split(",")]
    rows = {}
    for song in songs:
        work = a.data / "work" / song
        work.mkdir(parents=True, exist_ok=True)
        if a.redo:
            (work / "drumref.json").unlink(missing_ok=True)
        log(song)
        try:
            ref = prepare(song, a.data, work, log)
        except RuntimeError as e:
            log(f"  failed: {e}")
            continue
        for m in a.models:
            for src in ("stem", "mix"):
                p = work / f"drums_{m}_{src}.json"
                if p.exists():
                    rows[(song, m, src)] = evaluate(ref, load_est(p))
    report = {f"{s}|{m}|{src}": r for (s, m, src), r in rows.items()}
    (a.data / "drum_report.json").write_text(json.dumps(report, indent=1))
    cols = ["all", "3cl", "onsets"] + CLASSES
    print(f"{'song':20}{'model':>14}{'src':>5}" + "".join(f"{c:>8}" for c in cols))
    for (s, m, src), r in rows.items():
        print(f"{s:20}{m:>14}{src:>5}" + "".join(f"{r[c]['f']:>8}" for c in cols))
    # pooled per model and source: micro F over all songs
    print()
    for m in a.models:
        for src in ("stem", "mix"):
            rs = [r for (s, mm, ss), r in rows.items() if mm == m and ss == src]
            if not rs:
                continue
            line = f"{'TOTAL (' + str(len(rs)) + ')':20}{m:>14}{src:>5}"
            for c in cols:
                f = [x[c]["f"] for x in rs]
                line += f"{np.mean(f):>8.1f}"
            print(line)


if __name__ == "__main__":
    main()
