# Prisjam

A local-first practice app for musicians. Drop in a song, split it into stems
(drums, bass, vocals, guitar, piano, other) on your own machine, then mute your part and play along.
It finds the beats, bars, tempo and key, and draws the bar grid over the waves.
Planned next: chord detection, MIDI and Guitar Pro export, and practice tools
(A-B loops with gradual speed-up, a metronome that follows the song, score follow, tuner).

Everything except model export is Rust. The ML models run through ONNX Runtime on the CPU, or on
the Apple GPU through CoreML.

## Layout

| Path | What |
|---|---|
| `crates/audio-io` | Decode mp3/m4a/flac/wav/ogg (symphonia, gapless), resample (rubato), WAV read/write |
| `crates/infer` | ONNX Runtime sessions with explicit device choice (CPU / CoreML GPU / Neural Engine) |
| `crates/separate` | HTDemucs separation: Rust STFT/iSTFT and chunking around an ONNX core |
| `crates/analyze` | Beats + downbeats (Beat This! in ONNX, Rust log-mel and peak picking), tempo, meter, key (chroma + Temperley profiles) |
| `crates/playback` | Native multi-stem player (cpal): gain, mute and solo per stem, play/pause/seek |
| `crates/cli` | `prisjam` developer CLI: `separate`, `decode`, `play-check` |
| `app/` | Desktop app: Tauri v2 shell (`app/src-tauri`) + React UI (`app/src`) |
| `tools/model-lab/` | Python, dev only and never shipped: export models to ONNX, reference outputs, comparisons |
| `spikes/demucs-ort/` | The original feasibility spike and its benchmark notes |

## First-time setup

```sh
# 1. export the separation models (needs uv; downloads the Demucs weights)
cd tools/model-lab && uv sync
uv run export_htdemucs.py --model htdemucs_6s --out ../../models   # 6 stems, the app's default
uv run export_htdemucs.py --model htdemucs    --out ../../models   # 4 stems, used by the checks
uv run export_beat_this.py           # beat tracker (needs models/beat_this_final0.ckpt, see vendor/beat_this/NOTICE.md)
cd ../..

# 2. run the app (Rust 1.95 is pinned in rust-toolchain.toml; needs pnpm)
scripts/dev.sh                      # or: CARGO_MIRROR=rsproxy scripts/dev.sh
```

The app keeps its library in `~/Library/Application Support/dev.prisjam.app/library` on macOS.

## Checks

```sh
cargo test --release -p separate -p audio-io              # STFT/resampler unit tests
cargo run --release -p cli -- play-check data/test.mp3     # opens the audio output, plays silently
spikes/demucs-ort/bench.sh data/test_3min.wav bench        # Rust vs PyTorch separation, CPU and GPU
cd app && pnpm typecheck
```

Any change to `crates/analyze/src/{mel,beats}.rs` must keep the beat tracker identical to PyTorch:

```sh
cd tools/model-lab
uv run export_beat_this.py --reference ../../data/test_3min.wav --out ../../data/beats_ref_3min
(cd ../.. && cargo run --release -p cli -- analyze data/beats_ref_3min/mono22k.wav --dump data/beats_rust_3min)
uv run compare_beats.py ../../data/beats_ref_3min ../../data/beats_rust_3min   # today: logits 1e-4, beats identical
```

Songs shorter than 30 s are zero-padded to the model's fixed 1500 frames, so there a beat can move
by one frame (20 ms) compared with PyTorch.

Any change to `crates/separate` must keep `tools/model-lab/compare.py` above 40 dB against PyTorch.
Today it gets 54 dB on CPU and 78 dB on GPU.

## Measured on an M3 Max (3-minute song)

| | Separation | Model load |
|---|---|---|
| PyTorch CPU | 59.7 s | – |
| Rust CPU | 25.8 s | 0.24 s |
| Rust CoreML GPU | 6.9 s | ~28 s first time; the app keeps the model loaded |

## UI without Rust

`cd app && pnpm dev`, then open http://localhost:1420 in a browser. Outside Tauri the UI runs on
fake data (`app/src/devMock.ts`), so layout work does not need a Rust build.

## Gotchas

- `ort` must stay on feature `api-21`. See `crates/infer/src/lib.rs`.
- If a proxy is configured in git but not running, Cargo fails. Use `CARGO_HTTP_PROXY=""`.
