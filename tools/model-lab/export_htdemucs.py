"""Export the neural core of an HTDemucs model to ONNX.

The STFT / iSTFT (complex ops, poorly supported by ONNX) stay OUTSIDE the graph:
the Rust side computes them. The exported graph takes

    mix: (1, 2, L)        raw time-domain chunk, L = training segment length
    mag: (1, 4, F, T)     complex-as-channels spectrogram of `mix` (F=2048, T=ceil(L/1024))

and returns, already de-normalized,

    x:  (1, S, 4, F, T)   per-source complex-as-channels spectrogram
    xt: (1, S, 2, L)      per-source time-branch waveform

so that  source = istft(x) + xt.

Usage:  uv run export_htdemucs.py --model htdemucs --out ../../models
        uv run export_htdemucs.py --model htdemucs_ft --stem bass   # one specialist from a bag
"""

import argparse
import json
import math
import time
from pathlib import Path

import numpy as np
import torch
from demucs.htdemucs import HTDemucs
from demucs.pretrained import get_model
from einops import rearrange


class Core(torch.nn.Module):
    """HTDemucs.forward from `x = mag` to just before `_mask` / `_ispec`."""

    def __init__(self, m: HTDemucs):
        super().__init__()
        self.m = m

    def forward(self, mix, mag):
        m = self.m
        x = mag
        B, C, Fq, T = x.shape
        length = mix.shape[-1]

        mean = x.mean(dim=(1, 2, 3), keepdim=True)
        std = x.std(dim=(1, 2, 3), keepdim=True)
        x = (x - mean) / (1e-5 + std)

        xt = mix
        meant = xt.mean(dim=(1, 2), keepdim=True)
        stdt = xt.std(dim=(1, 2), keepdim=True)
        xt = (xt - meant) / (1e-5 + stdt)

        saved, saved_t, lengths, lengths_t = [], [], [], []
        for idx, encode in enumerate(m.encoder):
            lengths.append(x.shape[-1])
            inject = None
            if idx < len(m.tencoder):
                lengths_t.append(xt.shape[-1])
                tenc = m.tencoder[idx]
                xt = tenc(xt)
                if not tenc.empty:
                    saved_t.append(xt)
                else:
                    inject = xt
            x = encode(x, inject)
            if idx == 0 and m.freq_emb is not None:
                frs = torch.arange(x.shape[-2], device=x.device)
                emb = m.freq_emb(frs).t()[None, :, :, None].expand_as(x)
                x = x + m.freq_emb_scale * emb
            saved.append(x)

        if m.crosstransformer:
            if m.bottom_channels:
                b, c, f, t = x.shape
                x = rearrange(x, "b c f t-> b c (f t)")
                x = m.channel_upsampler(x)
                x = rearrange(x, "b c (f t)-> b c f t", f=f)
                xt = m.channel_upsampler_t(xt)
            x, xt = m.crosstransformer(x, xt)
            if m.bottom_channels:
                x = rearrange(x, "b c f t-> b c (f t)")
                x = m.channel_downsampler(x)
                x = rearrange(x, "b c (f t)-> b c f t", f=f)
                xt = m.channel_downsampler_t(xt)

        for idx, decode in enumerate(m.decoder):
            skip = saved.pop(-1)
            x, pre = decode(x, skip, lengths.pop(-1))
            offset = m.depth - len(m.tdecoder)
            if idx >= offset:
                tdec = m.tdecoder[idx - offset]
                length_t = lengths_t.pop(-1)
                if tdec.empty:
                    pre = pre[:, :, 0]
                    xt, _ = tdec(pre, None, length_t)
                else:
                    skip = saved_t.pop(-1)
                    xt, _ = tdec(xt, skip, length_t)

        S = len(m.sources)
        x = x.view(B, S, -1, Fq, T)
        x = x * std[:, None] + mean[:, None]
        xt = xt.view(B, S, -1, length)
        xt = xt * stdt[:, None] + meant[:, None]
        return x, xt


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="htdemucs", help="htdemucs | htdemucs_6s")
    ap.add_argument("--out", default="../../models")
    ap.add_argument("--opset", type=int, default=17)
    ap.add_argument("--stem", help="for bags of specialists (htdemucs_ft): export the one for this stem")
    args = ap.parse_args()

    # nn.MultiheadAttention's eval fast path (aten::_native_multi_head_attention) has no
    # ONNX export; the regular path is numerically the same.
    torch.backends.mha.set_fastpath_enabled(False)

    bag = get_model(args.model)
    name = args.model
    if args.stem:
        # in a bag of specialists, model i's weight vector picks the source it is trusted for
        k = list(bag.sources).index(args.stem)
        weights = bag.weights or [[1.0] * len(bag.sources)] * len(bag.models)
        member = max(range(len(bag.models)), key=lambda i: weights[i][k])
        print(f"{args.model}: using member {member} for {args.stem} (weights {weights[member]})")
        m: HTDemucs = bag.models[member]
        name = f"{args.model}_{args.stem}"
    else:
        assert len(bag.models) == 1, "a bag of several models: pick one with --stem"
        m = bag.models[0]
    m.eval()
    assert isinstance(m, HTDemucs) and m.cac and m.use_train_segment

    L = int(m.segment * m.samplerate)
    T = math.ceil(L / m.hop_length)
    Fq = m.nfft // 2
    print(f"{name}: sources={m.sources} L={L} nfft={m.nfft} hop={m.hop_length} F={Fq} T={T}")

    # A realistic input: noise-ish audio, then the model's own _spec/_magnitude.
    torch.manual_seed(0)
    mix = 0.1 * torch.randn(1, 2, L)
    with torch.no_grad():
        mag = m._magnitude(m._spec(mix))
    assert tuple(mag.shape) == (1, 4, Fq, T), mag.shape

    core = Core(m).eval()
    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)
    onnx_path = out_dir / f"{name}.onnx"

    t0 = time.time()
    with torch.no_grad():
        torch.onnx.export(
            core, (mix, mag), str(onnx_path),
            input_names=["mix", "mag"], output_names=["x", "xt"],
            opset_version=args.opset, dynamo=False, do_constant_folding=True,
        )
    print(f"exported {onnx_path} ({onnx_path.stat().st_size / 1e6:.1f} MB) in {time.time() - t0:.1f}s")

    # 1) the split Core must equal the original forward (with torch spec/ispec around it)
    with torch.no_grad():
        ref_full = m(mix)
        x, xt = core(mix, mag)
        z = m._spec(mix)
        zout = m._mask(z, x)
        recon = m._ispec(zout, L) + xt
    d = (ref_full - recon).abs().max().item()
    print(f"torch Core vs original forward: max|diff| = {d:.2e}")

    # 2) ONNX Runtime output must equal torch Core
    import onnxruntime as ort
    sess = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"])
    t0 = time.time()
    ox, oxt = sess.run(None, {"mix": mix.numpy(), "mag": mag.numpy()})
    print(f"onnxruntime CPU, one chunk: {time.time() - t0:.2f}s")
    print(f"onnx vs torch: x max|diff| = {np.abs(ox - x.numpy()).max():.2e}, "
          f"xt max|diff| = {np.abs(oxt - xt.numpy()).max():.2e}")

    meta = {
        "name": name,
        "sources": list(m.sources),
        "samplerate": m.samplerate,
        "segment_len": L,
        "nfft": m.nfft,
        "hop": m.hop_length,
        "freqs": Fq,
        "frames": T,
    }
    if args.stem:
        meta["target"] = args.stem  # the other outputs are not trained: use only this one
    (out_dir / f"{name}.json").write_text(json.dumps(meta, indent=2))
    print(f"wrote {out_dir / (name + '.json')}")


if __name__ == "__main__":
    main()
