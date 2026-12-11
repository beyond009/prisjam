"""Automatic song sections from repetition, scored against SALAMI.

Spectral (Laplacian) segmentation after McFee & Ellis, "Analyzing song structure with spectral
clustering", ISMIR 2014, on the app's own beat grid and chords:

  frames   one per beat (or per bar), from Beat This! beats/downbeats (prisjam beats)
  harmony  beat-synchronous CQT chroma, plus the recognised chords (prisjam chords) as chroma
  timbre   beat-synchronous MFCC
  graph    k-nearest-neighbour recurrence on stacked harmony (diagonal-median filtered), plus
           links between neighbouring frames weighted by timbre similarity
  labels   k-means on the first k eigenvectors of the normalised Laplacian
  tidy     boundaries on downbeats, parts shorter than `min_bars` folded into a neighbour

Every step is plain linear algebra so the chosen variant can be ported to Rust.

    uv run --with librosa --with mir_eval --with scikit-learn python sections_lab.py \\
        ~/Documents/claude/data/salami
"""

import argparse
import json
import sys
from pathlib import Path

import librosa
import mir_eval
import numpy as np
import scipy.ndimage
import scipy.linalg
import scipy.signal
from sklearn.cluster import KMeans

SR = 22050
HOP = 512


# ---------- reference ----------

def load_ref(ann_dir: Path):
    for name in ("textfile1_uppercase.txt", "textfile2_uppercase.txt"):
        p = ann_dir / "parsed" / name
        if not p.exists():
            continue
        rows = []
        for line in p.read_text().splitlines():
            parts = line.split("\t")
            if len(parts) >= 2:
                rows.append((float(parts[0]), parts[1].strip()))
        rows.sort(key=lambda r: r[0])
        # repeated times (0.0 silence, 0.0 Z): keep the last label at each time
        dedup = []
        for t, lab in rows:
            if dedup and abs(dedup[-1][0] - t) < 1e-6:
                dedup[-1] = (t, lab)
            else:
                dedup.append((t, lab))
        times = [t for t, _ in dedup]
        labels = [lab for _, lab in dedup]
        if len(times) < 3:
            continue
        intervals = np.array(list(zip(times[:-1], times[1:])))
        keep = intervals[:, 1] > intervals[:, 0]
        return intervals[keep], [l for l, k in zip(labels[:-1], keep) if k]
    return None


# ---------- features ----------

PCS = {"C": 0, "C#": 1, "Db": 1, "D": 2, "D#": 3, "Eb": 3, "E": 4, "F": 5, "F#": 6, "Gb": 6, "G": 7,
       "G#": 8, "Ab": 8, "A": 9, "A#": 10, "Bb": 10, "B": 11}
QUAL = {"maj": [0, 4, 7], "min": [0, 3, 7], "7": [0, 4, 7, 10], "maj7": [0, 4, 7, 11], "min7": [0, 3, 7, 10],
        "dim": [0, 3, 6], "aug": [0, 4, 8], "sus2": [0, 2, 7], "sus4": [0, 5, 7], "sus4(b7)": [0, 5, 7, 10],
        "dim7": [0, 3, 6, 9], "hdim7": [0, 3, 6, 10], "9": [0, 4, 7, 10, 2], "maj9": [0, 4, 7, 11, 2],
        "min9": [0, 3, 7, 10, 2], "11": [0, 4, 7, 10, 5], "13": [0, 4, 7, 10, 9]}


def chord_chroma(label: str) -> np.ndarray:
    v = np.zeros(12)
    if label in ("N", "X"):
        return v
    head = label.split("/")[0]
    root, _, q = head.partition(":")
    q = q or "maj"
    r = PCS.get(root)
    if r is None:
        return v
    for i in QUAL.get(q, [0, 4, 7]):
        v[(r + i) % 12] = 1
    return v


def chords_at(lab: Path, times: np.ndarray) -> np.ndarray:
    spans = []
    for line in lab.read_text().splitlines():
        a, b, c = line.split("\t")
        spans.append((float(a), float(b), c))
    out = np.zeros((len(times), 12))
    j = 0
    for i, t in enumerate(times):
        while j < len(spans) - 1 and spans[j][1] <= t:
            j += 1
        if spans and spans[j][0] <= t < spans[j][1]:
            out[i] = chord_chroma(spans[j][2])
    return out


def features(audio: Path, feat: Path):
    y, _ = librosa.load(audio, sr=SR, mono=True)
    beats = json.loads((feat / f"{audio.stem}.beats.json").read_text())
    bt = np.asarray(beats["beats"])
    db = np.asarray(beats["downbeats"])
    frames = librosa.time_to_frames(bt, sr=SR, hop_length=HOP)
    C = np.abs(librosa.cqt(y, sr=SR, hop_length=HOP, n_bins=84, bins_per_octave=12))
    chroma = librosa.feature.chroma_cqt(C=C, sr=SR, hop_length=HOP)
    mfcc = librosa.feature.mfcc(y=y, sr=SR, hop_length=HOP, n_mfcc=14)[1:]
    n = min(C.shape[1], mfcc.shape[1])
    # beat-synchronous frames: from the start to the first beat, beat to beat, last beat to the end
    bounds = librosa.util.fix_frames(frames, x_min=0, x_max=n)
    sync = lambda X: librosa.util.sync(X[:, :n], bounds, aggregate=np.median)
    edges = librosa.frames_to_time(bounds, sr=SR, hop_length=HOP)
    edges[-1] = len(y) / SR
    starts = edges[:-1]
    chord = chords_at(feat / f"{audio.stem}.lab", (edges[:-1] + edges[1:]) / 2).T
    return dict(t=starts, end=len(y) / SR, chroma=sync(chroma), mfcc=sync(mfcc), chord=chord, downbeats=db)


# ---------- segmentation ----------

def zscore(X):
    return (X - X.mean(1, keepdims=True)) / (X.std(1, keepdims=True) + 1e-9)


def harmony_of(F, harmony):
    return {
        "chroma": lambda: F["chroma"],
        "chord": lambda: F["chord"],
        "chroma+chord": lambda: np.vstack([F["chroma"], F["chord"]]),
        "chroma+mfcc": lambda: np.vstack([zscore(F["chroma"]), zscore(F["mfcc"])]),
    }[harmony]()


def laplacian_segments(F, k, harmony="chroma", width=3, filt=7, smooth=9, rec_k=None, kmax=8):
    H = harmony_of(F, harmony)
    Hs = librosa.feature.stack_memory(H, n_steps=4, mode="edge")
    n = Hs.shape[1]
    R = librosa.segment.recurrence_matrix(Hs, width=width, mode="affinity", sym=True, k=rec_k)
    Rf = librosa.segment.path_enhance(R, filt) if filt > 1 else R
    M = F["mfcc"]
    path_d = np.sum(np.diff(M, axis=1) ** 2, axis=0)
    sigma = np.median(path_d) or 1.0
    path_sim = np.exp(-path_d / sigma)
    R_path = np.diag(path_sim, 1) + np.diag(path_sim, -1)
    deg_path = R_path.sum(1)
    deg_rec = Rf.sum(1)
    mu = deg_path.dot(deg_path + deg_rec) / np.sum((deg_path + deg_rec) ** 2)
    A = mu * Rf + (1 - mu) * R_path
    d = A.sum(1)
    d[d == 0] = 1
    L = np.eye(n) - A / np.sqrt(np.outer(d, d))
    evals, evecs = scipy.linalg.eigh(L)
    if k == "auto":
        # the largest gap among the first eigenvalues (at least 3 kinds of part)
        gaps = np.diff(evals[: kmax + 1])
        k = int(np.argmax(gaps[2:]) + 3)
    evecs = scipy.ndimage.median_filter(evecs, size=(smooth, 1))
    Cn = np.cumsum(evecs ** 2, axis=1) ** 0.5
    X = evecs[:, :k] / (Cn[:, k - 1 : k] + 1e-9)
    return KMeans(n_clusters=k, n_init=10, random_state=0).fit_predict(X)


def to_intervals(labels, F, snap_bars=True, min_bars=2, bounds=None):
    """Parts from frame labels: a new part where the label changes, or at the given boundaries
    (then two parts in a row may share a label: verse, verse)."""
    t = F["t"]
    keep_same = bounds is not None
    if bounds is None:
        bounds = [i for i in range(1, len(labels)) if labels[i] != labels[i - 1]]
    bounds = [0] + list(bounds)
    times = [t[i] for i in bounds]
    labs = [int(labels[i]) for i in bounds]
    db = F["downbeats"]
    if snap_bars and len(db) > 1:
        times = [times[0]] + [float(db[np.argmin(np.abs(db - x))]) for x in times[1:]]
    # fold parts shorter than min_bars into the part before
    bar = np.median(np.diff(db)) if len(db) > 1 else 2.0
    out_t, out_l = [], []
    for x, l in zip(times, labs):
        if out_t and (x - out_t[-1] < min_bars * bar - 0.1):
            continue
        if out_l and out_l[-1] == l and not keep_same:
            continue
        out_t.append(x)
        out_l.append(l)
    out_t[0] = 0.0
    out_t.append(F["end"])
    iv = np.array(list(zip(out_t[:-1], out_t[1:])))
    keep = iv[:, 1] > iv[:, 0]
    return iv[keep], [str(l) for l, k in zip(out_l, keep) if k]


def novelty_bounds(F, harmony="chroma+mfcc", half=16, min_gap=8):
    """Foote: a checkerboard kernel along the diagonal of the self-similarity matrix; peaks are
    changes from one kind of music to another."""
    X = harmony_of(F, harmony)
    X = librosa.feature.stack_memory(X, n_steps=2, mode="edge")
    Xn = X / (np.linalg.norm(X, axis=0, keepdims=True) + 1e-9)
    S = Xn.T @ Xn
    n = S.shape[0]
    g = scipy.signal.windows.gaussian(2 * half, half / 2)
    K = np.outer(g, g) * np.outer(np.r_[-np.ones(half), np.ones(half)], np.r_[-np.ones(half), np.ones(half)])
    Sp = np.pad(S, half, mode="edge")
    nov = np.array([np.sum(Sp[i : i + 2 * half, i : i + 2 * half] * K) for i in range(n)])
    nov = np.maximum(nov, 0)
    nov /= nov.max() + 1e-9
    # peaks above a moving median, at least min_gap frames apart
    thr = scipy.ndimage.median_filter(nov, size=2 * half + 1) + 0.05
    peaks = [i for i in range(1, n - 1) if nov[i] >= nov[i - 1] and nov[i] > nov[i + 1] and nov[i] > thr[i]]
    chosen = []
    for i in sorted(peaks, key=lambda i: -nov[i]):
        if all(abs(i - j) >= min_gap for j in chosen):
            chosen.append(i)
    return sorted(chosen)


def bounds_with_labels(bounds, labels):
    """Frame labels from a fixed set of boundaries: each part takes the commonest cluster in it."""
    out = np.empty_like(labels)
    edges = [0] + list(bounds) + [len(labels)]
    for a, b in zip(edges[:-1], edges[1:]):
        out[a:b] = np.bincount(labels[a:b]).argmax()
    return out


def every_n_bars(F, n=8):
    db = F["downbeats"]
    times = [0.0] + list(db[n::n]) + [F["end"]]
    iv = np.array(list(zip(times[:-1], times[1:])))
    return iv, [str(i) for i in range(len(iv))]


# ---------- scoring ----------

def score(ref, est):
    (ri, rl), (ei, el) = ref, est
    ri, rl = mir_eval.util.adjust_intervals(ri, rl, t_min=0.0)
    ei, el = mir_eval.util.adjust_intervals(ei, el, t_min=0.0, t_max=ri[-1, 1])
    _, _, f05 = mir_eval.segment.detection(ri, ei, window=0.5, trim=True)
    _, _, f3 = mir_eval.segment.detection(ri, ei, window=3.0, trim=True)
    _, _, pf = mir_eval.segment.pairwise(ri, rl, ei, el)
    so, su, sf = mir_eval.segment.nce(ri, rl, ei, el)
    return np.array([f05, f3, pf, sf])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("root", type=Path, help="data/salami (audio/, feat/, salami-data-public-master/)")
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--est", action="append", default=[], metavar="NAME=DIR",
                    help="also score <DIR>/<id>.sections (start end label per line), e.g. from prisjam sections")
    ap.add_argument("--only-est", action="store_true", help="skip the Python variants except the baseline and the chosen one")
    args = ap.parse_args()
    ann = args.root / "salami-data-public-master" / "annotations"
    feat = args.root / "feat"
    cache = args.root / "cache"
    cache.mkdir(exist_ok=True)
    files = sorted(p for p in (args.root / "audio").glob("*.mp3")
                   if (feat / f"{p.stem}.beats.json").exists() and (feat / f"{p.stem}.lab").exists())
    if args.limit:
        files = files[: args.limit]

    variants = {
        "every 8 bars": None,
        "nov24 gap8 k5": dict(harmony="chroma+mfcc", k=5, novelty="chroma+mfcc", half=24),
        "nov24 gap16 k5": dict(harmony="chroma+mfcc", k=5, novelty="chroma+mfcc", half=24, gap=16),
        "nov32 gap8 k5": dict(harmony="chroma+mfcc", k=5, novelty="chroma+mfcc", half=32),
        "nov32 gap16 k5": dict(harmony="chroma+mfcc", k=5, novelty="chroma+mfcc", half=32, gap=16),
        "nov32 gap16 k4": dict(harmony="chroma+mfcc", k=4, novelty="chroma+mfcc", half=32, gap=16),
        "nov48 gap16 k5": dict(harmony="chroma+mfcc", k=5, novelty="chroma+mfcc", half=48, gap=16),
    }
    if args.only_est:
        variants = {k: v for k, v in variants.items() if v is None or k == "nov32 gap16 k5"}
    ests = dict(e.split("=", 1) for e in args.est)
    totals = {v: [] for v in [*variants, *ests]}
    for i, audio in enumerate(files):
        ref = load_ref(ann / audio.stem)
        if ref is None:
            continue
        cp = cache / f"{audio.stem}.npz"
        if cp.exists():
            z = np.load(cp)
            F = {k: z[k] for k in z.files}
            F["end"] = float(F["end"])
        else:
            F = features(audio, feat)
            np.savez(cp, **F)
        if len(F["t"]) < 32:
            continue
        for name, v in variants.items():
            if v is None:
                est = every_n_bars(F)
            else:
                v = dict(v)
                k = v.pop("k")
                snap = v.pop("snap", True)
                min_bars = v.pop("min_bars", 2)
                nov = v.pop("novelty", None)
                half = v.pop("half", 16)
                gap = v.pop("gap", 8)
                labels = laplacian_segments(F, k, **v)
                bounds = None
                if nov:
                    bounds = novelty_bounds(F, nov, half=half, min_gap=gap)
                    labels = bounds_with_labels(bounds, labels)
                est = to_intervals(labels, F, snap_bars=snap, min_bars=min_bars, bounds=bounds)
            totals[name].append(score(ref, est))
        for name, d in ests.items():
            rows = [l.split("\t") for l in (Path(d) / f"{audio.stem}.sections").read_text().splitlines()]
            iv = np.array([[float(a), float(b)] for a, b, _ in rows])
            totals[name].append(score(ref, (iv, [l for _, _, l in rows])))
        if (i + 1) % 20 == 0:
            print(f"{i + 1}/{len(files)}", file=sys.stderr)

    print(f"{len(totals['every 8 bars'])} songs; mean over songs")
    print(f"{'variant':22s}  {'bound F@0.5s':>12s}  {'bound F@3s':>10s}  {'pairwise F':>10s}  {'NCE F':>6s}")
    for name, rows in totals.items():
        m = np.mean(rows, axis=0) * 100
        print(f"{name:22s}  {m[0]:12.1f}  {m[1]:10.1f}  {m[2]:10.1f}  {m[3]:6.1f}")


if __name__ == "__main__":
    main()
