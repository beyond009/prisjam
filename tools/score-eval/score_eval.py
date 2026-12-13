"""Compare Prisjam's tablature of real recordings with published Guitar Pro scores.

    uv run --with librosa --with soundfile python score_eval.py DATA_DIR [--only id,id] [--redo]

DATA_DIR holds <id>.flac (the recording), stems/<id>/guitar.wav (as `prisjam roformer` writes it with
guitar_becruily) and tabs/<id>--<version>.gp* (one or more scores of the song). Work goes to
DATA_DIR/work/<id>/, the summary to DATA_DIR/report.json and stdout.

For each song:
 1. every score is read (gp2json.mjs, repeats unfolded) and aligned to the recording by chroma DTW,
    trying transpositions of -3..+3 semitones (tabs in E for songs played in Eb); the score that
    aligns best is the reference. Its bars and beats are then mapped to the recording with a local
    straight-line fit of the DTW path, so a beat lands where the band's steady tempo puts it.
 2. the reference's guitar parts (all tracks that aren't drums, bass, keys or voice) are the truth.
 3. scored stage by stage:
    - notes: Basic Pitch on the guitar stem (as the app), and on the mix for comparison: note
      onset within 50 ms with the right pitch / the right pitch class / any pitch (onsets)
    - beats: our beats and bar lines against the reference's (70 ms)
    - written: the tab as written (each note at its grid time), onset within 50 ms + pitch, with
      our beats and with the reference's; with the reference's also on the exact grid tick
    - strings: notes written on the same string and fret as the reference
"""

import argparse
import json
import pathlib
import subprocess
import sys

import librosa
import numpy as np

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
PRISJAM = REPO.parent / "release" / "prisjam" if (REPO.parent / "release").exists() else REPO / "target/release/prisjam"
SR = 22050
HOP = 1024
FPS = SR / HOP


def run(cmd, **kw):
    r = subprocess.run([str(c) for c in cmd], capture_output=True, text=True, cwd=REPO, **kw)
    if r.returncode:
        raise RuntimeError(f"{cmd[0]} failed: {r.stderr[-2000:]}")
    return r.stderr


# ---- reading scores -------------------------------------------------------------------------

def read_score(path, work):
    out = work / (path.stem.split("--")[-1] + ".json")
    if not out.exists():
        run(["node", HERE / "gp2json.mjs", path, out])
    return json.loads(out.read_text())


def kind(track):
    """guitar, bass or other (drums, keys, voice: no strings or a percussion staff)"""
    name = (track["name"] or "").lower()
    t = track["tuning"]
    prog = track.get("program")
    if any(w in name for w in ("vocal", "voice", "vox", "voz", "sing", "axl", "melody")):
        return "other"
    # the General MIDI sound says it best: 24-31 guitars, 32-39 basses (names are often players')
    if prog is not None and not track.get("percussion") and t:
        if 24 <= prog <= 31:
            return "bass" if "bass" in name else "guitar"
        if 32 <= prog <= 39:
            return "bass"
        return "other"
    if track.get("percussion") or not t or any(w in name for w in ("drum", "perc", "vocal", "voice", "vox", "voz", "sing", "lead vo", "key", "piano", "organ", "synth")):
        return "other"
    if "bass" in name or min(t) < 36 or len(t) <= 4 and min(t) < 45:
        return "bass"
    return "guitar"


def score_chroma(score, frame):
    """chroma of every pitched track, frames of `frame` seconds of score time"""
    end = max((n["end"] for t in score["tracks"] for n in t["notes"]), default=0) + 1
    c = np.zeros((12, int(end / frame) + 1))
    for t in score["tracks"]:
        if kind(t) == "other" and not t["tuning"]:
            continue  # drums
        if t.get("percussion"):
            continue
        for n in t["notes"]:
            if n.get("dead"):
                continue
            a, b = int(n["time"] / frame), max(int(n["time"] / frame) + 1, int(min(n["end"], n["time"] + 2) / frame))
            c[n["pitch"] % 12, a:b] += 1.0
    return c


def audio_chroma(path, hop):
    y, _ = librosa.load(path, sr=SR, mono=True)
    return librosa.feature.chroma_cqt(y=y, sr=SR, hop_length=hop), len(y) / SR


def dtw(score_c, audio_c):
    """cost per step and path [(score frame, audio frame)], the score matched inside the audio"""
    eps = 1e-6
    # steps that keep the tempo ratio between 1/2 and 2: with free horizontal steps a whole score
    # can sit on a few seconds of audio
    steps = np.array([[1, 1], [2, 1], [1, 2]])
    D, wp = librosa.sequence.dtw(
        X=score_c + eps, Y=audio_c + eps, metric="cosine", subseq=True, step_sizes_sigma=steps,
        weights_add=np.zeros(3), weights_mul=np.ones(3),
    )
    wp = wp[::-1]
    return D[-1, wp[-1, 1]] / len(wp), wp


def warp_fn(wp, frame_s, frame_a):
    """score seconds -> audio seconds, from the path, monotone"""
    s = wp[:, 0] * frame_s
    a = wp[:, 1] * frame_a
    # one audio time per score frame: the mean
    us, inv = np.unique(s, return_inverse=True)
    ua = np.bincount(inv, weights=a) / np.bincount(inv)
    ua = np.maximum.accumulate(ua)
    return us, ua


def local_fit(us, ua, times, half):
    """each score time mapped by a straight line through the path within +-half seconds"""
    out = []
    for t in times:
        m = (us > t - half) & (us < t + half)
        if m.sum() < 4:
            out.append(float(np.interp(t, us, ua)))
            continue
        x, y = us[m], ua[m]
        for _ in range(2):  # drop the worst points once: path stairs at held chords
            k = np.polyfit(x, y, 1)
            r = np.abs(y - np.polyval(k, x))
            keep = r <= max(np.percentile(r, 80), 1e-3)
            x, y = x[keep], y[keep]
        out.append(float(np.polyval(k, t)))
    return out


ENV_HOP = 256


def onset_env(audio):
    y, _ = librosa.load(audio, sr=SR, mono=True)
    env = librosa.onset.onset_strength(y=y, sr=SR, hop_length=ENV_HOP)
    return env / (np.percentile(env, 99) + 1e-9)


def snap(notes, env, reach=0.06, floor=0.1):
    """each chord or note onto the strongest onset of the guitar stem within +-reach s: players
    don't play on the grid, and the score's times come from the grid"""
    fps = SR / ENV_HOP
    groups = {}
    for n in notes:
        groups.setdefault(round(n["time"], 2), []).append(n)
    moved = []
    for t, ns in groups.items():
        lo, hi = max(int((t - reach) * fps), 1), min(int((t + reach) * fps), len(env) - 2)
        if hi <= lo:
            continue
        k = lo + int(np.argmax(env[lo:hi + 1]))
        if env[k] >= floor and env[k] >= env[k - 1] and env[k] >= env[k + 1]:
            for n in ns:
                moved.append(k / fps - n["time"])
                n["time"] = k / fps
    return moved


def refine(sc, beats, env, bar_len, reach, half_bars):
    """move the mapped beats onto the recording's onsets: around every bar, the shift (within
    +-reach s) that puts the score's note onsets on the most onset strength. Kick and snare count
    most: they tell the beat from the off-beat where the guitar plays straight eighths."""
    fps = SR / ENV_HOP
    sb = np.array(sc["beats"])
    weight = {}
    for t in sc["tracks"]:
        for n in t["notes"]:
            w = (3.0 if n["pitch"] in (35, 36, 38, 40) else 1.0) if t.get("percussion") else 0.5
            k = round(n["time"], 3)
            weight[k] = max(weight.get(k, 0), w)
    onset_s = np.array(sorted(weight))
    wts = np.array([weight[k] for k in onset_s])
    onset_a = np.interp(onset_s, sb, beats)
    shifts = np.arange(-reach, reach + 1e-9, 0.005)
    bar_s = np.array([b["time"] for b in sc["bars"]])
    best = []
    for k, t0 in enumerate(bar_s):
        lo = bar_s[max(k - half_bars, 0)]
        hi = bar_s[k + half_bars + 1] if k + half_bars + 1 < len(bar_s) else bar_s[-1] + bar_len
        m = (onset_s >= lo) & (onset_s < hi)
        if m.sum() < 4:
            best.append(np.nan)
            continue
        idx = np.round((onset_a[m][None, :] + shifts[:, None]) * fps).astype(int)
        idx = np.clip(idx, 0, len(env) - 1)
        # a little spread: onset strength peaks a frame or two after the attack
        hit = np.maximum(env[idx], np.maximum(env[np.clip(idx + 1, 0, len(env) - 1)], env[np.clip(idx - 1, 0, len(env) - 1)]))
        sc_ = (hit * wts[m][None, :]).sum(1)
        best.append(shifts[int(sc_.argmax())])
    best = np.array(best)
    ok = ~np.isnan(best)
    if not ok.any():
        return beats
    best = np.interp(np.arange(len(best)), np.flatnonzero(ok), best[ok])
    # median over 5 bars: one bar's shift can jump to a neighbouring hit
    pad = np.pad(best, 2, mode="edge")
    best = np.array([np.median(pad[i:i + 5]) for i in range(len(best))])
    return list(np.array(beats) + np.interp(sb, bar_s, best))


# ---- matching -------------------------------------------------------------------------------

def match(ref, est, tol, key=lambda n: n[1]):
    """greedy one-to-one match of (time, pitch) by distance; returns pairs of indices"""
    pairs = []
    order = sorted(
        ((abs(r[0] - e[0]), i, j) for i, r in enumerate(ref) for j, e in enumerate(est) if abs(r[0] - e[0]) <= tol and key(r) == key(e)),
    ) if len(ref) * len(est) < 4e6 else None
    if order is None:  # windowed for long lists
        est_t = np.array([e[0] for e in est])
        order = []
        for i, r in enumerate(ref):
            lo, hi = np.searchsorted(est_t, [r[0] - tol, r[0] + tol + 1e-9])
            order += [(abs(r[0] - est[j][0]), i, j) for j in range(lo, hi) if key(r) == key(est[j])]
        order.sort()
    used_r, used_e = set(), set()
    for _, i, j in order:
        if i not in used_r and j not in used_e:
            used_r.add(i)
            used_e.add(j)
            pairs.append((i, j))
    return pairs


def prf(n_ref, n_est, n_match):
    p = n_match / n_est if n_est else 0
    r = n_match / n_ref if n_ref else 0
    return {"p": round(100 * p, 1), "r": round(100 * r, 1), "f": round(200 * p * r / (p + r), 1) if p + r else 0}


def dedupe(notes, tol=0.03):
    """(time, pitch) without doubles (double-tracked guitars)"""
    out = []
    last = {}
    for t, p in sorted(notes):
        if p in last and t - last[p] < tol:
            continue
        last[p] = t
        out.append((t, p))
    return out


def onsets(notes, tol=0.03):
    ts = sorted(t for t, _ in notes)
    out = []
    for t in ts:
        if not out or t - out[-1] > tol:
            out.append(t)
    return [(t, 0) for t in out]


def note_scores(ref, est, tol=0.05):
    ref, est = dedupe(ref), dedupe(est)
    exact = len(match(ref, est, tol))
    pc = len(match(ref, est, tol, key=lambda n: n[1] % 12))
    ro, eo = onsets(ref), onsets(est)
    on = len(match(ro, eo, tol))
    return {"pitch": prf(len(ref), len(est), exact), "pitchClass": prf(len(ref), len(est), pc), "onsets": prf(len(ro), len(eo), on)}


# ---- one song -------------------------------------------------------------------------------

def scaled(sc, f):
    """the score played f times slower (tabs often carry a wrong tempo)"""
    out = dict(sc)
    out["beats"] = [t * f for t in sc["beats"]]
    out["bars"] = [dict(b, time=b["time"] * f) for b in sc["bars"]]
    out["tracks"] = [dict(t, notes=[dict(n, time=n["time"] * f, end=n["end"] * f) for n in t["notes"]]) for t in sc["tracks"]]
    return out


def prepare(song, data, work, log, audio_ibi):
    """choose and align the reference; writes ref.json and refbeats.json. audio_ibi, the median beat
    of our beat tracker, only sets the scale the scores are tried at (x1, x2, x1/2 of it)"""
    if (work / "ref.json").exists():
        return json.loads((work / "ref.json").read_text())
    tabs = sorted(data.glob(f"tabs/{song}--*.gp*"))
    if not tabs:
        raise RuntimeError("no score")
    coarse = 4
    ac, dur = audio_chroma(data / f"{song}.flac", HOP * coarse)
    best = None
    for path in tabs:
        try:
            sc = read_score(path, work)
        except RuntimeError as e:
            log(f"  {path.name}: unreadable ({str(e)[-200:]})")
            continue
        guitars = [t for t in sc["tracks"] if kind(t) == "guitar" and t["notes"]]
        if not guitars:
            log(f"  {path.name}: no guitar part")
            continue
        length = max(n["end"] for t in sc["tracks"] for n in t["notes"])
        score_ibi = float(np.median(np.diff(sc["beats"])))
        tried = []
        for f in (audio_ibi / score_ibi * m for m in (1, 2, 0.5)):
            # the whole song: not a riff, not twice through
            if not 0.6 * dur < length * f < 1.15 * dur:
                continue
            s2 = scaled(sc, f)
            c = score_chroma(s2, HOP * coarse / SR)
            for shift in range(-3, 4):
                cost, _ = dtw(np.roll(c, shift, axis=0), ac)
                if best is None or cost < best[0]:
                    best = (cost, path, shift, s2, f)
            tried.append(f"x{f:.2f}")
        if not tried:
            log(f"  {path.name}: {length:.0f}s of score at {60 / score_ibi:.0f} bpm doesn't fit {dur:.0f}s at {60 / audio_ibi:.0f}, skipped")
            continue
        log(f"  {path.name}: {len(guitars)} guitar tracks, {length:.0f}s ({' '.join(tried)}), best so far {best[1].name} {best[2]:+d} x{best[4]:.2f} ({best[0]:.3f})")
    if best is None:
        raise RuntimeError("no usable score")
    cost, path, shift, sc, scale = best
    # fine alignment of the chosen score
    acf, _ = audio_chroma(data / f"{song}.flac", HOP)
    c = np.roll(score_chroma(sc, HOP / SR), shift, axis=0)
    cost, wp = dtw(c, acf)
    us, ua = warp_fn(wp, HOP / SR, HOP / SR)
    bar_s = [b["time"] for b in sc["bars"]]
    bar_len = np.median(np.diff(bar_s)) if len(bar_s) > 1 else 2.0
    beats = local_fit(us, ua, sc["beats"], 4 * bar_len)
    env = onset_env(data / f"{song}.flac")
    # wide first (a section the DTW put off by more than an eighth), then close
    beats = refine(sc, beats, env, bar_len, reach=0.3, half_bars=4)
    beats = refine(sc, beats, env, bar_len, reach=0.08, half_bars=2)
    bars = [float(np.interp(t, sc["beats"], beats)) for t in bar_s]

    def to_audio(t):
        return float(np.interp(t, sc["beats"], beats)) if sc["beats"] else float(np.interp(t, us, ua))

    guitar = []
    for t in sc["tracks"]:
        if kind(t) != "guitar":
            continue
        for n in t["notes"]:
            if n.get("dead"):
                continue
            # beat position: index in the score's beats + fraction
            k = int(np.searchsorted(sc["beats"], n["time"] + 1e-6)) - 1
            k = max(k, 0)
            nxt = sc["beats"][k + 1] if k + 1 < len(sc["beats"]) else sc["beats"][k] + 0.5
            frac = (n["time"] - sc["beats"][k]) / (nxt - sc["beats"][k])
            guitar.append({
                "time": to_audio(n["time"]), "pitch": n["pitch"] + shift, "string": n["string"], "fret": n["fret"],
                "track": t["name"], "beat": k + frac,
            })
    snap(guitar, onset_env(data / "stems" / song / "guitar.wav"))
    nums = [b["num"] for b in sc["bars"]]
    per_bar = max(set(nums), key=nums.count)
    ref = {
        "score": path.name, "shift": shift, "scale": round(scale, 3), "cost": round(float(cost), 4), "title": sc.get("title"),
        "tracks": [f"{t['name']} ({kind(t)}, {len(t['notes'])})" for t in sc["tracks"]],
        "beats": beats, "bars": bars, "perBar": per_bar, "guitar": sorted(guitar, key=lambda n: n["time"]),
    }
    (work / "ref.json").write_text(json.dumps(ref))
    (work / "refbeats.json").write_text(json.dumps({"beats": beats, "downbeats": bars, "perBar": per_bar}))
    return ref


def refbeats(work):
    if not (work / "tab_ref.json").exists():
        stem = work.parent.parent / "stems" / work.name / "guitar.wav"
        run([PRISJAM, "tab", stem, work / "refbeats.gp5", "--beats-json", work / "refbeats.json", "--notes", work / "notes_stem.json",
             "--json", work / "tab_ref.json"])


def ours(song, data, work, log):
    stem = data / "stems" / song / "guitar.wav"
    mix = data / f"{song}.flac"
    m = REPO / "models"
    for src, name in [(stem, "notes_stem.json"), (mix, "notes_mix.json")]:
        if not (work / name).exists():
            run([PRISJAM, "notes", src, work / name, "--as", "guitar", "--model", m / "basic_pitch.onnx"])
    if not (work / "tab_ours.json").exists():
        run([PRISJAM, "tab", stem, work / "ours.gp5", "--beats", mix, "--notes", work / "notes_stem.json", "--json", work / "tab_ours.json",
             "--beat-model", m / "beat_this.onnx"])


def written(tab):
    """(time, pitch, tick, string, fret) of every written note"""
    out = []
    for e in tab["tracks"][0]["events"]:
        for n, p in zip(e["notes"], e["pitches"]):
            out.append((e["time"], p, e["tick"], n["string"], n["fret"]))
    return out


def evaluate(song, data, work, ref):
    truth = [(n["time"], n["pitch"]) for n in ref["guitar"]]
    res = {"score": ref["score"], "shift": ref["shift"], "alignCost": ref["cost"]}
    for name in ("stem", "mix"):
        notes = json.loads((work / f"notes_{name}.json").read_text())
        res[f"notes_{name}"] = note_scores(truth, [(n["start"], n["pitch"]) for n in notes])

    tab_o = json.loads((work / "tab_ours.json").read_text())
    tab_r = json.loads((work / "tab_ref.json").read_text())
    # beats, inside the span the score covers
    lo, hi = ref["beats"][0] - 0.5, ref["beats"][-1] + 0.5
    ob = [(t, 0) for t in tab_o["beats"] if lo <= t <= hi]
    rb = [(t, 0) for t in ref["beats"]]
    res["beats"] = prf(len(rb), len(ob), len(match(rb, ob, 0.07)))
    ibi_o, ibi_r = np.median(np.diff([t for t, _ in ob])), np.median(np.diff(ref["beats"]))
    res["tempoRatio"] = round(float(ibi_r / ibi_o), 2)
    obars = [(tab_o["beats"][i], 0) for i in tab_o["bars"] if i < len(tab_o["beats"]) and lo <= tab_o["beats"][i] <= hi]
    rbars = [(t, 0) for t in ref["bars"]]
    res["bars"] = prf(len(rbars), len(obars), len(match(rbars, obars, 0.07)))

    for name, tab in (("written_ours", tab_o), ("written_refbeats", tab_r)):
        w = written(tab)
        res[name] = note_scores(truth, [(t, p) for t, p, *_ in w])
    # exact grid ticks with the reference's beats: the score's beat position vs ours
    w = written(tab_r)
    tpb = tab_r["ticksPerBeat"]
    rt = dedupe([(round(n["beat"] * tpb), n["pitch"]) for n in ref["guitar"]], tol=0.5)
    et = dedupe([(tick, p) for _, p, tick, *_ in w], tol=0.5)
    res["ticks_refbeats"] = {
        "pitch": prf(len(rt), len(et), len(match(rt, et, 0))),
        "onsets": prf(len(onsets(rt, 0.5)), len(onsets(et, 0.5)), len(match(onsets(rt, 0.5), onsets(et, 0.5), 0))),
    }
    # strings, of notes matched on time and pitch
    rs = [(n["time"], n["pitch"], n["string"], n["fret"]) for n in ref["guitar"]]
    es = [(t, p, s, f) for t, p, _, s, f in w]
    pairs = match(rs, es, 0.05)
    same = sum(1 for i, j in pairs if rs[i][2] == es[j][2])
    res["sameString"] = round(100 * same / len(pairs), 1) if pairs else None
    return res


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data", type=pathlib.Path)
    ap.add_argument("--only")
    ap.add_argument("--redo", action="store_true", help="realign and rescore (keeps notes)")
    a = ap.parse_args()
    songs = sorted(p.stem for p in a.data.glob("*.flac"))
    if a.only:
        songs = [s for s in songs if s in a.only.split(",")]
    report = {}
    rp = a.data / "report.json"
    if rp.exists():
        report = json.loads(rp.read_text())
    for song in songs:
        work = a.data / "work" / song
        work.mkdir(parents=True, exist_ok=True)
        if a.redo:
            for f in ("ref.json", "refbeats.json", "tab_ours.json", "tab_ref.json"):
                (work / f).unlink(missing_ok=True)
        log = lambda s: print(s, file=sys.stderr, flush=True)
        log(song)
        try:
            ours(song, a.data, work, log)
            ibi = float(np.median(np.diff(json.loads((work / "tab_ours.json").read_text())["beats"])))
            ref = prepare(song, a.data, work, log, ibi)
            log(f"  reference {ref['score']} shift {ref['shift']:+d} x{ref['scale']} cost {ref['cost']}: {', '.join(ref['tracks'])}")
            refbeats(work)
            report[song] = evaluate(song, a.data, work, ref)
        except Exception as e:  # noqa: BLE001
            log(f"  failed: {e}")
            continue
        rp.write_text(json.dumps(report, indent=1))
    table(report)


def table(report):
    cols = [
        ("notes stem", lambda r: r["notes_stem"]["pitch"]["f"]),
        ("notes mix", lambda r: r["notes_mix"]["pitch"]["f"]),
        ("onsets stem", lambda r: r["notes_stem"]["onsets"]["f"]),
        ("beats", lambda r: r["beats"]["f"]),
        ("tempo", lambda r: r["tempoRatio"]),
        ("bars", lambda r: r["bars"]["f"]),
        ("written ours", lambda r: r["written_ours"]["pitch"]["f"]),
        ("written ref", lambda r: r["written_refbeats"]["pitch"]["f"]),
        ("ticks ref", lambda r: r["ticks_refbeats"]["pitch"]["f"]),
        ("string", lambda r: r["sameString"]),
    ]
    print(f"{'song':20}" + "".join(f"{c:>13}" for c, _ in cols))
    for s, r in report.items():
        print(f"{s:20}" + "".join(f"{f(r)!s:>13}" for _, f in cols))


if __name__ == "__main__":
    main()
