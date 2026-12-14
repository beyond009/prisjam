# Prisjam

[中文说明](README.zh-CN.md)

A local-first practice app for musicians. Add a song, split it into stems (drums, bass, vocals,
guitar, piano, other) on your own computer, mute your part and play along. Prisjam finds the beats,
bars, tempo, key, chords and song sections, and draws them over the waveforms, so you can loop a
passage, slow it down or change its pitch without leaving the app. Nothing is uploaded.

![Prisjam with a song split into six stems, the chord row and the bar ruler](docs/images/screenshot-light-en-US.png)

<details>
<summary>Dark appearance and Chinese interface</summary>

![Prisjam in the dark appearance](docs/images/screenshot-dark-en-US.png)
![Prisjam with the interface in Chinese](docs/images/screenshot-light-zh-CN.png)

</details>

## What it does

- **Stems.** Splits a song into six stems with HTDemucs. Optional models redo the bass or the guitar
  for less bleed, and split the guitar into lead and rhythm.
- **Beats, bars, tempo and key.** A bar ruler over every lane, with bar numbers and the time
  signature.
- **Chords.** A chord row aligned to the bars. Click a chord to correct it. Chords follow the pitch
  shift and a per-song capo.
- **Notes and tablature.** Writes out the notes of the guitar, bass and piano stems (Basic Pitch) as
  a piano roll in their lane; guitar and bass also as tablature, with a string and fret for each
  note. Save them as MIDI or as a Guitar Pro 5 file.
- **Tablature editor.** Correct the tablature in its lane from the keyboard (frets, strings, note
  values, bends, slides, hammer-ons, palm mutes and more), with undo. Hear it through a built-in
  plucked-string synth in place of the stem. Or read it as a page: the tab set in lines with the
  rhythm, techniques, repeats and sections, following the playhead, ready to print or save as PDF.
- **Tabs from the web.** Search [gprotab.net](https://gprotab.net/) from inside the app and bring a
  Guitar Pro tab (GP3–5, .gpx or .gp) into the song: it is lined up with the recording and its
  parts matched to the guitar and bass stems. The tabs are shared by that site's users for personal
  study; the app shows where each one came from.
- **Sections.** Finds the parts of the song that repeat and labels them (Part A, Part B and so on).
  Click one to jump there, double-click to loop it; rename, add and move them as you like.
- **Practice.** A-B loops, speed and pitch, a count-in, and keyboard shortcuts. A MIDI foot pedal or
  controller can be bound to any action.
- **Your choice of appearance and language.** Light, dark or following the system; English or
  Chinese.

Planned: gradual speed-up on loops, a metronome that follows the song,
score follow, a tuner.

## Status

Early. Test builds for macOS (Apple Silicon) and Windows are on the
[Releases](https://github.com/beyond009/prisjam/releases) page; they are not signed, and the release notes
say how to open them. Or build it from source (below). It is developed on
macOS (Apple Silicon); CI builds and smoke-tests Windows and macOS and checks that both give the same results. Linux has not been tried.

The ML models run through ONNX Runtime, on the CPU or on the Apple GPU through CoreML. Everything
except model export is Rust; the UI is React in a Tauri v2 shell.

## Build and run

You need Rust (the version is pinned in `rust-toolchain.toml`; rustup picks it up), Node.js 22 and
pnpm.

```sh
scripts/dev.sh
```

That installs the UI dependencies, starts the Vite dev server and runs a debug build of the app.
On first start the app asks to download its stem splitter (115 MB); the other models are optional
and live in Settings → Models.

From mainland China, `CARGO_MIRROR=rsproxy scripts/dev.sh` fetches crates through rsproxy.cn, and
`pnpm config set registry https://registry.npmmirror.com` speeds up the UI dependencies. In the app,
Settings → Models → Download from can switch the model downloads to hf-mirror.com.

The app keeps its library in `~/Library/Application Support/dev.prisjam.app/library` on macOS.

### UI without Rust

`cd app && pnpm dev`, then open http://localhost:1420 in a browser. Outside Tauri the UI runs on
fake data (`app/src/devMock.ts`), so layout work does not need a Rust build.

## Models

The app downloads models from [huggingface.co/d0d0d9/prisjam-models](https://huggingface.co/d0d0d9/prisjam-models),
converted to ONNX with the scripts in `tools/model-lab` (same weights, no retraining). Only models
whose licence allows sharing them are hosted there. The other two can be added from a file you
already have, in Settings → Models.

| Model | Used for | Authors | Licence | Downloadable |
|---|---|---|---|---|
| [HTDemucs 6s](https://github.com/facebookresearch/demucs) | Stems (required) | Alexandre Défossez / Meta AI | MIT | Yes |
| [HTDemucs ft, bass](https://github.com/facebookresearch/demucs) | Better bass | Alexandre Défossez / Meta AI | MIT | Yes |
| [Beat This!](https://github.com/CPJKU/beat_this) | Beats, bars, tempo, key | Foscarin, Schlüter, Widmer / JKU Linz | MIT | Yes |
| [Large-Vocabulary Chord Recognition](https://github.com/music-x-lab/ISMIR2019-Large-Vocabulary-Chord-Recognition) | Chords | Jiang, Chen, Li, Xia / Music X Lab | MIT | Yes |
| [Mel-Band RoFormer guitar](https://huggingface.co/becruily/mel-band-roformer-guitar) | Better guitar | becruily | Free for non-commercial use, no licence file | Yes, from the author's page |
| [Mel-Band RoFormer lead/rhythm guitar](https://huggingface.co/listra92/MyModels) | Lead and rhythm guitar | listra92 | OpenRAIL++ (stated on the author's repository) | Yes, from the author's page |

For the last two we host only the network graph (no weights). The app downloads the weights from
the author's own Hugging Face page, checks them against a pinned SHA-256 and sets the model up on
your computer (`crates/infer/src/torch_ckpt.rs` reads the checkpoint without running any of its
pickled code). `docs/model-permission-requests.md` has the requests to those two authors. Code vendored from
other projects for model export is under `tools/model-lab/vendor/`, each with its licence and a
NOTICE.

## Layout

| Path | What |
|---|---|
| `crates/audio-io` | Decode mp3/m4a/flac/wav/ogg (symphonia, gapless), resample (rubato), WAV read/write |
| `crates/infer` | ONNX Runtime sessions with explicit device choice (CPU / CoreML GPU / Neural Engine / DirectML) |
| `crates/separate` | HTDemucs and Mel-Band RoFormer separation: Rust STFT/iSTFT and chunking around an ONNX core |
| `crates/analyze` | Beats and downbeats (Beat This!, Rust log-mel and peak picking), tempo, meter, key, chords, sections |
| `crates/score` | The score (tablature with rhythm): Guitar Pro reading (GP3–5, .gpx, .gp) and GP5 writing, edits, plucked-string synth, alignment to a recording |
| `crates/playback` | Native multi-stem player (cpal): gain, mute and solo per stem, tempo and pitch, loops, count-in |
| `crates/cli` | `prisjam` developer CLI: `separate`, `decode`, `analyze`, `play-check` |
| `app/` | Desktop app: Tauri v2 shell (`app/src-tauri`) and React UI (`app/src`) |
| `tools/model-lab/` | Python, dev only and never shipped: export models to ONNX, reference outputs, comparisons |
| `tools/release/` | Builds the model manifest (`app/src-tauri/models.json`) |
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

## Licence

Prisjam's code is licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option. The models are not part of this repository and keep their own
licences (see Models).

The amp captures and cabinet impulse responses built into the rig (`app/src-tauri/tones/`) come
from TONE3000's open-source [nam-wasm](https://github.com/tone-3000/nam-wasm) library, under the
MIT licence; see that folder's README.

Unless you say otherwise, any contribution you submit for inclusion is dual-licensed as above,
without any additional terms.
