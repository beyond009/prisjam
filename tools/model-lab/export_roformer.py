"""Export the neural core of a Mel-Band RoFormer to ONNX; STFT, mask application and iSTFT
are done in Rust (crates/separate/src/roformer.rs), as for HTDemucs.

    uv run export_roformer.py [--ckpt ../../models/lead_rhythm_listra92.ckpt] [--name guitar_lead]
    uv run export_roformer.py --msst CONFIG.yaml --ckpt MODEL.ckpt --name NAME --stems guitar
        (an MSST-format community model: architecture, window and overlap come from its yaml)
    uv run export_roformer.py --msst ... --graph-only https://huggingface.co/AUTHOR/REPO/resolve/REV/FILE.ckpt
        (for weights we may not redistribute: writes <name>.onnx without them. Its initializers
        point into <name>.weights, which the app builds from the author's own checkpoint, read
        without unpickling (crates/infer/src/torch_ckpt.rs); <name>.json says where each tensor goes)

ONNX graph:   spec (1, F*2, T, 2) float32   ->   mask (1, K, 2) per stem: (1, S, K, T, 2)
  spec: torch.stft(chunk, n_fft, hop, win, center=True, window=hann, onesided), stereo
        interleaved along frequency as index f*2 + channel, last dim = (re, im).
  mask: complex mask for the K = len(freq_indices) selected (band, bin) pairs. Rust multiplies
        each with spec[freq_indices[k]], sums per bin, divides by num_bands_per_freq, zeroes DC,
        and inverts. Written next to the model: <name>.json with those index tables.

Checks the ONNX core against PyTorch, and the full PyTorch model against a numpy
re-implementation of the Rust post-processing, so the json alone is enough to finish the job.
"""
import argparse, json, sys
from pathlib import Path

import numpy as np
import torch
from einops import rearrange

sys.path.insert(0, str(Path(__file__).parent))
from vendor.roformer.mel_band_roformer import MelBandRoformer  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]


class Core(torch.nn.Module):
    """MelBandRoformer.forward from the band gather to the mask estimators."""

    def __init__(self, m: MelBandRoformer):
        super().__init__()
        self.m = m

    def forward(self, spec):  # (1, F*2, T, 2)
        m = self.m
        x = spec[:, m.freq_indices]  # (1, K, T, 2)
        x = rearrange(x, "b f t c -> b t (f c)")
        x = m.band_split(x)
        for block in m.layers:
            time_t, freq_t = block[-2], block[-1]
            x = rearrange(x, "b t f d -> b f t d")
            b, f, t, d = x.shape
            x = time_t(x.reshape(b * f, t, d)).reshape(b, f, t, d)
            x = rearrange(x, "b f t d -> b t f d")
            b, t, f, d = x.shape
            x = freq_t(x.reshape(b * t, f, d)).reshape(b, t, f, d)
        masks = torch.stack([fn(x) for fn in m.mask_estimators], dim=1)  # (1, S, T, K*2)
        return rearrange(masks, "b n t (f c) -> b n f t c", c=2)


ATTN_BUDGET = 256 << 20  # bytes of attention weights computed at once (see attend_forward)


def make_coreml_friendly(model: MelBandRoformer):
    """Same maths, written with operations CoreML runs, so the whole graph stays on the GPU.
    Without this, normalisation (ReduceL2 + Expand), rotary embeddings (empty Slices, Neg) and
    attention (Einsum) fall back to the CPU and cut the graph into ~75 pieces."""
    import vendor.roformer.mel_band_roformer as mbr
    import vendor.roformer.attend as att
    from rotary_embedding_torch import RotaryEmbedding

    def rms_forward(self, x):  # F.normalize(x) * scale * gamma
        n = torch.sqrt((x * x).sum(-1, keepdim=True)).clamp(min=1e-12)
        return x / n * (self.scale * self.gamma)

    mbr.RMSNorm.forward = rms_forward

    def attend_forward(self, q, k, v):  # einsum -> matmul
        scale = self.scale if self.scale is not None else q.shape[-1] ** -0.5

        def attend(q, k, v):
            attn = (torch.matmul(q, k.transpose(-1, -2)) * scale).softmax(dim=-1)
            return torch.matmul(attn, v)

        # (b, h, n, m) attention weights for the whole batch at once would be gigabytes for the
        # time transformer (b = bands, n = m = frames: 60 x 8 x 1101^2 floats = 2.3 GB, several
        # copies live). Same maths a few batch rows at a time, in static slices that CoreML
        # keeps on the GPU, so only one group's weights exist at once.
        b, h, n, m = q.shape[0], q.shape[1], q.shape[-2], k.shape[-2]
        rows = max(1, ATTN_BUDGET // (h * n * m * 4))
        if rows >= b:
            return attend(q, k, v)
        return torch.cat([attend(q[i:i + rows], k[i:i + rows], v[i:i + rows]) for i in range(0, b, rows)], dim=0)

    att.Attend.forward = attend_forward

    def rotate(self, t, seq_dim=None, offset=0, scale=None, inverse=False):
        # sequence lengths are fixed by the export, so cos / sin become constants
        assert offset == 0 and not inverse and not self.use_xpos
        seq_dim = self.default_seq_dim if seq_dim is None else seq_dim
        n, d = t.shape[seq_dim], t.shape[-1]
        cache = self.__dict__.setdefault("_const", {})
        if (n, d) not in cache:
            with torch.no_grad():
                freqs = self.forward(self.get_seq_pos(n, device="cpu", dtype=torch.float32), seq_len=n)
            assert freqs.shape[-1] == d, "partial rotary not handled"
            cache[(n, d)] = (freqs.cos().numpy().copy(), freqs.sin().numpy().copy())
        cos, sin = (torch.from_numpy(a) for a in cache[(n, d)])
        if seq_dim == -3:
            cos, sin = cos[:, None], sin[:, None]
        x = t.reshape(*t.shape[:-1], d // 2, 2)
        # rotate_half with plain slices: no Neg, no Gather, no empty Slice
        rot = torch.cat((x[..., 1:2] * -1.0, x[..., 0:1]), dim=-1).reshape(t.shape)
        return t * cos + rot * sin

    RotaryEmbedding.rotate_queries_or_keys = rotate


def post(spec: np.ndarray, masks: np.ndarray, freq_indices, num_bands_per_freq) -> np.ndarray:
    """What Rust does after the network, in numpy: returns the masked spec (S, F*2, T) complex."""
    z = spec[0, ..., 0] + 1j * spec[0, ..., 1]  # (F*2, T)
    mk = masks[0, ..., 0] + 1j * masks[0, ..., 1]  # (S, K, T)
    out = np.zeros((mk.shape[0],) + z.shape, dtype=np.complex64)
    for s in range(mk.shape[0]):
        np.add.at(out[s], freq_indices, mk[s])
    denom = np.repeat(num_bands_per_freq, 2)[None, :, None]
    out = z[None] * out / np.maximum(denom, 1e-8)
    out[:, 0:2] = 0  # zero_dc: bin 0 of both channels
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ckpt", default=str(ROOT / "models/lead_rhythm_listra92.ckpt"))
    ap.add_argument("--config", default=str(Path(__file__).parent / "vendor/roformer/lead_rhythm.json"))
    ap.add_argument("--name", default="guitar_lead")
    ap.add_argument("--stems", default="lead", help="comma-separated names of the predicted stems")
    ap.add_argument("--chunk", type=int, default=132300)
    ap.add_argument("--overlap", type=int, default=2, help="windows covering each sample")
    ap.add_argument("--msst", help="MSST config.yaml (replaces --config, --chunk, --overlap)")
    ap.add_argument("--opset", type=int, default=17)
    ap.add_argument("--out-dir", default=str(ROOT / "models"))
    ap.add_argument("--graph-only", metavar="CKPT_URL", help="leave the weights out; the app fetches them from CKPT_URL")
    a = ap.parse_args()

    torch.backends.mha.set_fastpath_enabled(False)
    if a.msst:
        import inspect
        from try_roformer import Loader
        import yaml
        y = yaml.load(Path(a.msst).read_text(), Loader=Loader)
        accepted = inspect.signature(MelBandRoformer.__init__).parameters
        cfg = {k: v for k, v in y["model"].items() if k in accepted}
        a.chunk = y["audio"]["chunk_size"]
        a.overlap = y["inference"].get("num_overlap", 2)
    else:
        cfg = json.loads(Path(a.config).read_text())
    cfg["multi_stft_resolutions_window_sizes"] = tuple(cfg["multi_stft_resolutions_window_sizes"])
    cfg["flash_attn"] = False  # plain attention exports cleanly
    model = MelBandRoformer(**cfg)
    state = torch.load(a.ckpt, map_location="cpu", weights_only=True)
    model.load_state_dict(state.get("state_dict", state), strict=True)
    model.eval()

    nfft, hop = cfg["stft_n_fft"], cfg["stft_hop_length"]
    torch.manual_seed(0)
    audio = torch.randn(1, 2, a.chunk) * 0.1
    window = torch.hann_window(nfft)
    st = torch.stft(audio.reshape(2, -1), n_fft=nfft, hop_length=hop, win_length=nfft, window=window,
                    center=True, return_complex=True)
    spec = torch.view_as_real(st)  # (2, F, T, 2)
    spec = rearrange(spec, "s f t c -> 1 (f s) t c").contiguous()
    frames = spec.shape[2]

    core = Core(model).eval()
    with torch.inference_mode():
        full = model(audio)[0].numpy()  # (2, L) for one stem
        masks_orig = core(spec).numpy()
    make_coreml_friendly(model)
    with torch.inference_mode():
        masks = core(spec).numpy()  # also fills the rotary constant cache before tracing
    d = np.abs(masks - masks_orig).max()
    print(f"rewritten core vs original: max abs diff {d:.2e}")
    assert d < 1e-4, "rewrite changed the maths"

    # 1. our split reproduces the original model
    fi = model.freq_indices.numpy()
    nbf = model.num_bands_per_freq.numpy()
    z = post(spec.numpy(), masks, fi, nbf)[0]  # (F*2, T)
    zz = torch.from_numpy(rearrange(z, "(f s) t -> s f t", s=2))
    rec = torch.istft(zz, n_fft=nfft, hop_length=hop, win_length=nfft, window=window, center=True).numpy()
    n = min(rec.shape[-1], full.shape[-1])
    err = np.abs(rec[:, :n] - full[:, :n]).max()
    print(f"split vs original model: max abs diff {err:.2e} (output length {full.shape[-1]})")
    assert err < 1e-4, "post-processing does not match the model"

    # 2. export
    out = Path(a.out_dir) / f"{a.name}.onnx"
    with torch.inference_mode():
        torch.onnx.export(core, (spec,), str(out), input_names=["spec"], output_names=["mask"],
                          opset_version=a.opset, dynamo=False, do_constant_folding=True)
    meta = {
        "name": a.name,
        "stems": a.stems.split(","),
        "sample_rate": cfg["sample_rate"],
        "n_fft": nfft,
        "hop": hop,
        "chunk": a.chunk,
        "overlap": a.overlap,
        "frames": frames,
        "freq_indices": fi.tolist(),
        "num_bands_per_freq": nbf.tolist(),
    }
    out.with_suffix(".json").write_text(json.dumps(meta))
    print(f"wrote {out} ({out.stat().st_size / 1e6:.0f} MB), {len(fi)} band bins, {frames} frames")

    # 3. ONNX Runtime agrees with PyTorch
    import onnxruntime as ort
    sess = ort.InferenceSession(str(out), providers=["CPUExecutionProvider"])
    om = sess.run(None, {"spec": spec.numpy()})[0]
    d = np.abs(om - masks).max()
    print(f"onnxruntime vs torch mask: max abs diff {d:.2e}")
    assert d < 1e-3

    if a.graph_only:
        graph_only(a, core, spec, masks, state.get("state_dict", state), out, meta)


ALIGN = 4096  # each tensor on its own page, so ONNX Runtime can map the file


def graph_only(a, core, spec, masks, state, out, meta):
    """Re-exports without constant folding, so every weight stays a named initializer equal to a
    checkpoint tensor, then moves those into <name>.weights (float32, little-endian, ALIGN-ed)."""
    import hashlib
    import onnx
    import onnxruntime as ort

    with torch.inference_mode():
        torch.onnx.export(core, (spec,), str(out), input_names=["spec"], output_names=["mask"],
                          opset_version=a.opset, dynamo=False, do_constant_folding=False)
    m = onnx.load(str(out))
    weights_name = out.with_suffix(".weights").name
    layout, blob = [], bytearray()
    for init in m.graph.initializer:
        key = init.name.removeprefix("m.")
        if key not in state:
            continue  # a constant of the graph (rotary tables, indices): ours, stays inside
        value = onnx.numpy_helper.to_array(init)
        ref = state[key].float().numpy()
        assert value.shape == ref.shape and np.array_equal(value, ref), f"{key} is not the checkpoint tensor"
        blob.extend(b"\0" * (-len(blob) % ALIGN))
        offset = len(blob)
        blob.extend(ref.astype("<f4").tobytes())
        layout.append({"key": key, "offset": offset, "shape": list(ref.shape)})
        init.ClearField("raw_data")
        init.ClearField("float_data")
        init.data_location = onnx.TensorProto.EXTERNAL
        del init.external_data[:]
        for k, v in (("location", weights_name), ("offset", str(offset)), ("length", str(ref.size * 4))):
            init.external_data.add(key=k, value=v)
    onnx.save(m, str(out))
    weights = out.with_suffix(".weights")
    weights.write_bytes(bytes(blob))
    ckpt = Path(a.ckpt).read_bytes()
    meta["weights"] = {
        "url": a.graph_only,
        "size": len(ckpt),
        "sha256": hashlib.sha256(ckpt).hexdigest(),
        "file": weights_name,
        "file_size": len(blob),
        "file_sha256": hashlib.sha256(blob).hexdigest(),
        "tensors": layout,
    }
    out.with_suffix(".json").write_text(json.dumps(meta))
    print(f"graph only: {out} ({out.stat().st_size / 1e6:.1f} MB), {len(layout)} tensors "
          f"({len(blob) / 1e6:.0f} MB) to come from {a.graph_only}")

    sess = ort.InferenceSession(str(out), providers=["CPUExecutionProvider"])
    om = sess.run(None, {"spec": spec.numpy()})[0]
    d = np.abs(om - masks).max()
    print(f"graph + rebuilt weights vs torch mask: max abs diff {d:.2e}")
    assert d < 1e-3


if __name__ == "__main__":
    main()
