//! Native multi-stem player on cpal.
//!
//! The audio callback never blocks: transport and per-stem controls are atomics, and the stem
//! buffers are swapped in as an `Arc` behind a mutex the callback only `try_lock`s.
//! Stems are resampled once, at load time, to the output device's own rate (we never change the
//! device's rate, which on macOS would affect every other app).

mod engine;

use anyhow::{anyhow, bail, ensure, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use engine::{Engine, Shared};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Arc};

/// A stem to load: name, stereo samples, sample rate.
pub struct StemInput {
    pub name: String,
    pub channels: [Vec<f32>; 2],
    pub sample_rate: u32,
}

struct Control {
    gain: AtomicU32, // f32 bits
    mute: AtomicBool,
    solo: AtomicBool,
}

impl Default for Control {
    fn default() -> Self {
        Self { gain: AtomicU32::new(1f32.to_bits()), mute: AtomicBool::new(false), solo: AtomicBool::new(false) }
    }
}

/// Stems are held as 16-bit samples scaled by SAMPLE_SCALE: half the memory of f32 (a 4-minute
/// song with 8 stems at 48 kHz is ~0.4 GB instead of ~0.8 GB). The stems are 16-bit FLAC on disk
/// anyway; the step after resampling is far below hearing.
struct Tracks {
    frames: usize,
    stems: Vec<Arc<[Vec<i16>; 2]>>,
    controls: Vec<Arc<Control>>,
    names: Vec<String>,
    /// The same song as the tracks before, with a stem added or replaced (`put_stem`): playback
    /// carries on where it is.
    continues: bool,
}

/// What the player is doing, for the UI.
#[derive(Debug, Clone, Copy, Default)]
pub struct Status {
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    /// Count-in beats still to come (0 when not counting in).
    pub counting: u32,
    /// Times the loop has come round since it was set or playback was moved.
    pub passes: u32,
}

/// ±2.0 fits (-6 dB headroom, as the stems are stored): louder samples are clipped.
const SAMPLE_SCALE: f32 = 16384.0;

fn to_i16(x: &[f32]) -> Vec<i16> {
    x.iter().map(|&v| (v * SAMPLE_SCALE).round().clamp(-32768.0, 32767.0) as i16).collect()
}

/// Stems resampled to an output rate and packed, ready for `Player::install`.
pub struct Prepared {
    rate: u32,
    frames: usize,
    stems: Vec<Arc<[Vec<i16>; 2]>>,
    names: Vec<String>,
}

/// Resamples `stems` to `rate` (the player's `rate()`), a thread per stem.
pub fn prepare(stems: Vec<StemInput>, rate: u32) -> Result<Prepared> {
    let names: Vec<String> = stems.iter().map(|s| s.name.clone()).collect();
    let bufs: Vec<Result<Packed>> = std::thread::scope(|s| {
        let jobs: Vec<_> = stems.into_iter().map(|stem| s.spawn(move || pack(stem, rate))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err(anyhow!("resampling thread panicked")))).collect()
    });
    Ok(Prepared::new(rate, names, bufs.into_iter().collect::<Result<Vec<_>>>()?))
}

/// A stem as the player keeps it: resampled to its rate, 16 bits a sample.
pub type Packed = Arc<[Vec<i16>; 2]>;

/// `stem` resampled to `rate` and packed. Its float samples are let go of here, so stems made
/// one after another and packed as they come take half the memory.
pub fn pack(stem: StemInput, rate: u32) -> Result<Packed> {
    let [l, r] = stem.channels;
    let a = audio_io::Audio { sample_rate: stem.sample_rate, channels: vec![l, r] };
    let a = if stem.sample_rate == rate {
        a
    } else {
        audio_io::resample(&a, rate).with_context(|| format!("resample stem {}", stem.name))?
    };
    Ok(Arc::new(a.into_stereo()?.map(|ch| to_i16(&ch))))
}

impl Prepared {
    /// Stems packed for `rate` (by `pack`), with their names.
    pub fn new(rate: u32, names: Vec<String>, stems: Vec<Packed>) -> Prepared {
        let frames = stems.iter().map(|b| b[0].len()).max().unwrap_or(0);
        Prepared { rate, frames, stems, names }
    }
}

pub struct Player {
    shared: Arc<Shared>,
    rate: u32,
    device_name: String,
    _stop: mpsc::Sender<()>, // dropping it ends the audio thread (and the stream)
}

impl Player {
    /// Opens the default output device. The cpal stream lives on its own thread because it is
    /// not `Send` on every platform.
    pub fn new() -> Result<Self> {
        let shared = Arc::new(Shared::new());
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, String)>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let sh = shared.clone();
        std::thread::Builder::new().name("audio-out".into()).spawn(move || match open_stream(sh) {
            Ok((stream, rate, name)) => {
                let _ = ready_tx.send(Ok((rate, name)));
                let _ = stop_rx.recv(); // blocks until the Player is dropped
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })?;
        let (rate, device_name) = ready_rx.recv().context("audio thread died")??;
        Ok(Self { shared, rate, device_name, _stop: stop_tx })
    }

    pub fn device(&self) -> (&str, u32) {
        (&self.device_name, self.rate)
    }

    /// Replaces what is playing. Stops playback and rewinds.
    pub fn load(&self, stems: Vec<StemInput>) -> Result<()> {
        self.install(prepare(stems, self.rate)?)
    }

    /// The output device's sample rate: what `prepare` resamples to.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// `load` for stems already made ready by `prepare`: quick, so a caller that shares the
    /// player behind a lock holds it only for the swap, not for the resampling.
    pub fn install(&self, ready: Prepared) -> Result<()> {
        ensure!(ready.rate == self.rate, "the audio output changed while the song was loading");
        let controls = ready.stems.iter().map(|_| Arc::new(Control::default())).collect();
        let tracks = Arc::new(Tracks {
            frames: ready.frames,
            stems: ready.stems,
            controls,
            names: ready.names,
            continues: false,
        });
        self.shared.playing.store(false, Relaxed);
        let old = self.shared.tracks.lock().map_err(|_| anyhow!("player lock poisoned"))?.replace(tracks);
        self.shared.pos.store(0, Relaxed);
        self.shared.passes.store(0, Relaxed);
        // the callback hands its own copy of the old song back (see `retire`); until it has, hold
        // ours there too, so the buffers are never freed on the audio thread
        if let Some(old) = old {
            self.shared.retire(old);
        }
        Ok(())
    }

    /// Adds a stem to what is loaded, or replaces the one of the same name, without stopping or
    /// moving playback; the song's length stays as it is. A new stem starts muted. Returns its index.
    pub fn put_stem(&self, stem: StemInput) -> Result<usize> {
        let name = stem.name.clone();
        let buf = pack(stem, self.rate)?;
        self.put_packed(name, buf)
    }

    /// `put_stem` for a stem already packed for the player's rate.
    pub fn put_packed(&self, name: String, buf: Packed) -> Result<usize> {
        let cur = self.tracks().context("nothing loaded")?;
        let (mut stems, mut controls, mut names) = (cur.stems.clone(), cur.controls.clone(), cur.names.clone());
        let index = match names.iter().position(|n| *n == name) {
            Some(i) => {
                stems[i] = buf;
                i
            }
            None => {
                stems.push(buf);
                let c = Control::default();
                c.mute.store(true, Relaxed);
                controls.push(Arc::new(c));
                names.push(name);
                stems.len() - 1
            }
        };
        let next = Arc::new(Tracks { frames: cur.frames, stems, controls, names, continues: true });
        let old = self.shared.tracks.lock().map_err(|_| anyhow!("player lock poisoned"))?.replace(next);
        // as in `install`: a replaced stem's audio must not be freed on the audio thread
        if let Some(old) = old {
            self.shared.retire(old);
        }
        Ok(index)
    }

    /// Index of the loaded stem with this name.
    pub fn stem_index(&self, name: &str) -> Option<usize> {
        self.tracks()?.names.iter().position(|n| n == name)
    }

    pub fn play(&self) {
        if self.position_secs() >= self.duration_secs() {
            self.seek(0.0); // pressing play at the end restarts
        }
        self.shared.playing.store(true, Relaxed);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    pub fn seek(&self, secs: f64) {
        let frames = self.tracks().map_or(0, |t| t.frames) as u64;
        let p = ((secs.max(0.0) * self.rate as f64) as u64).min(frames);
        self.shared.pos.store(p, Relaxed);
        self.shared.seek_to.store(p, Relaxed);
    }

    /// Playback speed without changing pitch: 0.25 to 2 (1 = as recorded).
    pub fn set_speed(&self, speed: f32) {
        self.shared.speed.store(speed.clamp(0.25, 2.0).to_bits(), Relaxed);
    }

    /// Transposition in semitones, -12 to 12, without changing speed.
    pub fn set_pitch(&self, semitones: f32) {
        self.shared.semitones.store(semitones.clamp(-12.0, 12.0).to_bits(), Relaxed);
    }

    /// Loop between two times (seconds), or stop looping. Resets the pass count.
    pub fn set_loop(&self, range: Option<(f64, f64)>) {
        let f = |s: f64| (s.max(0.0) * self.rate as f64) as u64;
        match range {
            Some((a, b)) if b > a => {
                self.shared.loop_a.store(f(a), Relaxed);
                self.shared.loop_b.store(f(b), Relaxed);
                self.shared.loop_on.store(true, Relaxed);
            }
            _ => self.shared.loop_on.store(false, Relaxed),
        }
        self.shared.passes.store(0, Relaxed);
    }

    /// Clicks before playback starts (and before each pass of a loop): `beats` beats at `bpm`
    /// (scaled by the playback speed). `bpm` of `None` turns it off.
    pub fn set_count_in(&self, bpm: Option<f32>, beats: u32) {
        let beat = bpm.filter(|b| *b > 20.0).map_or(0, |b| (60.0 / b as f64 * self.rate as f64) as u64);
        self.shared.beat_frames.store(beat, Relaxed);
        self.shared.count_beats.store(beats.clamp(1, 16), Relaxed);
        self.shared.count_in.store(beat > 0, Relaxed);
    }

    pub fn status(&self) -> Status {
        self.shared.free_retired();
        Status {
            position: self.position_secs(),
            duration: self.duration_secs(),
            playing: self.is_playing(),
            counting: self.shared.counting.load(Relaxed),
            passes: self.shared.passes.load(Relaxed),
        }
    }

    pub fn position_secs(&self) -> f64 {
        self.shared.pos.load(Relaxed) as f64 / self.rate as f64
    }

    pub fn duration_secs(&self) -> f64 {
        self.tracks().map_or(0.0, |t| t.frames as f64 / self.rate as f64)
    }

    /// Sets stem `index`'s gain (linear, 0..=2), mute and solo.
    pub fn set_stem(&self, index: usize, gain: f32, mute: bool, solo: bool) -> Result<()> {
        let tracks = self.tracks().context("nothing loaded")?;
        let Some(c) = tracks.controls.get(index) else { bail!("no stem {index}") };
        c.gain.store(gain.clamp(0.0, 2.0).to_bits(), Relaxed);
        c.mute.store(mute, Relaxed);
        c.solo.store(solo, Relaxed);
        Ok(())
    }

    fn tracks(&self) -> Option<Arc<Tracks>> {
        self.shared.tracks.lock().ok()?.clone()
    }
}

fn open_stream(shared: Arc<Shared>) -> Result<(cpal::Stream, u32, String)> {
    let host = cpal::default_host();
    let device = host.default_output_device().context("no audio output device")?;
    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "default output".into());
    let supported = device.default_output_config()?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate;
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, shared)?,
        SampleFormat::I16 => build::<i16>(&device, config, shared)?,
        SampleFormat::I32 => build::<i32>(&device, config, shared)?,
        f => bail!("unsupported output sample format {f}"),
    };
    stream.play()?;
    Ok((stream, rate, name))
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream> {
    let out_ch = config.channels as usize;
    let mut engine = Engine::new(shared, config.sample_rate);
    let mut buf: Vec<f32> = Vec::with_capacity(16384);
    let stream = device.build_output_stream(
        config,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            let frames = out.len() / out_ch;
            buf.resize(frames * 2, 0.0);
            engine.render(&mut buf);
            for (frame, lr) in out.chunks_mut(out_ch).zip(buf.chunks(2)) {
                match frame.len() {
                    1 => frame[0] = T::from_sample(0.5 * (lr[0] + lr[1])),
                    _ => {
                        frame[0] = T::from_sample(lr[0]);
                        frame[1] = T::from_sample(lr[1]);
                        frame[2..].iter_mut().for_each(|s| *s = T::from_sample(0.0));
                    }
                }
            }
        },
        |err| eprintln!("audio output error: {err}"),
        None,
    )?;
    Ok(stream)
}
