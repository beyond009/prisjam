"""Basic Pitch (Spotify, ICASSP 2022, Apache-2.0): note transcription for any instrument.
The ONNX file Spotify ships is used as is, with its TensorFlow tensor names replaced by readable
ones. Windowing and note creation run in Rust (crates/analyze/src/notes.rs).

    uv run export_basic_pitch.py NMP_ONNX [--name basic_pitch]
    uv run export_basic_pitch.py --reference SONG.wav --out ../../data/notes_ref

NMP_ONNX is basic_pitch/saved_models/icassp_2022/nmp.onnx from github.com/spotify/basic-pitch
(sha256 below).

ONNX graph:   audio (B, 43844, 1) float32, mono 22050 Hz, 2 s windows less one hop
          ->  note (B, 172, 88), onset (B, 172, 88)  per semitone A0..C8, 86 frames/s, sigmoid
              contour (B, 172, 264)                  per third of a semitone

--reference writes what Rust must reproduce for one song (the post-processing is the vendored
note_creation.py from the upstream repo, vendor/basic_pitch):
  mono22k.f32         the soxr-resampled mono signal as librosa.load gives it (Rust reads it as is)
  note.f32, onset.f32 (T, 88), contour.f32 (T, 264): unwrapped model output, as run_inference
  notes.json          [[start_s, end_s, midi, amplitude, bends or null], ...] with the defaults of
                      basic_pitch.inference.predict (onset 0.5, frame 0.3, 127.7 ms, melodia trick)
"""
import argparse, hashlib, json, sys, types
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[2]
SHA256 = "2c3c1d144bfa61ad236e92e169c13535c880469a12a047d4e73451f2c059a0ec"
NAMES = {  # TensorFlow serving names -> ours
    "serving_default_input_2:0": "audio",
    "StatefulPartitionedCall:1": "note",
    "StatefulPartitionedCall:2": "onset",
    "StatefulPartitionedCall:0": "contour",
}

# as basic_pitch.constants / inference
SR, HOP, WINDOW = 22050, 256, 43844
OVERLAP_FRAMES = 30


def export(src: Path, name: str):
    import onnx

    digest = hashlib.sha256(src.read_bytes()).hexdigest()
    assert digest == SHA256, f"{src}: sha256 {digest}, expected the icassp_2022 model {SHA256}"
    m = onnx.load(str(src))
    for v in list(m.graph.input) + list(m.graph.output):
        v.name = NAMES[v.name]
    for n in m.graph.node:
        n.input[:] = [NAMES.get(x, x) for x in n.input]
        n.output[:] = [NAMES.get(x, x) for x in n.output]
    onnx.checker.check_model(m)
    out = ROOT / "models" / f"{name}.onnx"
    onnx.save(m, str(out))
    meta = {
        "name": name,
        "source": "spotify/basic-pitch icassp_2022 nmp.onnx",
        "sample_rate": SR,
        "hop": HOP,
        "window": WINDOW,
        "frames_per_window": 172,
        "overlap_frames": OVERLAP_FRAMES,
        "min_midi": 21,
        "bins_per_semitone_contour": 3,
    }
    out.with_suffix(".json").write_text(json.dumps(meta, indent=1) + "\n")
    print(f"wrote {out} and {out.with_suffix('.json').name}")


def run_model(path: Path, audio: np.ndarray) -> dict:
    """basic_pitch.inference.run_inference, on the renamed graph."""
    import onnxruntime as ort

    sess = ort.InferenceSession(str(path), providers=["CPUExecutionProvider"])
    overlap_len = OVERLAP_FRAMES * HOP
    hop_size = WINDOW - overlap_len
    x = np.concatenate([np.zeros(overlap_len // 2, np.float32), audio])
    outs = {"note": [], "onset": [], "contour": []}
    for i in range(0, x.shape[0], hop_size):
        w = x[i : i + WINDOW]
        w = np.pad(w, [0, WINDOW - len(w)])[None, :, None].astype(np.float32)
        for k, v in zip(outs, sess.run(list(outs), {"audio": w})):
            outs[k].append(v)
    n_olap = OVERLAP_FRAMES // 2
    n_keep = int(len(audio) / hop_size * (172 - OVERLAP_FRAMES))
    res = {}
    for k, v in outs.items():
        v = np.concatenate(v)[:, n_olap:-n_olap, :]
        res[k] = v.reshape(-1, v.shape[2])[:n_keep]
    return res


def _placeholder(name: str):
    if name.startswith("__"):
        raise AttributeError(name)
    return object


def reference(song: Path, out: Path, model: Path):
    import librosa

    # note_creation imports these for sonification and MIDI writing, which we don't call
    # (their names still appear in annotations, so any attribute resolves to a placeholder)
    for mod in ("resampy", "pretty_midi"):
        stub = types.ModuleType(mod)
        stub.__getattr__ = _placeholder
        sys.modules.setdefault(mod, stub)
    sys.path.insert(0, str(Path(__file__).parent / "vendor" / "basic_pitch"))
    from basic_pitch import note_creation as nc

    out.mkdir(parents=True, exist_ok=True)
    audio, _ = librosa.load(str(song), sr=SR, mono=True)
    audio.astype("<f4").tofile(out / "mono22k.f32")
    o = run_model(model, audio)
    for k, v in o.items():
        v.astype("<f4").tofile(out / f"{k}.f32")

    # basic_pitch.inference.predict -> note_creation.model_output_to_notes, without the MIDI file
    min_note_len = int(np.round(127.70 / 1000 * (SR / HOP)))
    notes = nc.output_to_notes_polyphonic(
        o["note"].copy(), o["onset"].copy(), onset_thresh=0.5, frame_thresh=0.3, min_note_len=min_note_len,
        infer_onsets=True, max_freq=None, min_freq=None, melodia_trick=True,
    )
    notes = nc.get_pitch_bends(o["contour"], notes)
    times = nc.model_frames_to_time(o["contour"].shape[0])
    events = [
        [float(times[s]), float(times[e]), int(p), float(a), [int(b) for b in bends] if bends else None]
        for s, e, p, a, bends in notes
    ]
    (out / "notes.json").write_text(json.dumps({"frames": int(o["note"].shape[0]), "notes": events}))
    print(f"{len(audio) / SR:.1f}s, {o['note'].shape[0]} frames, {len(events)} notes -> {out}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("src", nargs="?", help="nmp.onnx from the basic-pitch repo")
    ap.add_argument("--name", default="basic_pitch")
    ap.add_argument("--reference", help="write reference outputs for this song")
    ap.add_argument("--out", default=str(ROOT / "data" / "notes_ref"))
    a = ap.parse_args()
    if a.reference:
        reference(Path(a.reference), Path(a.out), ROOT / "models" / f"{a.name}.onnx")
    else:
        export(Path(a.src), a.name)


if __name__ == "__main__":
    main()
