"""Writes a short synthetic song for the CI smoke test: kick, snare and hi-hat at 120 BPM in 4/4,
a bass line and pad chords C - G - Am - F, one chord per bar. Standard library only, deterministic,
so the outputs of every platform can be compared on the same input.

    python make_test_song.py OUT.wav [SECONDS]
"""

import math
import random
import struct
import sys
import wave

RATE = 44100
BPM = 120
BEAT = 60 / BPM
CHORDS = [  # MIDI notes: root for the bass, triad for the pad
    (36, (60, 64, 67)),  # C
    (43, (59, 62, 67)),  # G
    (45, (57, 60, 64)),  # Am
    (41, (57, 60, 65)),  # F
]


def hz(note):
    return 440 * 2 ** ((note - 69) / 12)


def main():
    out = sys.argv[1]
    seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 20
    n = int(seconds * RATE)
    left = [0.0] * n
    right = [0.0] * n
    rng = random.Random(1)

    def add(start, samples, pan=0.5):
        i0 = int(start * RATE)
        for j, v in enumerate(samples):
            if i0 + j >= n:
                break
            left[i0 + j] += v * (1 - pan)
            right[i0 + j] += v * pan

    def kick():
        return [0.9 * math.sin(2 * math.pi * (50 + 100 * math.exp(-t / 0.02)) * t) * math.exp(-t / 0.15)
                for t in (j / RATE for j in range(int(0.3 * RATE)))]

    def noise(length, decay, gain):
        return [gain * (rng.random() * 2 - 1) * math.exp(-(j / RATE) / decay) for j in range(int(length * RATE))]

    def tone(freqs, length, gain, decay):
        out = []
        for j in range(int(length * RATE)):
            t = j / RATE
            env = min(1, t / 0.01) * math.exp(-t / decay)
            out.append(gain * env * sum(math.sin(2 * math.pi * f * t) + 0.3 * math.sin(4 * math.pi * f * t) for f in freqs))
        return out

    k, beats = kick(), int(seconds / BEAT)
    for b in range(beats):
        t = b * BEAT
        if b % 4 in (0, 2):
            add(t, k)
        if b % 4 in (1, 3):
            add(t, noise(0.2, 0.06, 0.5), 0.45)
        for half in (0, 0.5):
            add(t + half * BEAT, noise(0.05, 0.01, 0.15), 0.7)
    for bar in range(beats // 4):
        root, triad = CHORDS[bar % len(CHORDS)]
        start = bar * 4 * BEAT
        add(start, tone([hz(x) for x in triad], 4 * BEAT, 0.08, 3.0), 0.35)
        for b in range(4):
            add(start + b * BEAT, tone([hz(root)], BEAT * 0.9, 0.35, 0.4), 0.5)

    peak = max(max(map(abs, left)), max(map(abs, right)))
    with wave.open(out, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(b"".join(struct.pack("<hh", int(l / peak * 0.9 * 32767), int(r / peak * 0.9 * 32767))
                               for l, r in zip(left, right)))


if __name__ == "__main__":
    main()
