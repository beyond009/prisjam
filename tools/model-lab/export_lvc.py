"""Exports the LVC chord recogniser (Jiang et al., ISMIR 2019; music-x-lab, MIT) for Prisjam:

  models/chords_lvc.onnx   the authors' 5 networks, softmaxed and averaged: (1, T, 252) CQT -> 6 heads
  models/chords_lvc.json   CQT settings, the chord dictionary with each chord's head indices, and the
                           decoder's change penalty

and checks each piece against the authors' code (a clone of their repo, --repo), on --audio:
our network = theirs, our decoder (a plain restatement, ported to Rust as is) = their XHMMDecoder.
With --dump DIR it also writes the reference data the Rust port is compared with.

    uv run --with h5py --with pretty_midi --with mir_eval --with jams --with pydub --with scikit-learn --with joblib python export_lvc.py --repo ../../models/candidates/chords/lvc --audio SONG.wav [--dump DIR]
"""
import argparse
import json
import sys
from pathlib import Path

import librosa
import numpy as np
import torch

HERE = Path(__file__).parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE / "vendor/lvc"))
import complex_chord as cc  # noqa: E402
import net as lvc  # noqa: E402

SR, HOP, BINS, BPO = 22050, 512, 288, 36
FMIN = float(librosa.note_to_hz("F#0"))
SLICE = lvc.SHIFT_HIGH * lvc.SHIFT_STEP  # the networks see bins [18, 270)
PENALTY = 30.0  # XHMMDecoder.diff_trans_penalty; the default decoding uses no beats
WEIGHTS = "cache_data/joint_chord_net_ismir_naive_v1.0_reweight(0.0,10.0)_s{}.best.sdict"


class Ensemble(torch.nn.Module):
    def __init__(self, nets):
        super().__init__()
        self.nets = torch.nn.ModuleList(nets)

    def forward(self, cqt):
        heads = [[torch.softmax(h, dim=1) for h in n(cqt)] for n in self.nets]
        return tuple(torch.stack([h[i] for h in heads]).mean(0) for i in range(6))


def dictionary(head_sizes, chord_list):
    """XHMMDecoder.__init_known_chord_names + the in-range filter of get_chord_tag_obs."""
    pool = {}
    for name in chord_list.read_text().split():
        if ":" not in name:
            continue
        quality = name.split(":")[1]
        array = cc.Chord(name).to_numpy()
        if -2 in array:
            continue
        for shift in range(12):
            a = tuple(int(v) for v in cc.shift_complex_chord_array(array, shift))
            pool.setdefault(a, f"{cc.NUM_TO_ABS_SCALE[shift]}:{quality}")
    known = [((0, -1, -1, -1, -1, -1), "N")] + list(pool.items())
    names, arrays = [], []
    for a, name in known:
        if all(a[i] < head_sizes[i] for i in range(6)):
            names.append(name)
            arrays.append([a[0], a[1] + 1, *a[2:]])  # bass index shifted by one, as get_chord_tag_obs does
    return names, np.array(arrays)


def observe(probs, arrays):
    """Log-probability of each dictionary chord per frame (get_chord_tag_obs)."""
    lp = np.log(probs[0][:, arrays[:, 0]])
    for i in range(1, 6):
        m = arrays[:, i] >= 0
        lp[:, m] += np.log(probs[i][:, arrays[m, i]])
    return lp


def viterbi(lp, penalty):
    """XHMMDecoder.decode with every frame a possible change (no beats)."""
    n, k = lp.shape
    dp = lp[0] + np.where(np.arange(k) == 0, 0, -np.inf)  # starts in N
    pre = np.zeros((n, k), np.int64)
    for t in range(1, n):
        best = int(np.argmax(dp))
        change = dp[best] - penalty
        pre[t] = np.where(dp > change, np.arange(k), best)  # stay only when strictly better, as theirs
        dp = np.maximum(dp, change) + lp[t]
    path = [int(np.argmax(dp))]
    for t in range(n - 1, 0, -1):
        path.append(int(pre[t, path[-1]]))
    return path[::-1]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repo", required=True)
    ap.add_argument("--audio", required=True)
    ap.add_argument("--dump")
    ap.add_argument("--opset", type=int, default=17)
    a = ap.parse_args()
    repo = Path(a.repo).resolve()

    nets = [lvc.load(repo / WEIGHTS.format(i)) for i in range(5)]
    ens = Ensemble(nets).eval()

    y, _ = librosa.load(a.audio, sr=SR, mono=True)
    tuning = float(librosa.estimate_tuning(y=y, sr=SR, bins_per_octave=BPO))
    cqt = np.abs(librosa.hybrid_cqt(y, sr=SR, hop_length=HOP, fmin=FMIN, n_bins=BINS, bins_per_octave=BPO,
                                    tuning=tuning)).T.astype(np.float32)
    x = torch.from_numpy(cqt[None, :, SLICE:SLICE + lvc.SPEC_DIM])
    with torch.inference_mode():
        probs = [p.numpy() for p in ens(x)]

    # 1. our network and averaging = the authors' (their ChordNet.inference via their NetworkInterface)
    for name, typ in [("float", float), ("int", int), ("complex", complex), ("object", object)]:
        if not hasattr(np, name):  # their code predates NumPy 1.24
            setattr(np, name, typ)
    sys.path.insert(0, str(repo))
    import os
    os.chdir(repo)
    import mir.nn.train as train
    real_load = torch.load
    train.torch.load = lambda *p, **k: real_load(*p, **{**k, "weights_only": True})
    from chordnet_ismir_naive import ChordNet
    theirs = []
    for i in range(5):
        ni = train.NetworkInterface(ChordNet(None), WEIGHTS.format(i)[len("cache_data/"):-len(".sdict")], load_checkpoint=False)
        theirs.append(ni.inference(cqt))
    theirs = [np.mean([t[i] for t in theirs], axis=0) for i in range(6)]
    d = max(np.abs(p - t).max() for p, t in zip(probs, theirs))
    print(f"network: ours vs theirs max abs diff {d:.2e}")
    assert d < 1e-5

    # 2. dictionary and decoding = XHMMDecoder's
    from extractors.xhmm_ismir import XHMMDecoder
    hmm = XHMMDecoder(template_file="data/submission_chord_list.txt")
    their_names, their_lp = hmm.get_chord_tag_obs(theirs)
    names, arrays = dictionary([p.shape[1] for p in probs], HERE / "vendor/lvc/submission_chord_list.txt")
    assert names == their_names, "chord dictionary differs"
    lp = observe(probs, arrays)
    assert np.allclose(lp, their_lp, atol=1e-4, equal_nan=True), "observation scores differ"
    ours = [names[i] for i in viterbi(lp, PENALTY)]
    ref = hmm.decode(theirs, np.ones(len(cqt), np.int8))
    agree = np.mean([p == q for p, q in zip(ours, ref)])
    print(f"decoder: {len(names)} chords, ours vs XHMMDecoder agree on {100 * agree:.2f}% of {len(ours)} frames")
    assert agree == 1.0

    # 3. export
    out = ROOT / "models/chords_lvc.onnx"
    with torch.inference_mode():
        torch.onnx.export(ens, (x,), str(out), input_names=["cqt"],
                          output_names=["triad", "bass", "seventh", "ninth", "eleventh", "thirteenth"],
                          dynamic_axes={"cqt": {1: "frames"}, **{n: {0: "frames"} for n in
                                        ["triad", "bass", "seventh", "ninth", "eleventh", "thirteenth"]}},
                          opset_version=a.opset, dynamo=False, do_constant_folding=True)
    meta = {
        "name": "chords_lvc", "sample_rate": SR, "hop": HOP, "fmin": FMIN, "n_bins": BINS,
        "bins_per_octave": BPO, "slice_start": SLICE, "slice_len": lvc.SPEC_DIM, "change_penalty": PENALTY,
        "chords": names, "heads": arrays.tolist(),
    }
    out.with_suffix(".json").write_text(json.dumps(meta))
    print(f"wrote {out} ({out.stat().st_size / 1e6:.0f} MB)")

    import onnxruntime as ort
    sess = ort.InferenceSession(str(out), providers=["CPUExecutionProvider"])
    half = x[:, : x.shape[1] // 2]  # a different length than traced
    with torch.inference_mode():
        want = [p.numpy() for p in ens(half)]
    got = sess.run(None, {"cqt": half.numpy()})
    d = max(np.abs(g - w).max() for g, w in zip(got, want))
    print(f"onnxruntime vs torch (other length): max abs diff {d:.2e}")
    assert d < 1e-4

    if a.dump:
        dd = Path(a.dump)
        dd.mkdir(parents=True, exist_ok=True)
        y.astype("<f4").tofile(dd / "audio_22050.f32")
        cqt.astype("<f4").tofile(dd / "cqt.f32")
        np.concatenate(probs, axis=1).astype("<f4").tofile(dd / "probs.f32")
        (dd / "ref.json").write_text(json.dumps({"tuning": tuning, "frames": len(cqt), "bins": BINS,
                                                 "labels": ours}))
        print(f"dumped reference to {dd}")


if __name__ == "__main__":
    main()
