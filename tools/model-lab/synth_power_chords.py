"""Synthetic distorted-guitar riffs for checking power-chord completion (analyze::notes::power_chords):
   uv run --with numpy,soundfile,scipy python synth_power_chords.py OUT_STEM SEED
then `prisjam notes DIR OUT --as guitar` with and without `--no-power 1`."""
import json, sys, numpy as np, soundfile as sf
from scipy.signal import butter, lfilter
SR = 44100
rng = np.random.default_rng(int(sys.argv[2]) if len(sys.argv) > 2 else 0)
def hz(m): return 440 * 2 ** ((m - 69) / 12)
def pluck(m, dur, mute):
    n = int(dur * SR); d = SR / hz(m) * (1 + rng.normal(0, 0.0007)) - 0.5
    L = int(d); frac = d - L
    buf = rng.uniform(-1, 1, L)
    buf = lfilter(*butter(1, 0.5 if mute else 0.9), buf)
    decay = 0.9996 if mute else 0.99998
    y = np.zeros(n + L + 2); y[:L] = buf
    for i in range(L + 1, n + L):  # Karplus-Strong, averaging filter, linear fractional delay
        y[i] = decay * 0.5 * ((1 - frac) * (y[i - L] + y[i - L - 1]) + frac * (y[i - L - 1] + y[i - L - 2]))
    return y[L:L + n]
def amp(x, gain):
    x = lfilter(*butter(1, 300 / (SR / 2), 'high'), x)
    x = np.tanh(gain * x / (np.abs(x).max() + 1e-9))
    x = lfilter(*butter(2, [90 / (SR / 2), 4500 / (SR / 2)], 'band'), x)
    return x
def song(seconds=40):
    bpm = rng.uniform(110, 200); e = 30 / bpm
    gain = rng.uniform(6, 30)
    events, t = [], 0.3
    while t < seconds:
        kind = rng.choice(['power', 'power3', 'single'], p=[0.45, 0.15, 0.4])
        root = int(rng.integers(40, 58))
        reps = int(rng.choice([1, 2, 4]))
        for r in range(reps if kind != 'single' else int(rng.integers(2, 9))):
            length = e * rng.choice([1, 1, 2]) if kind == 'single' else e
            mute = rng.random() < 0.3
            if kind == 'single':
                p = int(np.clip(root + rng.choice([0, 2, 3, 5, 7, 10, 12, -2]), 40, 69))
                pitches = [p]
            else:
                pitches = [root, root + 7] + ([root + 12] if kind == 'power3' else [])
            events.append({'start': round(t, 4), 'end': round(t + length * 0.95, 4), 'pitches': pitches, 'mute': bool(mute)})
            t += length
        t += e * rng.choice([0, 0, 1, 2])
    n = int((t + 1) * SR)
    gtr, bass = np.zeros(n), np.zeros(n)
    for ev in events:
        a = int(ev['start'] * SR); dur = ev['end'] - ev['start']
        for k, p in enumerate(ev['pitches']):
            o = a + int(k * rng.uniform(0.002, 0.012) * SR)
            s = pluck(p, dur, ev['mute']) * np.minimum(1, np.linspace(dur * 30, 0, int(dur * SR)))
            gtr[o:o + len(s)] += s[:n - o]
        b = pluck(ev['pitches'][0] - 12, dur, True)
        bass[a:a + len(b)] += b[:n - a]
    x = amp(gtr, gain)
    x = x / np.abs(x).max() * 0.5 + bass / (np.abs(bass).max() + 1e-9) * 0.5 * rng.uniform(0.02, 0.15) + rng.normal(0, 0.003, n)
    return x, events
if __name__ == '__main__':
    x, ev = song()
    sf.write(sys.argv[1] + '.wav', x.astype(np.float32), SR)
    json.dump(ev, open(sys.argv[1] + '.json', 'w'))
    print(sys.argv[1], len(ev), 'events')
