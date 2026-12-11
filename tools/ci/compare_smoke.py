"""Compares the smoke-test outputs of two platforms (or devices) run on the same synthetic song,
and checks each against what make_test_song.py wrote: 120 BPM, chords C - G - Am - F, one per bar.
Standard library only.

    python compare_smoke.py A_DIR [B_DIR] [--min-snr DB]

Each directory holds what the CI smoke step writes: stems/*.wav, beats/beats.json, chords.lab,
and notes.json (checked when present).
With one directory only the ground-truth checks run. Exits 1 if any check fails.
"""

import json
import math
import struct
import sys
from pathlib import Path

BEAT = 0.5  # seconds, 120 BPM
BAR = 4 * BEAT
CHORDS = ["C", "G", "A:min", "F"]  # one per bar, repeating
BASS = [36, 43, 45, 41]  # the bass plays the root on every beat

failures = []


def check(ok, what):
    print(("  ok    " if ok else "  FAIL  ") + what)
    if not ok:
        failures.append(what)


def read_wav(path):
    """Float32 or 16-bit PCM WAV -> list of interleaved samples, channel count."""
    data = path.read_bytes()
    assert data[:4] == b"RIFF" and data[8:12] == b"WAVE", f"{path}: not a WAV"
    i, fmt, ch, bits = 12, None, None, None
    while i + 8 <= len(data):
        cid, size = data[i : i + 4], struct.unpack_from("<I", data, i + 4)[0]
        body = data[i + 8 : i + 8 + size]
        if cid == b"fmt ":
            fmt, ch, _, _, _, bits = struct.unpack_from("<HHIIHH", body)
            if fmt == 0xFFFE:  # WAVE_FORMAT_EXTENSIBLE: the real tag starts the subformat GUID
                fmt = struct.unpack_from("<H", body, 24)[0]
        elif cid == b"data":
            if fmt == 3 and bits == 32:
                return struct.unpack(f"<{size // 4}f", body), ch
            if fmt == 1 and bits == 16:
                return [x / 32768 for x in struct.unpack(f"<{size // 2}h", body)], ch
            raise ValueError(f"{path}: unsupported WAV format {fmt}/{bits} bit")
        i += 8 + size + (size & 1)
    raise ValueError(f"{path}: no data chunk")


def snr_db(ref, test):
    n = min(len(ref), len(test))
    sig = sum(x * x for x in ref[:n])
    err = sum((x - y) ** 2 for x, y in zip(ref[:n], test[:n]))
    if err == 0:
        return math.inf
    return 10 * math.log10(max(sig, 1e-20) / err)


def read_lab(path):
    spans = []
    for line in path.read_text().splitlines():
        parts = line.split()
        if len(parts) >= 3:
            spans.append((float(parts[0]), float(parts[1]), parts[2]))
    return spans


def label_at(spans, t):
    for s, e, label in spans:
        if s <= t < e:
            return label
    return None


def root_quality(label):
    """'C' and 'C:maj' are the same chord; 'A:min7' counts as A:min here."""
    if label is None:
        return None
    root, _, q = label.partition(":")
    q = q.split("/")[0]
    return root + (":min" if q.startswith("min") else "")


def truth(d):
    print(f"{d}: against the synthetic song")
    beats = json.loads((d / "beats/beats.json").read_text())
    b = beats["beats"]
    ibi = sorted(y - x for x, y in zip(b, b[1:]))
    median = ibi[len(ibi) // 2] if ibi else 0
    check(abs(median - BEAT) < 0.02, f"median beat interval {median:.3f} s (expected {BEAT})")
    end = b[-1] if b else 0
    # every bar, sampled mid-bar after the first bar (the model needs a little context)
    spans = read_lab(d / "chords.lab")
    bars = int(end // BAR)
    hits = sum(root_quality(label_at(spans, k * BAR + BAR / 2)) == CHORDS[k % 4] for k in range(1, bars))
    check(bars > 1 and hits >= 0.8 * (bars - 1), f"{hits}/{bars - 1} bars have the written chord")
    stems = sorted((d / "stems").glob("*.wav"))
    check(len(stems) >= 4, f"{len(stems)} stems written")
    if (d / "notes.json").exists():
        notes = json.loads((d / "notes.json").read_text())
        # beats after the first bar whose bass root has a note starting within 60 ms of it
        beats = [k * BEAT for k in range(4, int(end / BEAT))]
        hit = sum(
            any(n["pitch"] == BASS[int(t // BAR) % 4] and abs(n["start"] - t) < 0.06 for n in notes) for t in beats
        )
        check(beats and hit >= 0.7 * len(beats), f"{hit}/{len(beats)} beats have the bass root as a note")


def compare(a, b, min_snr):
    print(f"{b} against {a}")
    for sa in sorted((a / "stems").glob("*.wav")):
        sb = b / "stems" / sa.name
        if not sb.exists():
            check(False, f"stem {sa.name} missing")
            continue
        (xa, ca), (xb, cb) = read_wav(sa), read_wav(sb)
        if ca != cb or abs(len(xa) - len(xb)) > ca:
            check(False, f"stem {sa.stem}: {ca} ch x {len(xa) // ca} vs {cb} ch x {len(xb) // cb}")
            continue
        # a near-silent stem (piano on a song without one) makes SNR meaningless: compare against the mix level
        energy = sum(x * x for x in xa) / max(len(xa), 1)
        snr = snr_db(xa, xb)
        if energy < 1e-7:
            err = sum((x - y) ** 2 for x, y in zip(xa, xb)) / max(len(xa), 1)
            check(err < 1e-9, f"stem {sa.stem} (near silent): mean squared difference {err:.1e}")
        else:
            check(snr >= min_snr, f"stem {sa.stem}: {snr:.1f} dB")

    ba = json.loads((a / "beats/beats.json").read_text())
    bb = json.loads((b / "beats/beats.json").read_text())
    for kind in ("beats", "downbeats"):
        x, y = ba[kind], bb[kind]
        if len(x) != len(y):
            check(False, f"{kind}: {len(x)} vs {len(y)}")
        else:
            worst = max((abs(p - q) for p, q in zip(x, y)), default=0)
            check(worst <= 0.021, f"{kind}: {len(x)}, largest difference {worst * 1000:.0f} ms")

    if (a / "notes.json").exists() and (b / "notes.json").exists():
        na = json.loads((a / "notes.json").read_text())
        nb = json.loads((b / "notes.json").read_text())
        key = lambda n: (round(n["start"], 2), n["pitch"])
        sa, sb = {key(n) for n in na}, {key(n) for n in nb}
        same = len(sa & sb) / max(len(sa | sb), 1)
        check(same >= 0.95, f"notes: {len(na)} vs {len(nb)}, {same:.1%} the same (start to 10 ms, pitch)")

    la, lb = read_lab(a / "chords.lab"), read_lab(b / "chords.lab")
    end = max((e for _, e, _ in la), default=0)
    steps = [i * 0.05 for i in range(int(end / 0.05))]
    same = sum(label_at(la, t) == label_at(lb, t) for t in steps)
    agree = same / len(steps) if steps else 0
    check(agree >= 0.97, f"chords agree {agree:.1%} of the time")


def main():
    args = sys.argv[1:]
    min_snr = 40.0
    if "--min-snr" in args:
        i = args.index("--min-snr")
        min_snr = float(args[i + 1])
        del args[i : i + 2]
    dirs = [Path(x) for x in args]
    if not 1 <= len(dirs) <= 2:
        sys.exit(__doc__)
    for d in dirs:
        truth(d)
    if len(dirs) == 2:
        compare(dirs[0], dirs[1], min_snr)
    if failures:
        print(f"\n{len(failures)} check(s) failed")
        sys.exit(1)
    print("\nall checks passed")


if __name__ == "__main__":
    main()
