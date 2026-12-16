# Developing Prisjam

How the code is laid out, the checks to run, and what was measured. Building and running the app
is in the [README](../README.md#build-from-source).

## Layout

| Path | What |
|---|---|
| `crates/audio-io` | Decode mp3/m4a/flac/wav/ogg (symphonia, gapless), resample (rubato), WAV read/write |
| `crates/infer` | ONNX Runtime sessions with explicit device choice (CPU / CoreML GPU / Neural Engine / DirectML) |
| `crates/separate` | HTDemucs and Mel-Band RoFormer separation: Rust STFT/iSTFT and chunking around an ONNX core |
| `crates/analyze` | Beats and downbeats (Beat This!, Rust log-mel and peak picking), tempo, meter, key, chords, sections, notes, drums |
| `crates/score` | The score (tablature with rhythm): Guitar Pro reading (GP3–5, .gpx, .gp) and GP5 writing, edits, SoundFont and plucked-string synth, the rig (pedals, amp, cabinet, NAM captures), alignment to a recording |
| `crates/playback` | Native multi-stem player (cpal): gain, mute and solo per stem, tempo and pitch, loops, count-in |
| `crates/cli` | `prisjam` developer CLI: `separate`, `decode`, `analyze`, `play-check`, `score` |
| `app/` | Desktop app: Tauri v2 shell (`app/src-tauri`) and React UI (`app/src`) |
| `tools/model-lab/` | Python, dev only and never shipped: export models to ONNX, reference outputs, comparisons |
| `tools/release/` | Builds the model manifest (`app/src-tauri/models.json`) |
| `tools/soundfont/` | Cuts the built-in SoundFont out of GeneralUser GS |
| `spikes/demucs-ort/` | The original feasibility spike and its benchmark notes |

## Checks

```sh
cargo test --release --workspace
cd app && pnpm typecheck
```

The checks below compare the Rust code with PyTorch and need the models exported locally
(needs [uv](https://docs.astral.sh/uv/)):

```sh
cd tools/model-lab && uv sync
uv run export_htdemucs.py --model htdemucs_6s --out ../../models   # 6 stems, the app's default
uv run export_htdemucs.py --model htdemucs    --out ../../models   # 4 stems, used by the checks
uv run export_beat_this.py           # beat tracker (needs models/beat_this_final0.ckpt, see vendor/beat_this/NOTICE.md)
```

Any change to `crates/separate` must keep `tools/model-lab/compare.py` above 40 dB against
PyTorch. Today it gets 54 dB on CPU and 78 dB on GPU.

Any change to `crates/analyze/src/{mel,beats}.rs` must keep the beat tracker identical to PyTorch:

```sh
cd tools/model-lab
uv run export_beat_this.py --reference ../../data/test_3min.wav --out ../../data/beats_ref_3min
(cd ../.. && cargo run --release -p cli -- analyze data/beats_ref_3min/mono22k.wav --dump data/beats_rust_3min)
uv run compare_beats.py ../../data/beats_ref_3min ../../data/beats_rust_3min   # today: logits 1e-4, beats identical
```

Songs shorter than 30 s are zero-padded to the model's fixed 1500 frames, so there a beat can move
by one frame (20 ms) compared with PyTorch.

## Measured on an M3 Max (3-minute song)

| | Separation | Model load |
|---|---|---|
| PyTorch CPU | 59.7 s | – |
| Rust CPU | 25.8 s | 0.24 s |
| Rust CoreML GPU | 6.9 s | ~28 s first time; the app keeps the model loaded |

## Gotchas

- `ort` must stay on feature `api-21`. See `crates/infer/src/lib.rs`.
- If a proxy is configured in git but not running, Cargo fails. Use `CARGO_HTTP_PROXY=""`.
