<p align="center">
  <img src="docs/images/icon.png" width="96" height="96" alt="">
</p>

<h1 align="center">Prisjam</h1>

<p align="center">
  Split a song into its instruments, mute your part and play along.<br>
  Tabs, a rig and a practice loop in one app, all on your own computer.
</p>

<p align="center">
  <a href="https://github.com/beyond009/prisjam/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/beyond009/prisjam?label=release&color=8a6a3a"></a>
  <img alt="macOS and Windows" src="https://img.shields.io/badge/macOS%20(Apple%20Silicon)%20%7C%20Windows-5b6e78">
  <a href="#licence"><img alt="MIT or Apache-2.0" src="https://img.shields.io/badge/licence-MIT%20%2F%20Apache--2.0-6b7a5a"></a>
</p>

<p align="center">
  <a href="https://github.com/beyond009/prisjam/releases/latest"><b>Download</b></a>
  &nbsp;&nbsp;|&nbsp;&nbsp;
  <a href="README.zh-CN.md">中文说明</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/screenshot-dark-en-US.png">
  <img src="docs/images/screenshot-light-en-US.png" alt="A song split into six stems, with the chord row and the bar ruler over the waveforms">
</picture>

Nothing is uploaded. The stem splitter, the beat and chord finders and the note finder run on your
machine (CPU, or the Apple GPU through CoreML).

## Play along with a recording

Add an mp3, m4a, flac, wav or ogg file. Prisjam splits it into **six stems** (drums, bass, vocals,
guitar, piano, the rest) and finds the **beats, bars, tempo, key, chords and sections**. They are
drawn over the waveforms, so you can see where you are.

- Mute or solo any stem, or turn it down.
- Click a section to jump there, double-click to loop it. Rename, add and move sections as you like.
- Correct a chord with a click. Chords follow the pitch shift and a capo you set for the song.
- Optional models redo the bass or the guitar with less bleed, and split the guitar into lead and
  rhythm.

## Read the tab, hear it, fix it

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/tab-page-en-dark.png">
  <img src="docs/images/tab-page-en-light.png" alt="A tab page with chord diagrams on top and two parts, one staff under the other">
</picture>

- **Tabs from the song.** Prisjam writes out the guitar, bass, piano and drum stems as notes, and
  the guitar and bass as tablature with a string and fret for each note.
- **Tabs from files.** Open Guitar Pro files (GP3, GP4, GP5, .gpx, .gp), or search
  [gprotab.net](https://gprotab.net/) from inside the app. A downloaded tab is lined up with the
  recording and its parts matched to the stems. The tabs are shared by that site's users for
  personal study; the app shows where each one came from.
- **Read it as a page.** The tab is set in lines with the rhythm, techniques, repeats and sections,
  and follows the playhead. Put several parts on the page at once, one staff under another. Chord
  diagrams sit above the music. Print it or save it as a PDF.
- **Hear every part.** Each part plays through a built-in SoundFont (steel, clean and distorted
  guitar, bass and a drum kit), or through the rig below.
- **Edit from the keyboard.** Frets, strings, note values, bends, slides, hammer-ons, palm mutes,
  vibrato, grace notes, tremolo picking, strums and the whammy bar, with undo. Save as Guitar Pro 5
  or MIDI.

## Play it through a rig

<img src="docs/images/rig-en.png" alt="The rig: a guitar, an overdrive, an amp, a cabinet, a delay and the room">

A pedalboard, an amp and a cabinet for each guitar or bass part. 14 pedals (gate, compressor,
boost, overdrive, distortion, fuzz, wah, EQ, chorus, flanger, phaser, tremolo, delay and reverb), a
built-in amp with clean, crunch, high-gain and bass voicings, and a speaker with a microphone you
move. Drag pedals to reorder them; delays can follow the tempo.

For a real amp, load a [NAM](https://www.neuralampmodeler.com/) capture and a cabinet impulse
response. Five captures and two cabinets come with the app, and you can find more on
[TONE3000](https://www.tone3000.com/) without leaving it.

## Practise

- A-B loops, speed from 25% to 150%, pitch shift up to an octave either way, and a count-in.
- A metronome on every beat, and a speed trainer that speeds the loop up each time round.
- Keyboard shortcuts for everything. A MIDI foot pedal or controller can be bound to any action.
- Export the stems you hear, the tablature or MIDI.
- Light, dark or following the system; English or Chinese.

## Download

Test builds for **macOS (Apple Silicon)** and **Windows (x64)** are on the
[Releases](https://github.com/beyond009/prisjam/releases/latest) page. Linux has not been tried.

### macOS

Prisjam runs on Macs with Apple Silicon (M1 and later). Pick one of three ways:

- **Homebrew**, which also keeps it up to date:

  ```sh
  brew install --cask beyond009/tap/prisjam
  ```

- **One line in Terminal**, without Homebrew. It downloads the latest release, checks it against
  the SHA-256 GitHub lists, puts Prisjam in Applications and opens it; run it again to update.

  ```sh
  curl -fsSL https://github.com/beyond009/prisjam/releases/latest/download/install-macos.sh | bash
  ```

  If the download is slow from mainland China, put a GitHub download mirror in front:
  `curl -fsSL … | PRISJAM_MIRROR=https://ghfast.top/ bash`. The checksum still comes from GitHub.

- **The disk image.** Download `Prisjam_<version>_aarch64.dmg`, open it and drag Prisjam onto
  Applications. The app is not yet signed by an Apple developer account, so the first time macOS
  says it can't verify Prisjam: choose **Done**, then open **System Settings → Privacy & Security**,
  scroll down to the line saying Prisjam was blocked and choose **Open Anyway**. macOS asks only once.

  On macOS 14 and earlier, right-click Prisjam in Applications and choose **Open** instead.

### Windows

Run `Prisjam_<version>_x64-setup.exe`. If SmartScreen warns about it, choose **More info → Run
anyway**.

### First start

On first start the app asks to download its stem splitter (115 MB). The other models are optional
and live in Settings → Models. From mainland China, Settings → Models → Download from can switch
the downloads to hf-mirror.com.

The app keeps its library in `~/Library/Application Support/dev.prisjam.app/library` on macOS.

## Build from source

You need Rust (the version is pinned in `rust-toolchain.toml`; rustup picks it up), Node.js 22 and
pnpm.

```sh
scripts/dev.sh
```

That installs the UI dependencies, starts the Vite dev server and runs a debug build of the app.
From mainland China, `CARGO_MIRROR=rsproxy scripts/dev.sh` fetches crates through rsproxy.cn, and
`pnpm config set registry https://registry.npmmirror.com` speeds up the UI dependencies.

To work on the UI without Rust: `cd app && pnpm dev`, then open http://localhost:1420. Outside
Tauri the UI runs on fake data (`app/src/devMock.ts`).

Everything except model export is Rust; the UI is React in a Tauri v2 shell. CI builds and
smoke-tests Windows and macOS and checks that both give the same results. The code layout, the
checks against PyTorch and the benchmarks are in [docs/development.md](docs/development.md).

## Models

The app downloads models from
[huggingface.co/d0d0d9/prisjam-models](https://huggingface.co/d0d0d9/prisjam-models), converted to
ONNX with the scripts in `tools/model-lab` (same weights, no retraining).

| Model | Used for | Authors | Licence | Downloadable |
|---|---|---|---|---|
| [HTDemucs 6s](https://github.com/facebookresearch/demucs) | Stems (required) | Alexandre Défossez / Meta AI | MIT | Yes |
| [HTDemucs ft, bass](https://github.com/facebookresearch/demucs) | Better bass | Alexandre Défossez / Meta AI | MIT | Yes |
| [Beat This!](https://github.com/CPJKU/beat_this) | Beats, bars, tempo, key | Foscarin, Schlüter, Widmer / JKU Linz | MIT | Yes |
| [Large-Vocabulary Chord Recognition](https://github.com/music-x-lab/ISMIR2019-Large-Vocabulary-Chord-Recognition) | Chords | Jiang, Chen, Li, Xia / Music X Lab | MIT | Yes |
| [Basic Pitch](https://github.com/spotify/basic-pitch) | Notes | Bittner, Bosch, Rubinstein, Meseguer-Brocal, Ewert / Spotify | Apache-2.0 | Yes |
| [ADTOF](https://github.com/MZehren/ADTOF) | Drums | Zehren, Alunno, Bientinesi; PyTorch conversion by Xavier Riley | CC BY-NC-SA 4.0 | Yes |
| [Mel-Band RoFormer guitar](https://huggingface.co/becruily/mel-band-roformer-guitar) | Better guitar | becruily | Free for non-commercial use, no licence file | Yes, from the author's page |
| [Mel-Band RoFormer lead/rhythm guitar](https://huggingface.co/listra92/MyModels) | Lead and rhythm guitar | listra92 | OpenRAIL++ (stated on the author's repository) | Yes, from the author's page |

For the last two we host only the network graph (no weights). The app downloads the weights from
the author's own Hugging Face page, checks them against a pinned SHA-256 and sets the model up on
your computer (`crates/infer/src/torch_ckpt.rs` reads the checkpoint without running any of its
pickled code). `docs/model-permission-requests.md` has the requests to those two authors. Code
vendored from other projects for model export is under `tools/model-lab/vendor/`, each with its
licence and a NOTICE.

## Licence

Prisjam's code is licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option. The models are not part of this repository and keep their own
licences (see Models).

What ships with the app keeps its own licence too:

- The amp captures and cabinet impulse responses (`app/src-tauri/tones/`) come from TONE3000's
  open-source [nam-wasm](https://github.com/tone-3000/nam-wasm) library, under the MIT licence.
- The SoundFont (`app/src-tauri/sounds/`) is cut from
  [GeneralUser GS](https://www.schristiancollins.com/generaluser) by S. Christian Collins, under its
  licence.

Each folder's README has the details.

Unless you say otherwise, any contribution you submit for inclusion is dual-licensed as above,
without any additional terms.
