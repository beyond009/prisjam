"""Export the ADTOF drum transcriber (Frame_RNN, Zehren, Alunno & Bientinesi 2023) to ONNX. The
spectrogram front end and peak picking run in Rust (crates/analyze/src/drums.rs).

    uv run export_adtof.py --weights adtof_frame_rnn_pytorch_weights.pth [--name adtof]
    uv run export_adtof.py --weights W.pth --reference SONG.flac --out ../../data/adtof_ref

The weights are Xavier Riley's PyTorch conversion (github.com/xavriley/ADTOF-pytorch) of the
authors' Keras checkpoint (github.com/MZehren/ADTOF); both are CC BY-NC-SA 4.0. The network is
defined here from the paper's Frame_RNN layout so its state-dict keys match that conversion.

ONNX graph:   spect (1, T, 84, 1) float32   ->   act (1, T, 5) sigmoid, classes BD SD TT HH CY+RD
  spect: log10(1 + filterbank @ |STFT|), mono 44.1 kHz, n_fft 2048 with a symmetric Hann window
         (np.hanning), hop 441 (100 fps), centred with zero padding, bins 0..1023; madmom-style
         triangular filterbank, 12 bands an octave from 20 Hz to 20 kHz, each filter summing to 1.

--reference writes what Rust must reproduce for one song:
  mono44k.wav   the resampled mono signal (Rust reads it as is)
  spect.f32     (T, 84)
  act.f32       (T, 5)
  hits.json     [{"time", "class"}] after peak picking with the default thresholds
"""
import argparse, json
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn

SR = 44100
N_FFT = 2048
HOP = 441
FPS = 100
CLASSES = ["BD", "SD", "TT", "HH", "CY"]
# per class, from ADTOF's Frame_RNN (tuned by the authors on their validation set)
THRESHOLDS = [0.22, 0.24, 0.32, 0.22, 0.30]


# ---- front end ------------------------------------------------------------------------------

def filterbank():
    freqs = []
    f = 20.0
    while f <= 20000.0 * (1 + 1e-12):
        freqs.append(f)
        f *= 2 ** (1 / 12)
    fft_freqs = np.fft.fftfreq(N_FFT, 1 / SR)[: N_FFT // 2]
    bins = []
    for f in freqs:
        b = int(np.argmin(np.abs(fft_freqs - f)))
        if not bins or b > bins[-1]:
            bins.append(b)
    fb = np.zeros((len(bins) - 2, N_FFT // 2), np.float32)
    for i in range(len(bins) - 2):
        l, c, r = bins[i], bins[i + 1], bins[i + 2]
        if r - l < 2:
            fb[i, l] = 1
            continue
        for b in range(l, c):
            fb[i, b] = (b - l) / (c - l)
        fb[i, c] = 1
        for b in range(c + 1, r):
            fb[i, b] = (r - b) / (r - c)
    return fb / fb.sum(1, keepdims=True)


def spectrogram(y):
    import librosa
    s = librosa.stft(y, n_fft=N_FFT, hop_length=HOP, window=np.hanning(N_FFT).astype(np.float32), center=True, pad_mode="constant")
    mag = np.abs(s)[: N_FFT // 2].astype(np.float32)
    return np.log10(1 + filterbank() @ mag).T.astype(np.float32)  # (T, bands)


# ---- network --------------------------------------------------------------------------------

class SamePool(nn.Module):
    """max pool of 3 along frequency with Keras 'same' padding (the width is fixed: the padding is
    worked out here, so the ONNX trace doesn't freeze a wrong one)"""

    def __init__(self, w):
        super().__init__()
        pad = max(0, (-(-w // 3) - 1) * 3 + 3 - w)
        self.pad = (pad // 2, pad - pad // 2)

    def forward(self, x):
        if any(self.pad):
            x = nn.functional.pad(x, self.pad)
        return nn.functional.max_pool2d(x, (1, 3))


class FrameRNN(nn.Module):
    def __init__(self, n_bins=168):
        super().__init__()
        blocks, c_in, w = [], 1, n_bins
        for c in (32, 64):
            blocks.append(nn.Sequential(
                nn.Conv2d(c_in, c, 3, padding=1), nn.ReLU(), nn.BatchNorm2d(c, eps=1e-3),
                nn.Conv2d(c, c, 3, padding=1), nn.ReLU(), nn.BatchNorm2d(c, eps=1e-3),
                SamePool(w), nn.Dropout2d(0.3),
            ))
            c_in, w = c, -(-w // 3)
        self.cnn_blocks = nn.ModuleList(blocks)
        sizes = [64 * w, 120, 120]
        self.gru_layers = nn.ModuleList(nn.GRU(s, 60, batch_first=True, bidirectional=True) for s in sizes)
        self.output_layer = nn.Linear(120, 5)

    def forward(self, spect):  # (B, T, F, 1)
        b, t = spect.shape[0], spect.shape[1]
        x = spect.permute(0, 3, 1, 2)
        for blk in self.cnn_blocks:
            x = blk(x)
        x = x.permute(0, 2, 3, 1).reshape(b, t, -1)
        for g in self.gru_layers:
            x, _ = g(x)
        return torch.sigmoid(self.output_layer(x))


def load(weights):
    m = FrameRNN(filterbank().shape[0])
    sd = torch.load(weights, map_location="cpu", weights_only=True)
    sd = sd.get("model_weights", sd)
    m.load_state_dict(sd, strict=True)
    return m.eval()


# ---- peak picking (madmom's NotePeakPickingProcessor as ADTOF configures it) ------------------

def peaks(act, threshold):
    """onset frames: act minus its moving average over the 10 frames before and 1 after, a local
    maximum within -2..+1 frames and >= threshold; peaks within 2 frames of each other keep the
    strongest"""
    n = len(act)
    pad = np.pad(act, (10, 1), mode="edge")
    avg = np.convolve(pad, np.ones(12) / 12, mode="valid")
    p = np.maximum(0, act - avg)
    padm = np.pad(p, (2, 1), mode="edge")
    mx = np.max(np.stack([padm[k:k + n] for k in range(4)]), 0)
    idx = np.flatnonzero((p >= mx) & (p >= threshold))
    out, group = [], []
    for i in idx:
        if group and i - group[-1] > 2:
            out.append(max(group, key=lambda j: p[j]))
            group = []
        group.append(i)
    if group:
        out.append(max(group, key=lambda j: p[j]))
    return out


def hits(act):
    return sorted((i / FPS, CLASSES[c]) for c in range(5) for i in peaks(act[:, c], THRESHOLDS[c]))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--weights", required=True)
    ap.add_argument("--name", default="adtof")
    ap.add_argument("--reference")
    ap.add_argument("--out")
    a = ap.parse_args()
    m = load(a.weights)
    root = Path(__file__).resolve().parents[2]

    if a.reference:
        import librosa, soundfile as sf
        out = Path(a.out)
        out.mkdir(parents=True, exist_ok=True)
        y, _ = librosa.load(a.reference, sr=SR, mono=True)
        sf.write(out / "mono44k.wav", y, SR, subtype="FLOAT")
        y, _ = sf.read(out / "mono44k.wav", dtype="float32")
        s = spectrogram(y)
        with torch.no_grad():
            act = m(torch.from_numpy(s)[None, :, :, None]).numpy()[0]
        s.tofile(out / "spect.f32")
        act.astype(np.float32).tofile(out / "act.f32")
        (out / "hits.json").write_text(json.dumps([{"time": t, "class": c} for t, c in hits(act)]))
        print(f"{out}: {s.shape[0]} frames, {len(hits(act))} hits")
        return

    onnx_path = root / "models" / f"{a.name}.onnx"
    x = torch.randn(1, 500, filterbank().shape[0], 1)
    torch.onnx.export(m, (x,), onnx_path, input_names=["spect"], output_names=["act"],
                      dynamic_axes={"spect": {1: "time"}, "act": {1: "time"}}, opset_version=17, dynamo=False)
    import onnxruntime as ort
    sess = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"])
    for t in (37, 500, 3000):
        x = torch.rand(1, t, filterbank().shape[0], 1)
        with torch.no_grad():
            ref = m(x).numpy()
        got = sess.run(None, {"spect": x.numpy()})[0]
        print(f"T={t}: max |onnx - torch| {np.abs(ref - got).max():.2e}")
    meta = {
        "name": a.name, "sample_rate": SR, "n_fft": N_FFT, "hop": HOP, "fps": FPS, "bands_per_octave": 12,
        "f_min": 20.0, "f_max": 20000.0, "n_bins": int(filterbank().shape[0]), "classes": CLASSES,
        "gm_keys": [36, 38, 47, 42, 49], "thresholds": THRESHOLDS,
    }
    (root / "models" / f"{a.name}.json").write_text(json.dumps(meta, indent=1))
    print(f"wrote {onnx_path}")


if __name__ == "__main__":
    main()
