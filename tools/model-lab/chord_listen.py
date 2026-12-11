"""Blind listening for chord recognition: each model's chords, snapped to the song's beats the
same way (the chord covering most of each beat), played as a soft pad under the song. A wrong
chord clashes. Also writes a bar-by-bar chord sheet per version.

    uv run --with mir_eval python chord_listen.py SONG_ID TITLE OUT_DIR btc=A.lab lvc=B.lab ...
"""
import json
import random
import sys
from pathlib import Path

import mir_eval
import numpy as np
import soundfile as sf

LIB = Path.home() / "Library/Application Support/dev.prisjam.app/library"
SR = 44100


def read_lab(p):
    rows = []
    for line in Path(p).read_text().splitlines():
        if line.strip():
            s, e, c = line.split()[:3]
            rows.append((float(s), float(e), c))
    return rows


def per_beat(rows, beats):
    """The chord covering most of each beat interval."""
    out = []
    for a, b in zip(beats[:-1], beats[1:]):
        cover = {}
        for s, e, c in rows:
            o = min(b, e) - max(a, s)
            if o > 0:
                cover[c] = cover.get(c, 0) + o
        out.append(max(cover, key=cover.get) if cover else "N")
    return out


def pitches(label):
    """MIDI notes for a chord: its bass an octave or two down, the chord tones around middle C."""
    if label in ("N", "X"):
        return []
    root, bitmap, bass = mir_eval.chord.encode(label)
    if root < 0:
        return []
    tones = [60 + (root + i) % 12 for i in range(12) if bitmap[i]]
    return [36 + (root + bass) % 12] + sorted(tones)


def render(chords, beats, n):
    out = np.zeros(n, np.float32)
    t = np.arange(int(SR * 4)) / SR
    for i, c in enumerate(chords):
        a, b = int(beats[i] * SR), int(beats[i + 1] * SR)
        if b <= a or a >= n:
            continue
        b = min(b, n)
        seg = np.zeros(b - a, np.float32)
        tt = t[: b - a] if b - a <= len(t) else np.arange(b - a) / SR
        for k, m in enumerate(pitches(c)):
            f = 440 * 2 ** ((m - 69) / 12)
            amp = 0.5 if k == 0 else 0.25
            seg += amp * (np.sin(2 * np.pi * f * tt) + 0.3 * np.sin(4 * np.pi * f * tt))
        env = np.ones(b - a, np.float32)
        r = min(int(0.015 * SR), (b - a) // 2)
        if r:
            env[:r] = np.linspace(0, 1, r)
            env[-r:] = np.linspace(1, 0, r)
        out[a:b] += seg * env
    return out


def sheet(chords, beats, downbeats):
    """One line per bar: its chords, with a chord repeated on following beats shown once."""
    lines, bar, prev = [], [], None
    db = set(np.round(downbeats, 3))
    for i, c in enumerate(chords):
        if round(beats[i], 3) in db and bar:
            lines.append(" ".join(bar))
            bar = []
        bar.append(pretty(c) if c != prev else "-")
        prev = c
    if bar:
        lines.append(" ".join(bar))
    return "\n".join(f"{i + 1:>3} | {l}" for i, l in enumerate(lines))


def pretty(c):
    if c in ("N", "X"):
        return "N.C."
    root, _, q = c.partition(":")
    return root + {"": "", "maj": "", "min": "m", "7": "7", "maj7": "maj7", "min7": "m7", "sus4": "sus4", "sus2": "sus2",
                   "dim": "dim", "aug": "aug", "hdim7": "m7b5", "dim7": "dim7", "maj6": "6", "min6": "m6"}.get(q.split("/")[0], ":" + q)


def main():
    sid, title, out = sys.argv[1], sys.argv[2], Path(sys.argv[3])
    versions = dict(a.split("=", 1) for a in sys.argv[4:])
    an = json.load(open(LIB / sid / "analysis.json"))
    beats, downbeats = an["beats"], an["downbeats"]
    mix, sr = sf.read(f"/tmp/pj_gtr/{sid}.wav", dtype="float32")
    assert sr == SR
    mono_n = len(mix)
    beats = list(beats) + [min(mono_n / SR, beats[-1] + (beats[-1] - beats[-2]))]
    d = out / title
    d.mkdir(parents=True, exist_ok=True)
    names = list(versions)
    random.Random(sid).shuffle(names)
    key = []
    for letter, name in zip("ABCD", names):
        chords = per_beat(read_lab(versions[name]), beats)
        pad = render(chords, beats, mono_n)
        song_rms = np.sqrt(np.mean(mix**2)) + 1e-9
        pad *= 0.55 * song_rms / (np.sqrt(np.mean(pad**2)) + 1e-9)
        y = 0.8 * mix + pad[:, None]
        y /= max(1.0, np.abs(y).max() / 0.98)
        sf.write(d / f"和弦 {letter}.wav", y, SR, subtype="PCM_16")
        (d / f"和弦 {letter}.txt").write_text(f"{title}: version {letter}\n\n" + sheet(chords, beats, downbeats) + "\n")
        key.append(f"  和弦 {letter} = {name}")
    with open(out / "答案（听完再看）.txt", "a") as f:
        f.write(title + "\n" + "\n".join(key) + "\n")
    print("wrote", d)


if __name__ == "__main__":
    main()
