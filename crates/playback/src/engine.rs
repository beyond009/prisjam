//! What the audio callback runs: mixes the stems, then time-stretches / pitch-shifts the mix,
//! loops a section, and plays a count-in. Kept free of cpal so it can be tested offline.
//!
//! Positions are in output-device frames. `heard` is the source position of the next sample
//! the listener will hear; with stretching on, input is read ahead of it by the stretcher's
//! latency.

use crate::{Tracks, SAMPLE_SCALE};
use signalsmith_stretch::Stretch;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub(crate) const NONE: u64 = u64::MAX;

/// Everything the UI thread and the callback share. Plain atomics, so the callback never waits.
pub(crate) struct Shared {
    pub playing: AtomicBool,
    /// Heard position, written by the callback.
    pub pos: AtomicU64,
    /// A seek request (frames) or `NONE`.
    pub seek_to: AtomicU64,
    pub speed: AtomicU32,     // f32 bits, 1.0 = as recorded
    pub semitones: AtomicU32, // f32 bits
    pub loop_on: AtomicBool,
    pub loop_a: AtomicU64,
    pub loop_b: AtomicU64,
    pub count_in: AtomicBool,
    /// Frames per beat at speed 1 (0 = no tempo: no count-in).
    pub beat_frames: AtomicU64,
    pub count_beats: AtomicU32,
    /// Completed passes through the loop since it was set or playback started.
    pub passes: AtomicU32,
    /// Count-in beats still to come, including the one sounding (0 = not counting).
    pub counting: AtomicU32,
    pub tracks: Mutex<Option<Arc<Tracks>>>,
    /// Songs no longer played, waiting to be freed off the audio thread (`free_retired`).
    retired: Mutex<Vec<Arc<Tracks>>>,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            pos: AtomicU64::new(0),
            seek_to: AtomicU64::new(NONE),
            speed: AtomicU32::new(1f32.to_bits()),
            semitones: AtomicU32::new(0f32.to_bits()),
            loop_on: AtomicBool::new(false),
            loop_a: AtomicU64::new(0),
            loop_b: AtomicU64::new(0),
            count_in: AtomicBool::new(false),
            beat_frames: AtomicU64::new(0),
            count_beats: AtomicU32::new(4),
            passes: AtomicU32::new(0),
            counting: AtomicU32::new(0),
            tracks: Mutex::new(None),
            retired: Mutex::new(Vec::with_capacity(RETIRED)),
        }
    }

    /// Keeps a replaced song alive until `free_retired`. From the callback this never waits or
    /// allocates: if the list is busy or full the song is dropped here after all (hundreds of MB
    /// freed on the audio thread, but nothing is playing at a song change).
    pub fn retire(&self, old: Arc<Tracks>) {
        if let Ok(mut r) = self.retired.try_lock() {
            if r.len() < r.capacity() {
                r.push(old);
            }
        }
    }

    /// Frees retired songs; called from the UI side.
    pub fn free_retired(&self) {
        let old = match self.retired.lock() {
            Ok(mut r) => std::mem::replace(&mut *r, Vec::with_capacity(RETIRED)),
            Err(_) => return,
        };
        drop(old);
    }
}

/// Transparent below `KNEE`, C1-smooth saturation inside [-1, 1] above it so boosted stems or
/// time-stretching overshoots never hard-clip in the output device.
#[inline]
fn soft_clip(x: f32) -> f32 {
    const KNEE: f32 = 0.95;
    const HEAD: f32 = 1.0 - KNEE;
    let a = x.abs();
    if a <= KNEE {
        x
    } else {
        x.signum() * (KNEE + HEAD * ((a - KNEE) / HEAD).tanh())
    }
}

/// Room in the retired list: two copies of a song (the player's and the callback's) per change.
const RETIRED: usize = 8;

/// Seamless loop: the old audio fades out over this long while the loop start fades in.
const LOOP_XFADE_SECS: f64 = 0.012;
/// A stem swapped while playing (`put_stem`) crossfades from the old audio over this long.
const SWAP_XFADE_SECS: f64 = 0.04;

struct CountIn {
    beat_len: usize,
    beats: u32,
    at: usize,
}

pub(crate) struct Engine {
    shared: Arc<Shared>,
    rate: u32,
    tracks: Option<Arc<Tracks>>,
    gain_now: Vec<f32>,
    gain_to: Vec<f32>,
    /// Scratch for `read_into`: the gains at the start of the block being ramped.
    gain_from: Vec<f32>,
    stretch: Stretch,
    in_lat: usize,
    out_lat: usize,
    semis_set: f32,
    stretching: bool,
    /// Stretcher (or bypass) state matches `heard`; false after seeks, pauses, mode changes.
    primed: bool,
    was_playing: bool,
    read: usize,
    frac: f64,
    heard: usize,
    /// Read position wrapped to the loop start and `heard` has not caught up yet.
    wrapped: bool,
    xfade: Option<(usize, usize)>, // (tail read position, frames left)
    /// Stems replaced while playing: the tracks before, which of their stems changed, and the
    /// frames of crossfade left.
    swap: Option<(Arc<Tracks>, Vec<bool>, usize)>,
    count: Option<CountIn>,
    inbuf: Vec<f32>,
    /// Testing: stretch even at speed 1 and no transposition.
    pub(crate) force_stretch: bool,
}

impl Engine {
    pub fn new(shared: Arc<Shared>, rate: u32) -> Self {
        let stretch = Stretch::preset_default(2, rate);
        let (in_lat, out_lat) = (stretch.input_latency(), stretch.output_latency());
        // Enough for prime() (0.2 s + latency at max speed 2x) even on 192 kHz devices.
        let inbuf_frames = (rate as usize / 5) + in_lat + out_lat * 2 + 4096;
        Self {
            shared,
            rate,
            tracks: None,
            gain_now: Vec::with_capacity(16),
            gain_to: Vec::with_capacity(16),
            gain_from: Vec::with_capacity(16),
            stretch,
            in_lat,
            out_lat,
            semis_set: 0.0,
            stretching: false,
            primed: false,
            was_playing: false,
            read: 0,
            frac: 0.0,
            heard: 0,
            wrapped: false,
            xfade: None,
            swap: None,
            count: None,
            inbuf: Vec::with_capacity(inbuf_frames * 2),
            force_stretch: false,
        }
    }

    /// Fills `out` (interleaved stereo).
    pub fn render(&mut self, out: &mut [f32]) {
        let n = out.len() / 2;
        self.pick_up_tracks();
        let seek = self.shared.seek_to.swap(NONE, Relaxed);
        if seek != NONE {
            self.heard = seek as usize;
            self.primed = false;
            self.wrapped = false;
            self.xfade = None;
            self.shared.passes.store(0, Relaxed);
        }
        let Some(tracks) = self.tracks.clone() else {
            out.fill(0.0);
            return;
        };
        self.heard = self.heard.min(tracks.frames);
        let playing = self.shared.playing.load(Relaxed);

        if !playing {
            if self.was_playing && self.count.is_none() {
                // one more block, faded out, so pausing doesn't click; the position stays put
                let keep = (self.heard, self.read);
                self.audio(&tracks, out);
                for (i, f) in out.chunks_mut(2).enumerate() {
                    let g = 1.0 - (i + 1) as f32 / n as f32;
                    f[0] = soft_clip(f[0] * g);
                    f[1] = soft_clip(f[1] * g);
                }
                (self.heard, self.read) = keep;
            } else {
                out.fill(0.0);
            }
            self.was_playing = false;
            self.primed = false;
            self.count = None;
            self.shared.counting.store(0, Relaxed);
            self.shared.pos.store(self.heard as u64, Relaxed);
            return;
        }

        if !self.was_playing {
            self.was_playing = true;
            self.primed = false;
            self.gain_now.iter_mut().for_each(|g| *g = 0.0); // fade in
            if self.heard >= tracks.frames {
                self.heard = 0;
            }
            self.start_count_in();
        }

        let mut done = 0;
        while done < n {
            if self.count.is_some() {
                done += self.clicks(&mut out[done * 2..]);
                continue;
            }
            self.audio(&tracks, &mut out[done * 2..]);
            done = n;
        }
        for s in out.iter_mut() {
            *s = soft_clip(*s);
        }

        // loop with a count-in before each pass: stop at the end, count, start again
        let b = self.shared.loop_b.load(Relaxed) as usize;
        if self.loop_on(&tracks) && self.shared.count_in.load(Relaxed) && self.heard >= b && !self.wrapped {
            self.heard = self.shared.loop_a.load(Relaxed) as usize;
            self.primed = false;
            self.shared.passes.fetch_add(1, Relaxed);
            self.start_count_in();
        } else if self.heard >= tracks.frames {
            self.heard = tracks.frames;
            self.shared.playing.store(false, Relaxed);
            self.was_playing = false;
        }
        self.shared.pos.store(self.heard as u64, Relaxed);
    }

    fn pick_up_tracks(&mut self) {
        let Ok(guard) = self.shared.tracks.try_lock() else { return };
        let same = match (&*guard, &self.tracks) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let carry_on = self.tracks.is_some() && guard.as_ref().is_some_and(|t| t.continues);
            let before = std::mem::replace(&mut self.tracks, guard.clone());
            drop(guard);
            let n = self.tracks.as_ref().map_or(0, |t| t.stems.len());
            if carry_on {
                // a stem added or swapped: keep going, a new one fades in, a replaced one crossfades
                for g in [&mut self.gain_now, &mut self.gain_to, &mut self.gain_from] {
                    g.resize(n, 0.0);
                }
                if let (Some(old), Some(new)) = (before, &self.tracks) {
                    let changed: Vec<bool> =
                        (0..old.stems.len().min(n)).map(|i| !Arc::ptr_eq(&old.stems[i], &new.stems[i])).collect();
                    if changed.iter().any(|&c| c) {
                        let fade = (self.rate as f64 * SWAP_XFADE_SECS) as usize;
                        if let Some((older, ..)) = self.swap.replace((old, changed, fade)) {
                            self.shared.retire(older);
                        }
                    } else {
                        self.shared.retire(old);
                    }
                }
                return;
            }
            // another song: the old one (and one still fading out) is freed off this thread
            if let Some(old) = before {
                self.shared.retire(old);
            }
            if let Some((old, ..)) = self.swap.take() {
                self.shared.retire(old);
            }
            for g in [&mut self.gain_now, &mut self.gain_to, &mut self.gain_from] {
                g.clear();
                g.resize(n, 0.0);
            }
            self.heard = 0;
            self.primed = false;
            self.was_playing = false;
            self.count = None;
        }
    }

    fn loop_on(&self, tracks: &Tracks) -> bool {
        let (a, b) = (self.shared.loop_a.load(Relaxed) as usize, self.shared.loop_b.load(Relaxed) as usize);
        self.shared.loop_on.load(Relaxed) && b > a + 64 && b <= tracks.frames
    }

    fn start_count_in(&mut self) {
        let beat = self.shared.beat_frames.load(Relaxed) as f64;
        let beats = self.shared.count_beats.load(Relaxed);
        if !self.shared.count_in.load(Relaxed) || beat <= 0.0 || beats == 0 {
            return;
        }
        let speed = f32::from_bits(self.shared.speed.load(Relaxed)) as f64;
        self.count = Some(CountIn { beat_len: (beat / speed.max(0.1)) as usize, beats, at: 0 });
        self.shared.counting.store(beats, Relaxed);
    }

    /// Count-in clicks; returns frames written (stops at the end of the count).
    fn clicks(&mut self, out: &mut [f32]) -> usize {
        let c = self.count.as_mut().unwrap();
        let total = c.beat_len * c.beats as usize;
        let n = (out.len() / 2).min(total - c.at);
        let rate = self.rate as f32;
        for f in out.chunks_mut(2).take(n) {
            let beat = c.at / c.beat_len;
            let t = (c.at % c.beat_len) as f32 / rate;
            let freq = if beat == 0 { 1568.0 } else { 1046.5 };
            let s = if t < 0.06 { (std::f32::consts::TAU * freq * t).sin() * (-t / 0.012).exp() * 0.5 } else { 0.0 };
            f[0] = s;
            f[1] = s;
            c.at += 1;
        }
        let left = c.beats - (c.at / c.beat_len).min(c.beats as usize) as u32;
        self.shared.counting.store(left, Relaxed);
        if c.at >= total {
            self.count = None;
            self.shared.counting.store(0, Relaxed);
            self.primed = false;
            self.gain_now.iter_mut().for_each(|g| *g = 0.0);
        }
        n
    }

    /// Song audio into `out` (interleaved stereo), advancing `heard`.
    fn audio(&mut self, tracks: &Tracks, out: &mut [f32]) {
        let n = out.len() / 2;
        let speed = f32::from_bits(self.shared.speed.load(Relaxed)).clamp(0.25, 2.0) as f64;
        let semis = f32::from_bits(self.shared.semitones.load(Relaxed)).clamp(-12.0, 12.0);
        let want = self.force_stretch || (speed - 1.0).abs() > 1e-4 || semis.abs() > 1e-4;
        if want != self.stretching {
            self.stretching = want;
            self.primed = false;
        }

        let any_solo = tracks.controls.iter().any(|c| c.solo.load(Relaxed));
        for (t, c) in self.gain_to.iter_mut().zip(&tracks.controls) {
            let audible = !c.mute.load(Relaxed) && (!any_solo || c.solo.load(Relaxed));
            *t = if audible { f32::from_bits(c.gain.load(Relaxed)) } else { 0.0 };
        }

        if !self.stretching {
            if !self.primed {
                self.read = self.heard;
                self.wrapped = false;
                self.primed = true;
            }
            let mut buf = std::mem::take(&mut self.inbuf);
            self.read_into(tracks, n, &mut buf);
            out.copy_from_slice(&buf[..n * 2]);
            self.inbuf = buf;
            self.heard = self.read;
            self.wrapped = false;
            return;
        }

        if semis != self.semis_set || !self.primed {
            self.stretch.set_transpose_factor_semitones(semis, Some(8000.0 / self.rate as f32));
            self.semis_set = semis;
        }
        if !self.primed {
            self.prime(tracks, speed);
        }
        let want_in = n as f64 * speed + self.frac;
        let m = want_in.floor() as usize;
        self.frac = want_in - m as f64;
        let mut buf = std::mem::take(&mut self.inbuf);
        self.read_into(tracks, m, &mut buf);
        self.stretch.process(&buf[..m * 2], &mut *out);
        self.inbuf = buf;

        let lag = self.in_lat as f64 + self.out_lat as f64 * speed;
        let raw = self.read as f64 - lag;
        let (a, b) = (self.shared.loop_a.load(Relaxed) as f64, self.shared.loop_b.load(Relaxed) as f64);
        self.heard = if self.wrapped && raw < a {
            (b - (a - raw)).max(0.0) as usize
        } else {
            self.wrapped = false;
            raw.max(0.0) as usize
        };
    }

    /// Restarts the stretcher so its next output sample is `heard`.
    fn prime(&mut self, tracks: &Tracks, speed: f64) {
        self.stretch.reset();
        let lag = self.in_lat + (self.out_lat as f64 * speed).round() as usize;
        let end = self.heard + lag;
        let len = (self.rate as f64 * 0.2) as usize + lag;
        let start = end as i64 - len as i64;
        self.gain_now.copy_from_slice(&self.gain_to);
        let mut buf = std::mem::take(&mut self.inbuf);
        buf.clear();
        for i in 0..len {
            let p = start + i as i64;
            let (l, r) = if p < 0 { (0.0, 0.0) } else { self.mix(tracks, p as usize, &self.gain_to) };
            buf.push(l);
            buf.push(r);
        }
        self.stretch.seek(&buf[..len * 2], speed);
        self.inbuf = buf;
        self.read = end;
        self.frac = 0.0;
        self.wrapped = false;
        self.xfade = None;
        self.primed = true;
    }

    /// Mixes `m` frames from `read` into `buf` (interleaved), wrapping at the loop end.
    fn read_into(&mut self, tracks: &Tracks, m: usize, buf: &mut Vec<f32>) {
        buf.clear();
        let looping = self.loop_on(tracks);
        let gap = looping && self.shared.count_in.load(Relaxed); // count-in mode: silence past the end
        let (a, b) = (self.shared.loop_a.load(Relaxed) as usize, self.shared.loop_b.load(Relaxed) as usize);
        let xf_len = (self.rate as f64 * LOOP_XFADE_SECS) as usize;
        // gains ramp over the block from where they were to `gain_to`; no allocation here
        self.gain_from.copy_from_slice(&self.gain_now);
        let ramp = 1.0 / m.max(1) as f32;
        for i in 0..m {
            let k = (i + 1) as f32 * ramp;
            for ((g, &from), &to) in self.gain_now.iter_mut().zip(&self.gain_from).zip(&self.gain_to) {
                *g = from + (to - from) * k;
            }
            if looping && !gap && self.read >= b && self.heard <= b && !self.wrapped {
                self.xfade = Some((self.read, xf_len));
                self.read = a + (self.read - b);
                self.wrapped = true;
                self.shared.passes.fetch_add(1, Relaxed);
            }
            let (mut l, mut r) = if gap && self.read >= b && self.heard <= b {
                (0.0, 0.0)
            } else {
                self.mix(tracks, self.read, &self.gain_now)
            };
            if let Some((tail, left)) = self.xfade {
                let w = left as f32 / xf_len as f32;
                let (tl, tr) = self.mix(tracks, tail, &self.gain_now);
                l = l * (1.0 - w) + tl * w;
                r = r * (1.0 - w) + tr * w;
                self.xfade = if left > 1 { Some((tail + 1, left - 1)) } else { None };
            }
            if let Some((old, changed, left)) = &mut self.swap {
                let w = *left as f32 / (self.rate as f64 * SWAP_XFADE_SECS) as f32;
                let p = self.read;
                for (s, _) in changed.iter().enumerate().filter(|(_, c)| **c) {
                    let (o, nw) = (&old.stems[s], &tracks.stems[s]);
                    let at = |b: &[Vec<i16>; 2], ch: usize| b[ch].get(p).map_or(0.0, |&x| x as f32 / SAMPLE_SCALE);
                    l += (at(o, 0) - at(nw, 0)) * w * self.gain_now[s];
                    r += (at(o, 1) - at(nw, 1)) * w * self.gain_now[s];
                }
                *left -= 1;
                if *left == 0 {
                    if let Some((old, ..)) = self.swap.take() {
                        self.shared.retire(old); // the replaced stem is freed off this thread
                    }
                }
            }
            buf.push(l);
            buf.push(r);
            self.read += 1;
        }
        self.gain_now.copy_from_slice(&self.gain_to);
    }

    fn mix(&self, tracks: &Tracks, p: usize, gains: &[f32]) -> (f32, f32) {
        let (mut l, mut r) = (0.0, 0.0);
        if p >= tracks.frames {
            return (l, r);
        }
        for (stem, &g) in tracks.stems.iter().zip(gains) {
            if g != 0.0 && p < stem[0].len() {
                l += stem[0][p] as f32 * g;
                r += stem[1][p] as f32 * g;
            }
        }
        (l / SAMPLE_SCALE, r / SAMPLE_SCALE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Control;

    const RATE: u32 = 48_000;

    /// A source that never repeats: noise, so alignment by cross-correlation is unambiguous.
    fn engine(seconds: usize) -> (Engine, Arc<Shared>, Vec<f32>) {
        let n = RATE as usize * seconds;
        let mut x = 0x1234_5678u32;
        let src: Vec<f32> = (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 - 0.5) * 0.5
            })
            .collect();
        let shared = Arc::new(Shared::new());
        *shared.tracks.lock().unwrap() = Some(Arc::new(Tracks {
            frames: n,
            stems: vec![Arc::new([crate::to_i16(&src), crate::to_i16(&src)])],
            controls: vec![Arc::new(Control::default())],
            names: vec!["test".into()],
            continues: false,
        }));
        (Engine::new(shared.clone(), RATE), shared, src)
    }

    fn run(e: &mut Engine, blocks: usize, block: usize) -> Vec<f32> {
        let mut all = Vec::new();
        let mut out = vec![0.0; block * 2];
        for _ in 0..blocks {
            e.render(&mut out);
            all.extend(out.chunks(2).map(|f| f[0]));
        }
        all
    }

    /// Lag (in frames) at which `out` best matches `src` starting at `at`.
    fn best_lag(out: &[f32], src: &[f32], at: usize, range: i64) -> i64 {
        let probe = &out[4096..4096 + 8192];
        (-range..=range)
            .max_by(|&x, &y| {
                let c = |lag: i64| -> f32 {
                    let s0 = (at as i64 + 4096 + lag) as usize;
                    probe.iter().zip(&src[s0..]).map(|(a, b)| a * b).sum()
                };
                c(x).total_cmp(&c(y))
            })
            .unwrap()
    }

    #[test]
    fn a_stem_replaced_while_playing_crossfades() {
        let (mut e, sh, src) = engine(2);
        sh.playing.store(true, Relaxed);
        run(&mut e, 10, 480);
        let cur = sh.tracks.lock().unwrap().clone().unwrap();
        // the same stem replaced by silence: no jump to zero, a fade over SWAP_XFADE_SECS
        let silent = vec![0.0f32; src.len()];
        *sh.tracks.lock().unwrap() = Some(Arc::new(Tracks {
            frames: cur.frames,
            stems: vec![Arc::new([crate::to_i16(&silent), crate::to_i16(&silent)])],
            controls: cur.controls.clone(),
            names: cur.names.clone(),
            continues: true,
        }));
        let out = run(&mut e, 10, 480);
        let fade = (RATE as f64 * SWAP_XFADE_SECS) as usize;
        let loud = |a: &[f32]| a.iter().map(|x| x * x).sum::<f32>() / a.len() as f32;
        // still sounding at the start of the fade, about half way through, silent after it
        assert!(loud(&out[..fade / 8]) > loud(&src[..4800]) * 0.6);
        let mid = loud(&out[fade * 3 / 8..fade * 5 / 8]) / loud(&src[..4800]);
        assert!((0.1..0.5).contains(&mid), "{mid}");
        assert!(out[fade + 1..].iter().all(|&x| x == 0.0));
        assert_eq!(sh.pos.load(Relaxed), 9600);
    }

    #[test]
    fn a_stem_put_in_while_playing_keeps_the_position() {
        let (mut e, sh, src) = engine(2);
        sh.playing.store(true, Relaxed);
        run(&mut e, 10, 480);
        let before = sh.pos.load(Relaxed);
        assert_eq!(before, 4800);
        let cur = sh.tracks.lock().unwrap().clone().unwrap();
        let mut stems = cur.stems.clone();
        stems.push(Arc::new([crate::to_i16(&src), crate::to_i16(&src)]));
        let mut controls = cur.controls.clone();
        controls.push(Arc::new(Control::default()));
        *sh.tracks.lock().unwrap() = Some(Arc::new(Tracks {
            frames: cur.frames,
            stems,
            controls,
            names: vec!["test".into(), "more".into()],
            continues: true,
        }));
        run(&mut e, 10, 480);
        assert_eq!(sh.pos.load(Relaxed), 9600);
        assert!(sh.playing.load(Relaxed));
    }

    #[test]
    fn bypass_plays_from_the_seek_point() {
        let (mut e, sh, src) = engine(4);
        sh.seek_to.store(RATE as u64, Relaxed);
        sh.playing.store(true, Relaxed);
        let out = run(&mut e, 40, 512);
        assert_eq!(best_lag(&out, &src, RATE as usize, 200), 0);
        assert_eq!(sh.pos.load(Relaxed), RATE as u64 + 40 * 512);
    }

    #[test]
    fn stretched_output_is_aligned_with_the_reported_position() {
        let (mut e, sh, src) = engine(4);
        e.force_stretch = true;
        sh.seek_to.store(RATE as u64, Relaxed);
        sh.playing.store(true, Relaxed);
        let out = run(&mut e, 40, 512);
        let lag = best_lag(&out, &src, RATE as usize, 4000);
        assert!(lag.abs() <= 64, "stretched output is {lag} frames off");
        let pos = sh.pos.load(Relaxed) as i64;
        assert!((pos - (RATE as i64 + 40 * 512)).abs() <= 64, "reported {pos}");
    }

    #[test]
    fn half_speed_reports_half_the_progress() {
        let (mut e, sh, _) = engine(4);
        sh.speed.store(0.5f32.to_bits(), Relaxed);
        sh.playing.store(true, Relaxed);
        run(&mut e, 100, 480); // 1 s of output
        let pos = sh.pos.load(Relaxed) as f64 / RATE as f64;
        assert!((pos - 0.5).abs() < 0.01, "pos {pos}");
    }

    #[test]
    fn loop_wraps_and_counts_passes() {
        let (mut e, sh, src) = engine(4);
        sh.loop_a.store(RATE as u64, Relaxed);
        sh.loop_b.store(RATE as u64 * 3 / 2, Relaxed);
        sh.loop_on.store(true, Relaxed);
        sh.seek_to.store(RATE as u64, Relaxed);
        sh.playing.store(true, Relaxed);
        let out = run(&mut e, 125, 480); // 1.25 s: two and a half passes
        assert_eq!(sh.passes.load(Relaxed), 2);
        let pos = sh.pos.load(Relaxed) as usize;
        assert!(pos >= RATE as usize && pos < RATE as usize * 3 / 2);
        // after the first wrap the audio is the loop start again
        let after = &out[RATE as usize / 2 + 2000..];
        assert_eq!(best_lag(after, &src, RATE as usize + 2000, 100), 0);
    }

    #[test]
    fn count_in_delays_the_start() {
        let (mut e, sh, _) = engine(4);
        sh.beat_frames.store(RATE as u64 / 4, Relaxed); // 240 bpm
        sh.count_in.store(true, Relaxed);
        sh.playing.store(true, Relaxed);
        run(&mut e, 1, 480);
        assert_eq!(sh.counting.load(Relaxed), 4);
        assert_eq!(sh.pos.load(Relaxed), 0);
        run(&mut e, 100, 480); // 1 s count, then audio
        assert_eq!(sh.counting.load(Relaxed), 0);
        assert!(sh.pos.load(Relaxed) > 0);
    }

    #[test]
    fn stretched_loop_stays_inside_the_loop() {
        let (mut e, sh, _) = engine(4);
        sh.speed.store(0.8f32.to_bits(), Relaxed);
        sh.loop_a.store(RATE as u64, Relaxed);
        sh.loop_b.store(RATE as u64 * 3 / 2, Relaxed);
        sh.loop_on.store(true, Relaxed);
        sh.seek_to.store(RATE as u64, Relaxed);
        sh.playing.store(true, Relaxed);
        for _ in 0..300 {
            run(&mut e, 1, 480);
            let pos = sh.pos.load(Relaxed) as usize;
            assert!(pos >= RATE as usize - 10 && pos <= RATE as usize * 3 / 2 + 10, "pos {pos}");
        }
        // 3 s of output at 0.8x is 2.4 s of song: four passes of 0.5 s, nearly five
        let p = sh.passes.load(Relaxed);
        assert!((4..=5).contains(&p), "passes {p}");
    }

    #[test]
    fn count_in_before_each_pass() {
        let (mut e, sh, _) = engine(4);
        sh.beat_frames.store(RATE as u64 / 8, Relaxed); // 4 beats = 0.5 s
        sh.count_in.store(true, Relaxed);
        sh.loop_a.store(RATE as u64, Relaxed);
        sh.loop_b.store(RATE as u64 * 3 / 2, Relaxed);
        sh.loop_on.store(true, Relaxed);
        sh.seek_to.store(RATE as u64, Relaxed);
        sh.playing.store(true, Relaxed);
        let mut counted_again = false;
        for _ in 0..200 {
            run(&mut e, 1, 480); // 2 s: count, pass, count, pass
            if sh.passes.load(Relaxed) == 1 && sh.counting.load(Relaxed) > 0 {
                counted_again = true;
                assert_eq!(sh.pos.load(Relaxed), RATE as u64);
            }
        }
        assert!(counted_again);
        assert!(sh.passes.load(Relaxed) >= 1);
    }

    #[test]
    fn soft_clip_is_transparent_below_knee_and_bounded_above() {
        assert_eq!(soft_clip(0.0), 0.0);
        assert_eq!(soft_clip(0.5), 0.5);
        assert_eq!(soft_clip(-0.95), -0.95);
        let mid = soft_clip(1.0);
        assert!(mid > 0.95 && mid < 1.0, "mid {mid}");
        let hi = soft_clip(3.0);
        assert!(hi > mid && hi <= 1.0, "hi {hi}");
        assert_eq!(soft_clip(-3.0), -hi);
    }
}
