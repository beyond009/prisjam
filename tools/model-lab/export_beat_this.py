"""Export Beat This! (beat + downbeat tracker) to ONNX. The log-mel front end, chunking and
peak picking run in Rust (crates/analyze/src/beats.rs).

    uv run export_beat_this.py [--ckpt ../../models/beat_this_final0.ckpt] [--name beat_this]
    uv run export_beat_this.py --reference SONG.mp3 --out ../../data/beats_ref

ONNX graph:   spect (1, 1500, 128) float32   ->   beat (1, 1500), downbeat (1, 1500) logits
  spect: log1p(1000 * mel), torchaudio MelSpectrogram at 22050 Hz (n_fft 1024, hop 441 = 50 fps,
         30..11000 Hz, 128 slaney bands, magnitude, stft normalized by sqrt(n_fft)).

--reference writes what Rust must reproduce for one song:
  mono22k.wav     the soxr-resampled mono signal (Rust reads it as is, so the mel is comparable)
  mel.f32         (T, 128) log-mel of mono22k.wav
  beat.f32, downbeat.f32   (T,) logits for the whole song (chunked like beat_this.inference)
  beats.json      {"beats": [...], "downbeats": [...]} after the "minimal" post-processing
"""
import argparse, inspect, json, sys
from pathlib import Path

import numpy as np
import torch

sys.path.insert(0, str(Path(__file__).parent / "vendor"))
import beat_this.model.roformer as bro  # noqa: E402
from beat_this.inference import split_predict_aggregate  # noqa: E402
from beat_this.model.beat_tracker import BeatThis  # noqa: E402
from beat_this.model.postprocessor import Postprocessor  # noqa: E402
from beat_this.preprocessing import LogMelSpect  # noqa: E402
from beat_this.utils import replace_state_dict_key  # noqa: E402
from rotary_embedding_torch import RotaryEmbedding  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
CHUNK = 1500


def load(ckpt: str) -> BeatThis:
    c = torch.load(ckpt, map_location="cpu", weights_only=True)
    hp = {k: v for k, v in c["hyper_parameters"].items() if k in inspect.signature(BeatThis).parameters}
    m = BeatThis(**hp)
    m.load_state_dict(replace_state_dict_key(c["state_dict"], "model.", ""))
    return m.eval()


class Core(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, spect):
        y = self.m(spect)
        return y["beat"], y["downbeat"]


def make_coreml_friendly():
    """Same maths with plain ops (as in export_roformer.py): explicit RMS norm, matmul attention,
    rotary cos / sin as constants (every sequence length is fixed by the export)."""

    def rms_forward(self, x):
        n = torch.sqrt((x * x).sum(self.dim, keepdim=True)).clamp(min=1e-12)
        return x / n * (self.scale * self.gamma)

    bro.RMSNorm.forward = rms_forward

    def attend_forward(self, q, k, v):
        assert self.scale is None
        attn = (torch.matmul(q, k.transpose(-1, -2)) * q.shape[-1] ** -0.5).softmax(dim=-1)
        return torch.matmul(attn, v)

    bro.Attend.forward = attend_forward

    def rotate(self, t, seq_dim=None, offset=0, scale=None):
        assert offset == 0 and not self.use_xpos
        seq_dim = self.default_seq_dim if seq_dim is None else seq_dim
        assert seq_dim == -2
        n, d = t.shape[seq_dim], t.shape[-1]
        cache = self.__dict__.setdefault("_const", {})
        if (n, d) not in cache:
            with torch.no_grad():
                freqs = self.forward(self.get_seq_pos(n, device="cpu", dtype=torch.float32), seq_len=n)
            assert freqs.shape[-1] == d, "partial rotary not handled"
            cache[(n, d)] = (freqs.cos().numpy().copy(), freqs.sin().numpy().copy())
        cos, sin = (torch.from_numpy(a) for a in cache[(n, d)])
        x = t.reshape(*t.shape[:-1], d // 2, 2)
        rot = torch.cat((x[..., 1:2] * -1.0, x[..., 0:1]), dim=-1).reshape(t.shape)
        return t * cos + rot * sin

    RotaryEmbedding.rotate_queries_or_keys = rotate


def export(a):
    model = load(a.ckpt)
    core = Core(model).eval()
    torch.manual_seed(0)
    spect = torch.rand(1, CHUNK, 128) * 4
    with torch.inference_mode():
        b0, d0 = core(spect)
    make_coreml_friendly()
    with torch.inference_mode():
        b1, d1 = core(spect)
    diff = max((b0 - b1).abs().max().item(), (d0 - d1).abs().max().item())
    print(f"rewritten model vs original: max abs logit diff {diff:.2e}")
    assert diff < 1e-3, "rewrite changed the maths"

    out = ROOT / "models" / f"{a.name}.onnx"
    with torch.inference_mode():
        torch.onnx.export(core, (spect,), str(out), input_names=["spect"], output_names=["beat", "downbeat"],
                          opset_version=17, dynamo=False, do_constant_folding=True)
    meta = {"name": a.name, "checkpoint": Path(a.ckpt).name, "sample_rate": 22050, "n_fft": 1024, "hop": 441,
            "f_min": 30.0, "f_max": 11000.0, "n_mels": 128, "chunk": CHUNK, "border": 6, "fps": 50}
    out.with_suffix(".json").write_text(json.dumps(meta, indent=1))
    print(f"wrote {out} ({out.stat().st_size / 1e6:.0f} MB)")

    import onnxruntime as ort
    sess = ort.InferenceSession(str(out), providers=["CPUExecutionProvider"])
    ob, od = sess.run(None, {"spect": spect.numpy()})
    diff = max(np.abs(ob - b1.numpy()).max(), np.abs(od - d1.numpy()).max())
    print(f"onnxruntime vs torch: max abs logit diff {diff:.2e}")
    assert diff < 1e-3


def reference(a):
    import soundfile as sf
    import soxr
    from beat_this.preprocessing import load_audio

    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    signal, sr = load_audio(a.reference)
    if signal.ndim == 2:
        signal = signal.mean(1)
    if sr != 22050:
        signal = soxr.resample(signal, in_rate=sr, out_rate=22050)
    signal = signal.astype(np.float32)
    sf.write(out / "mono22k.wav", signal, 22050, subtype="FLOAT")

    model = load(a.ckpt)
    with torch.inference_mode():
        mel = LogMelSpect()(torch.from_numpy(signal))
        pred = split_predict_aggregate(mel, chunk_size=CHUNK, border_size=6, overlap_mode="keep_first", model=model)
    beat, down = pred["beat"].float(), pred["downbeat"].float()
    beats, downs = Postprocessor("minimal")(beat, down)
    mel.numpy().astype("<f4").tofile(out / "mel.f32")
    beat.numpy().astype("<f4").tofile(out / "beat.f32")
    down.numpy().astype("<f4").tofile(out / "downbeat.f32")
    (out / "beats.json").write_text(json.dumps({"beats": beats.tolist(), "downbeats": downs.tolist()}))
    print(f"{len(signal) / 22050:.1f} s, {mel.shape[0]} frames: {len(beats)} beats, {len(downs)} downbeats -> {out}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ckpt", default=str(ROOT / "models/beat_this_final0.ckpt"))
    ap.add_argument("--name", default="beat_this")
    ap.add_argument("--reference", help="audio file: write reference outputs instead of exporting")
    ap.add_argument("--out", default=str(ROOT / "data/beats_ref"))
    a = ap.parse_args()
    torch.backends.mha.set_fastpath_enabled(False)
    reference(a) if a.reference else export(a)


if __name__ == "__main__":
    main()
