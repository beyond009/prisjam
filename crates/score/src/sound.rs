//! Plays a track of a score with a SoundFont (sampled instruments and drum kits), through
//! rustysynth. A fretted track plays each string on its own channel, as the plucked-string synth
//! would: ties held, bends, slides and vibrato as pitch bends of that string alone, hammer-ons,
//! pull-offs and legato slides bending the ringing note instead of striking a new one, palm-muted
//! and dead notes cut short, accents and ghost notes louder and softer. A drum track strikes each
//! note's percussion key on the drum channel, its kit chosen by preset.

use crate::*;
use anyhow::{Context, Result};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::sync::Arc;

pub use rustysynth::SoundFont as Font;

/// A sound of a font: General MIDI bank (128 for drum kits) and preset number, with its name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub bank: u16,
    pub preset: u8,
    pub name: String,
}

pub fn load(bytes: &[u8]) -> Result<Arc<SoundFont>> {
    let mut r = std::io::Cursor::new(bytes);
    Ok(Arc::new(SoundFont::new(&mut r).map_err(|e| anyhow::anyhow!("{e:?}")).context("not a SoundFont")?))
}

/// The font's sounds, drum kits (bank 128) last.
pub fn presets(font: &SoundFont) -> Vec<Preset> {
    let mut v: Vec<Preset> = font
        .get_presets()
        .iter()
        .map(|p| Preset {
            bank: p.get_bank_number() as u16,
            preset: p.get_patch_number() as u8,
            name: p.get_name().trim().to_string(),
        })
        .collect();
    v.sort_by_key(|p| (p.bank, p.preset));
    v.dedup_by_key(|p| (p.bank, p.preset));
    v
}

/// Which track: a fretted one (`Score::tracks`) or a drum one (`Score::drums`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Track(usize),
    Drums(usize),
}

/// A MIDI message for the synthesizer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Msg {
    Off(u8),
    /// Pitch bend, 0..16384 (8192 = none) over ±`BEND_RANGE` semitones.
    Bend(u16),
    On(u8, u8),
}

impl Msg {
    /// At the same moment: a note let go first, then the bend for what comes, then the new note.
    fn order(&self) -> u8 {
        match self {
            Msg::Off(_) => 0,
            Msg::Bend(_) => 1,
            Msg::On(..) => 2,
        }
    }
}

/// (time, channel, message).
type Ev = (f64, u8, Msg);

/// Semitones a full pitch bend reaches (set on every string's channel with RPN 0): enough for
/// bends of two steps and more and for slides along the neck.
const BEND_RANGE: f32 = 24.0;
/// How often a changing pitch (bend, slide, vibrato) is sent, in seconds.
const BEND_STEP: f64 = 0.01;
/// The longest a palm-muted note sounds, and a dead note.
const PALM: f64 = 0.15;
const DEAD: f64 = 0.05;

/// The channels a fretted track's string plays on (`s` 0 = the highest), passing over the drum
/// channel: two each while they last, taken in turn by the notes struck, so a new note's bend
/// leaves the one before dying away at its own pitch.
fn string_channels(s: usize, strings: usize) -> [u8; 2] {
    let ch = |c: usize| {
        let c = c.min(14) as u8;
        if c >= 9 {
            c + 1
        } else {
            c
        }
    };
    if strings * 2 <= 15 {
        [ch(2 * s), ch(2 * s + 1)]
    } else {
        [ch(s); 2]
    }
}

fn bend_value(semitones: f32) -> u16 {
    (8192.0 + semitones / BEND_RANGE * 8192.0).round().clamp(0.0, 16383.0) as u16
}

/// The notes of one string as MIDI on its own channel: a note is struck once and its pitch then
/// follows the string (bends, slides, vibrato; hammer-ons, pull-offs and legato slides bend the
/// ringing note instead of striking a new one).
fn string_midi(events: &[crate::synth::Event], channels: [u8; 2], tune: f32, out: &mut Vec<Ev>) {
    // the key sounding on the string and its channel, and the bend last sent on each channel
    let mut sounding: Option<u8> = None;
    let mut turn = 1;
    let mut ch = channels[0];
    let mut sent = [bend_value(0.0); 2];
    let bend_value = |semitones: f32| bend_value(semitones + tune);
    let bend = |out: &mut Vec<Ev>, t: f64, ch: u8, v: u16, sent: &mut u16| {
        if v != *sent {
            out.push((t, ch, Msg::Bend(v)));
            *sent = v;
        }
    };
    for (k, e) in events.iter().enumerate() {
        let next = events.get(k + 1);
        let next_start = next.map_or(f64::INFINITY, |n| n.start);
        let mut end = e.end.min(next_start);
        if e.palm {
            end = end.min(e.start + PALM);
        }
        if e.noisy {
            end = end.min(e.start + DEAD);
        }
        // the next note on the string comes from this one without being struck
        let carries = next.is_some_and(|n| n.pluck == 0.0 && n.start <= end + 0.03);
        let hold = if carries { next_start } else { end };
        let reach = |key: u8| {
            let mut t = e.start;
            let mut ok = true;
            while t <= hold {
                ok &= (e.pitch_at(t) - key as f32).abs() < BEND_RANGE - 0.5;
                t += BEND_STEP * 4.0;
            }
            ok
        };
        let key = match sounding {
            Some(key) if e.pluck == 0.0 && reach(key) => key,
            _ => {
                let key = e.pitch.round().clamp(0.0, 127.0) as u8;
                if let Some(old) = sounding.take() {
                    out.push((e.start, ch, Msg::Off(old)));
                }
                turn = 1 - turn;
                ch = channels[turn];
                bend(out, e.start, ch, bend_value(e.pitch_at(e.start) - key as f32), &mut sent[turn]);
                let level = if e.pluck > 0.0 { e.pluck } else { 0.3 };
                let vel = (30.0 + 90.0 * level).round().clamp(1.0, 127.0) as u8;
                out.push((e.start, ch, Msg::On(key, vel)));
                sounding = Some(key);
                key
            }
        };
        let mut t = e.start;
        while t < hold {
            bend(out, t, ch, bend_value(e.pitch_at(t) - key as f32), &mut sent[turn]);
            t += BEND_STEP;
        }
        if !carries {
            if let Some(old) = sounding.take() {
                out.push((end.max(e.start + 0.03), ch, Msg::Off(old)));
            }
        }
    }
}

/// How hard each drum is usually struck (General MIDI keys), as a drummer balances the kit.
fn drum_base(key: u8) -> f32 {
    match key {
        35 | 36 => 100.0,                     // kick
        38 | 40 => 105.0,                     // snare
        37 => 80.0,                           // side stick
        41 | 43 | 45 | 47 | 48 | 50 => 100.0, // toms
        42 => 75.0,                           // closed hi-hat
        44 => 60.0,                           // pedal hi-hat
        46 => 85.0,                           // open hi-hat
        49 | 52 | 55 | 57 => 110.0,           // crash, china, splash
        51 | 59 => 85.0,                      // ride
        53 => 95.0,                           // ride bell
        _ => 90.0,
    }
}

/// A drum part as a drummer plays it: each drum at its own level, the file's dynamics against the
/// part's usual one, the time-keeping cymbals (hi-hat, ride) leaning on the beat and lighter on
/// the sixteenths between, the backbeat snare a little stronger, fast notes on one drum
/// alternating between the hands, and every beat a little early or late (the drums struck
/// together staying together) and every note a little harder or softer, repeatably.
fn drum_midi(score: &Score, track: &Track, out: &mut Vec<Ev>) {
    let usual = crate::synth::usual_velocity(track);
    // the last stroke on each key: when, and which hand
    let mut last: [(f64, bool); 128] = [(f64::NEG_INFINITY, false); 128];
    for (pi, played) in score.timeline().into_iter().enumerate() {
        let bar = &score.bars[played.bar];
        let Some(tb) = track.bars.get(played.bar) else { continue };
        let mut tick = 0;
        for (bi, beat) in tb.beats.iter().enumerate() {
            let at = tick;
            let t0 = played.time(bar, tick.min(bar.ticks()));
            tick += beat.dur.ticks();
            let seed = (pi as u32) << 8 | bi as u32;
            let t = (t0 + 0.004 * (2.0 * crate::synth::hash01(7, seed, 0) as f64 - 1.0)).max(0.0);
            let in_beat = at % QUARTER;
            let backbeat = in_beat == 0 && (at / QUARTER) % 2 == 1;
            for n in &beat.notes {
                let key = n.fret.min(127);
                let mut v = drum_base(key) * (n.velocity.unwrap_or(FORTE) as f32 / usual).clamp(0.3, 1.5);
                if matches!(key, 42 | 44 | 46 | 51 | 53 | 59) {
                    v += match in_beat {
                        0 => 10.0,
                        x if x == QUARTER / 2 => 0.0,
                        _ => -12.0,
                    };
                }
                if backbeat && matches!(key, 38 | 40) {
                    v += 5.0;
                }
                if n.accent {
                    v += 20.0;
                } else if n.ghost {
                    v = drum_base(key) * 0.4;
                }
                // fast strokes on one drum: the other hand, a little softer
                let (when, hand) = last[key as usize];
                let hand = if t - when < 0.15 { !hand } else { false };
                if hand {
                    v -= 6.0;
                }
                last[key as usize] = (t, hand);
                v += 6.0 * (2.0 * crate::synth::hash01(8, seed, key as u32) - 1.0);
                let vel = v.round().clamp(1.0, 127.0) as u8;
                out.push((t, 9, Msg::On(key, vel)));
                out.push((t + 0.25, 9, Msg::Off(key)));
            }
        }
    }
}

/// The part's MIDI as played in `take` (another pass of the same part is played a little
/// differently, and `tune` semitones off).
fn events(score: &Score, part: Part, take: u32, tune: f32) -> Vec<Ev> {
    let mut out: Vec<Ev> = Vec::new();
    match part {
        Part::Track(ti) => {
            if ti >= score.tracks.len() {
                return out;
            }
            let strings = score.tracks[ti].strings.len();
            for (s, events) in crate::synth::played(score, ti, take).iter().enumerate() {
                string_midi(events, string_channels(s, strings), tune, &mut out);
            }
        }
        Part::Drums(di) => {
            let Some(track) = score.drums.get(di) else { return out };
            drum_midi(score, track, &mut out);
        }
    }
    // offs before ons at the same moment, so a note struck again sounds again
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.order().cmp(&b.2.order())));
    out
}

/// Whether a track is a distorted rhythm part (chords more often than single notes): such parts
/// are recorded twice in rock, one take on each side.
fn doubled(score: &Score, part: Part, preset: &Preset) -> bool {
    let Part::Track(ti) = part else { return false };
    let Some(track) = score.tracks.get(ti) else { return false };
    preset.bank == 0 && (29..=30).contains(&preset.preset) && mostly_chords(track)
}

/// Whether chords are struck on at least half of the track's struck beats (a rhythm part).
pub(crate) fn mostly_chords(track: &Track) -> bool {
    let (mut struck, mut chords) = (0usize, 0usize);
    for beat in track.bars.iter().flat_map(|b| &b.beats) {
        match beat.notes.iter().filter(|n| !n.tie).count() {
            0 => {}
            1 => struck += 1,
            _ => {
                struck += 1;
                chords += 1;
            }
        }
    }
    struck > 0 && chords * 2 >= struck
}

/// The part as stereo audio at `rate`, `frames` long, played with `preset` of the font, through
/// the sound of its instrument (`tone`) and a room. A distorted rhythm part is played twice, a
/// little differently, one take on each side.
pub fn render(
    score: &Score,
    part: Part,
    font: &Arc<SoundFont>,
    preset: &Preset,
    rate: u32,
    frames: usize,
) -> Result<[Vec<f32>; 2]> {
    let [mut left, mut right] = if doubled(score, part, preset) {
        let [al, ar] = render_take(score, part, font, preset, rate, frames, 0, 0.0)?;
        let [bl, br] = render_take(score, part, font, preset, rate, frames, 1, 0.06)?;
        // each take mostly to its side; together about as loud as one in the middle
        let (near, far) = (0.95f32, 0.3f32);
        let mut left = vec![0f32; frames];
        let mut right = vec![0f32; frames];
        for i in 0..frames {
            let a = 0.5 * (al[i] + ar[i]);
            let b = 0.5 * (bl[i] + br[i]);
            left[i] = near * a + far * b;
            right[i] = far * a + near * b;
        }
        [left, right]
    } else {
        render_take(score, part, font, preset, rate, frames, 0, 0.0)?
    };
    if !matches!(part, Part::Drums(_)) {
        let filters = tone(preset);
        level_kept(&mut left, &mut right, |l, r| run_all(&filters, l, r, rate));
    }
    room(&mut left, &mut right, rate, 1.0);
    Ok([left, right])
}

/// A two-pole filter (RBJ's cookbook).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Filter {
    HighPass(f32, f32),
    LowPass(f32, f32),
    /// Hz, Q, dB.
    Peak(f32, f32, f32),
    /// Below Hz, dB.
    LowShelf(f32, f32),
    /// Above Hz, dB.
    HighShelf(f32, f32),
}

/// Filters one after another over both sides of a part, in one pass: what running each over
/// each side in turn gives, to the bit (each keeps its own state and order of sums), in less than
/// half the time, as the sides and the filters no longer wait on each other.
pub(crate) fn run_all(filters: &[Filter], left: &mut [f32], right: &mut [f32], rate: u32) {
    let c: Vec<[f32; 5]> = filters.iter().map(|f| f.coefficients(rate)).collect();
    // each filter's last two in and out, for each side
    let mut z = vec![[[0f32; 4]; 2]; c.len()];
    for (l, r) in left.iter_mut().zip(right.iter_mut()) {
        let mut v = [*l, *r];
        for (k, z) in c.iter().zip(z.iter_mut()) {
            let [b0, b1, b2, a1, a2] = *k;
            for s in 0..2 {
                let [x1, x2, y1, y2] = z[s];
                let y = b0 * v[s] + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
                z[s] = [v[s], x1, y, y1];
                v[s] = y;
            }
        }
        [*l, *r] = v;
    }
}

impl Filter {
    pub(crate) fn run(self, x: &mut [f32], rate: u32) {
        let [b0, b1, b2, a1, a2] = self.coefficients(rate);
        let (mut x1, mut x2, mut y1, mut y2) = (0f32, 0f32, 0f32, 0f32);
        for v in x.iter_mut() {
            let y = b0 * *v + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            x2 = x1;
            x1 = *v;
            y2 = y1;
            y1 = y;
            *v = y;
        }
    }

    /// b0, b1, b2, a1, a2 over a0.
    fn coefficients(self, rate: u32) -> [f32; 5] {
        let hz = match self {
            Filter::HighPass(hz, _)
            | Filter::LowPass(hz, _)
            | Filter::Peak(hz, _, _)
            | Filter::LowShelf(hz, _)
            | Filter::HighShelf(hz, _) => hz,
        };
        let w = std::f32::consts::TAU * hz / rate as f32;
        let (sin, cos) = w.sin_cos();
        let (b0, b1, b2, a0, a1, a2) = match self {
            Filter::HighPass(_, q) => {
                let al = sin / (2.0 * q);
                ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + al, -2.0 * cos, 1.0 - al)
            }
            Filter::LowPass(_, q) => {
                let al = sin / (2.0 * q);
                ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + al, -2.0 * cos, 1.0 - al)
            }
            Filter::Peak(_, q, db) => {
                let a = 10f32.powf(db / 40.0);
                let al = sin / (2.0 * q);
                (1.0 + al * a, -2.0 * cos, 1.0 - al * a, 1.0 + al / a, -2.0 * cos, 1.0 - al / a)
            }
            Filter::LowShelf(_, db) => {
                let a = 10f32.powf(db / 40.0);
                // shelf slope 1
                let al = sin / 2.0 * 2f32.sqrt();
                let sa = 2.0 * a.sqrt() * al;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + sa),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - sa),
                    (a + 1.0) + (a - 1.0) * cos + sa,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - sa,
                )
            }
            Filter::HighShelf(_, db) => {
                let a = 10f32.powf(db / 40.0);
                let al = sin / 2.0 * 2f32.sqrt();
                let sa = 2.0 * a.sqrt() * al;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + sa),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - sa),
                    (a + 1.0) - (a - 1.0) * cos + sa,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - sa,
                )
            }
        };
        [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
    }
}

/// What a recorded instrument of this kind sounds like beyond the font's samples, matched on the
/// long-term spectra of the guitars of records against their tabs played with the built-in sounds
/// (third octaves, relative to 1 kHz):
/// - distorted (29, 30): a 12-inch speaker cabinet; the samples kept the amp's fizz above 6 kHz
///   (6-25 dB too much) and too much rumble (Back in Black, Enter Sandman);
/// - clean electric (26-28): an amp's speaker; the samples lacked 8-12 dB at 1.2-4 kHz, and the
///   low body around 140 Hz (Come as You Are);
/// - acoustic (24, 25): the samples are dull and boomy, 15-25 dB short at 2-8 kHz and 10 dB over
///   at 100-250 Hz (Wonderwall);
/// - bass (32-39): boomy and dull, 10-20 dB short at 1-4 kHz, where the strings' growl and the
///   pick are (Teen Spirit, Back in Black, Enter Sandman).
///
/// About two thirds of a gap is made up: the record's guitar, split from the song, keeps some of
/// the voice at 1-4 kHz.
fn tone(preset: &Preset) -> Vec<Filter> {
    use Filter::*;
    if preset.bank != 0 {
        return Vec::new();
    }
    match preset.preset {
        29 | 30 => vec![HighPass(90.0, 0.7), LowPass(5500.0, 0.7), LowPass(5500.0, 0.9)],
        26..=28 => vec![
            HighPass(70.0, 0.7),
            Peak(140.0, 1.0, 5.0),
            HighShelf(1200.0, 8.0),
            Peak(2500.0, 1.0, 7.0),
            LowPass(6000.0, 0.7),
            LowPass(6000.0, 0.7),
        ],
        24 | 25 => vec![HighPass(60.0, 0.7), LowShelf(250.0, -3.0), HighShelf(1500.0, 12.0), Peak(2000.0, 1.2, 8.0)],
        32..=39 => vec![
            HighPass(35.0, 0.7),
            LowShelf(200.0, -4.0),
            Peak(600.0, 1.0, -4.0),
            HighShelf(1500.0, 12.0),
            Peak(2200.0, 0.8, 8.0),
            LowPass(5000.0, 0.7),
        ],
        _ => Vec::new(),
    }
}

/// Runs `f` over the part and brings it back to the loudness it had (over its sounding stretches).
pub(crate) fn level_kept(left: &mut [f32], right: &mut [f32], f: impl FnOnce(&mut [f32], &mut [f32])) {
    let power = |l: &[f32], r: &[f32]| l.iter().chain(r).map(|x| (x * x) as f64).sum::<f64>();
    let before = power(left, right);
    f(left, right);
    let after = power(left, right);
    if before > 0.0 && after > 0.0 {
        let g = (before / after).sqrt() as f32;
        left.iter_mut().chain(right.iter_mut()).for_each(|x| *x *= g);
    }
}

/// How much of the part comes back from the room's walls (early reflections) and from the room
/// (the tail, about `ROOM_TIME` seconds long).
const EARLY: f32 = 0.5;
const TAIL: f32 = 0.1;
const ROOM_TIME: f32 = 0.6;

/// A small room around the part: a few early reflections, different on each side (they give
/// the part its place and width without the ring of a single echo), then a dense, soft tail
/// (eight damped combs into four all-passes, Freeverb's lengths), kept low: a sparse or loud tail
/// is what makes a part sound hollow.
/// `amount` scales what comes back from the walls and the room (1 = as the sampled sounds have it).
pub(crate) fn room(left: &mut [f32], right: &mut [f32], rate: u32, amount: f32) {
    room_in(left, right, rate, amount, pieces(left.len(), rate))
}

/// `room` in `n` pieces at once.
fn room_in(left: &mut [f32], right: &mut [f32], rate: u32, amount: f32, n: usize) {
    if n <= 1 {
        return room_alone(left, right, rate, amount);
    }
    // in pieces, one per core; each piece first hears the 3 s before it: the room has gone
    // quiet by then (60 dB down every ROOM_TIME), so the pieces join as one
    let before = 3 * rate as usize;
    let len = left.len();
    let cuts: Vec<usize> = (0..=n).map(|k| k * len / n).collect();
    let (l0, r0): (&[f32], &[f32]) = (left, right);
    let done: Vec<[Vec<f32>; 2]> = std::thread::scope(|sc| {
        let jobs: Vec<_> = cuts
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let from = a.saturating_sub(before);
                sc.spawn(move || {
                    let (mut l, mut r) = (l0[from..b].to_vec(), r0[from..b].to_vec());
                    room_alone(&mut l, &mut r, rate, amount);
                    [l.split_off(a - from), r.split_off(a - from)]
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().expect("the room")).collect()
    });
    for (k, [l, r]) in done.into_iter().enumerate() {
        left[cuts[k]..cuts[k + 1]].copy_from_slice(&l);
        right[cuts[k]..cuts[k + 1]].copy_from_slice(&r);
    }
}

fn room_alone(left: &mut [f32], right: &mut [f32], rate: u32, amount: f32) {
    let at = |ms: f32| ((ms * rate as f32 / 1000.0) as usize).max(1);
    let scale = rate as f32 / 44_100.0;
    struct Comb {
        buf: Vec<f32>,
        i: usize,
        lp: f32,
        fb: f32,
    }
    struct AllPass {
        buf: Vec<f32>,
        i: usize,
    }
    fn comb_tick(c: &mut Comb, x: f32) -> f32 {
        let y = c.buf[c.i];
        // the highs die sooner than the lows
        c.lp = 0.6 * y + 0.4 * c.lp;
        c.buf[c.i] = x + c.fb * c.lp;
        // (not `%`: a division a sample for each of the 16 delays was a fifth of a tab's playing)
        c.i += 1;
        if c.i == c.buf.len() {
            c.i = 0;
        }
        y
    }
    fn ap_tick(a: &mut AllPass, x: f32) -> f32 {
        let b = a.buf[a.i];
        let y = b - x;
        a.buf[a.i] = x + 0.5 * b;
        a.i += 1;
        if a.i == a.buf.len() {
            a.i = 0;
        }
        y
    }
    let comb = |len: usize| {
        let n = ((len as f32 * scale) as usize).max(1);
        Comb { buf: vec![0.0; n], i: 0, lp: 0.0, fb: 10f32.powf(-3.0 * n as f32 / (ROOM_TIME * rate as f32)) }
    };
    let ap = |len: usize| AllPass { buf: vec![0.0; ((len as f32 * scale) as usize).max(1)], i: 0 };
    let mut combs: Vec<Comb> = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617].into_iter().map(comb).collect();
    let mut apl: Vec<AllPass> = [556, 441, 341, 225].into_iter().map(ap).collect();
    let mut apr: Vec<AllPass> = [579, 464, 364, 248].into_iter().map(ap).collect();
    // early reflections off the walls, a little duller than the sound itself
    let taps_l = [(7.1, 0.32), (11.3, 0.25), (16.9, 0.19), (23.7, 0.14), (31.3, 0.1)].map(|(ms, g)| (at(ms), g));
    let taps_r = [(8.3, 0.31), (12.7, 0.24), (18.1, 0.18), (26.3, 0.13), (33.9, 0.09)].map(|(ms, g)| (at(ms), g));
    let hist = taps_l.iter().chain(&taps_r).map(|t| t.0).max().unwrap() + 1;
    let mut past = vec![0f32; hist];
    let mut p = 0usize;
    let mut dull = 0f32;
    let mut quiet = 0usize;
    for i in 0..left.len() {
        let x = 0.5 * (left[i] + right[i]);
        // nothing in and nothing left ringing: skip ahead
        if x == 0.0 {
            quiet += 1;
            if quiet > rate as usize * 2 {
                continue;
            }
        } else {
            quiet = 0;
        }
        dull += 0.5 * (x - dull);
        past[p] = dull;
        let tap = |taps: &[(usize, f32)]| {
            taps.iter().map(|&(d, g)| g * past[if p >= d { p - d } else { p + hist - d }]).sum::<f32>()
        };
        let (el, er) = (tap(&taps_l), tap(&taps_r));
        p += 1;
        if p == hist {
            p = 0;
        }
        let wet = combs.iter_mut().map(|c| comb_tick(c, dull)).sum::<f32>() / 8.0 * TAIL * amount;
        let wl = apl.iter_mut().fold(wet, |v, a| ap_tick(a, v));
        let wr = apr.iter_mut().fold(wet, |v, a| ap_tick(a, v));
        left[i] += amount * EARLY * el + wl;
        right[i] += amount * EARLY * er + wr;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_take(
    score: &Score,
    part: Part,
    font: &Arc<SoundFont>,
    preset: &Preset,
    rate: u32,
    frames: usize,
    take: u32,
    tune: f32,
) -> Result<[Vec<f32>; 2]> {
    render_take_in(score, part, font, preset, rate, frames, take, tune, pieces(frames, rate))
}

/// `render_take` in `n` pieces at once.
#[allow(clippy::too_many_arguments)]
fn render_take_in(
    score: &Score,
    part: Part,
    font: &Arc<SoundFont>,
    preset: &Preset,
    rate: u32,
    frames: usize,
    take: u32,
    tune: f32,
    n: usize,
) -> Result<[Vec<f32>; 2]> {
    // the synthesizer's own reverb and chorus took most of the time; `room` stands in for them
    let mut settings = SynthesizerSettings::new(rate as i32);
    settings.enable_reverb_and_chorus = false;
    let synth = || -> Result<Synthesizer> {
        let mut synth = Synthesizer::new(font, &settings).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        match part {
            Part::Drums(_) => synth.process_midi_message(9, 0xC0, preset.preset as i32, 0),
            Part::Track(ti) => {
                let strings = score.tracks.get(ti).map_or(0, |t| t.strings.len());
                let mut channels: Vec<u8> = (0..strings).flat_map(|s| string_channels(s, strings)).collect();
                channels.dedup();
                for ch in channels {
                    let ch = ch as i32;
                    // bank select (MSB), the program, and the bend range (RPN 0, in semitones)
                    synth.process_midi_message(ch, 0xB0, 0x00, (preset.bank.min(127)) as i32);
                    synth.process_midi_message(ch, 0xC0, preset.preset as i32, 0);
                    synth.process_midi_message(ch, 0xB0, 0x65, 0);
                    synth.process_midi_message(ch, 0xB0, 0x64, 0);
                    synth.process_midi_message(ch, 0xB0, 0x06, BEND_RANGE as i32);
                    synth.process_midi_message(ch, 0xB0, 0x26, 0);
                }
            }
        }
        Ok(synth)
    };
    let evs = events(score, part, take, tune);
    let frame = |t: f64| ((t * rate as f64) as usize).min(frames);
    if n <= 1 {
        return Ok(play_span(&mut synth()?, &evs, frame, 0, frames));
    }
    // A long part is played in pieces, one per core. Each piece starts where every note still
    // sounding at its start was struck (a note rings for `tail` after it is let go), so it plays
    // those notes as they were played; the synthesizer works in blocks of 64 frames, and the pieces
    // start on a block, so every note comes out as it does when the part is played in one go.
    let tail = rate as usize * if matches!(part, Part::Drums(_)) { 6 } else { 3 };
    let mut held: std::collections::HashMap<(u8, u8), Vec<usize>> = std::collections::HashMap::new();
    let mut notes: Vec<(usize, usize)> = Vec::new();
    for &(t, ch, msg) in &evs {
        match msg {
            Msg::On(key, _) => held.entry((ch, key)).or_default().push(frame(t)),
            Msg::Off(key) => {
                notes.extend(held.remove(&(ch, key)).unwrap_or_default().into_iter().map(|on| (on, frame(t))))
            }
            Msg::Bend(_) => {}
        }
    }
    notes.extend(held.into_values().flatten().map(|on| (on, usize::MAX)));
    let cuts: Vec<usize> = (0..=n).map(|k| if k == n { frames } else { k * frames / n / BLOCK * BLOCK }).collect();
    let played: Vec<Result<[Vec<f32>; 2]>> = std::thread::scope(|sc| {
        let jobs: Vec<_> = cuts
            .windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let from = notes
                    .iter()
                    .filter(|&&(on, off)| on < a && off.saturating_add(tail) > a)
                    .map(|n| n.0)
                    .fold(a, usize::min)
                    / BLOCK
                    * BLOCK;
                let (evs, synth) = (&evs, &synth);
                sc.spawn(move || -> Result<[Vec<f32>; 2]> {
                    let [l, r] = play_span(&mut synth()?, evs, frame, from, b);
                    Ok([l[a - from..].to_vec(), r[a - from..].to_vec()])
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("rendering failed")))).collect()
    });
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for p in played {
        let [l, r] = p?;
        left.extend(l);
        right.extend(r);
    }
    Ok([left, right])
}

/// The synthesizer renders in blocks of this many frames.
const BLOCK: usize = 64;

/// How many pieces to play a stretch of `frames` in at once: one per core, none shorter than
/// ten seconds.
pub(crate) fn pieces(frames: usize, rate: u32) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    cores.min(frames / (10 * rate as usize).max(1)).max(1)
}

/// What sounds from frame `from` to `to`, with the events played on `synth`; before `from` it
/// takes only the bends, so each string's channel is bent as it was there.
fn play_span(
    synth: &mut Synthesizer,
    evs: &[Ev],
    frame: impl Fn(f64) -> usize,
    from: usize,
    to: usize,
) -> [Vec<f32>; 2] {
    let mut left = vec![0f32; to - from];
    let mut right = vec![0f32; to - from];
    let mut at = from;
    let mut block = |synth: &mut Synthesizer, upto: usize, at: &mut usize| {
        while *at < upto {
            let n = (upto - *at).min(4096);
            synth.render(&mut left[*at - from..*at - from + n], &mut right[*at - from..*at - from + n]);
            *at += n;
        }
    };
    for &(t, ch, msg) in evs {
        let f = frame(t);
        let ch = ch as i32;
        if f < from {
            if let Msg::Bend(v) = msg {
                synth.process_midi_message(ch, 0xE0, (v & 0x7F) as i32, (v >> 7) as i32);
            }
            continue;
        }
        if f > to {
            break;
        }
        block(synth, f, &mut at);
        match msg {
            Msg::On(key, vel) => synth.note_on(ch, key as i32, vel as i32),
            Msg::Off(key) => synth.note_off(ch, key as i32),
            Msg::Bend(v) => synth.process_midi_message(ch, 0xE0, (v & 0x7F) as i32, (v >> 7) as i32),
        }
    }
    block(synth, to, &mut at);
    [left, right]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One bar of quarter notes at 120 bpm on a standard-tuned guitar track.
    fn guitar(notes: Vec<Vec<Note>>) -> Score {
        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        let beats = notes
            .into_iter()
            .map(|notes| Beat { dur: Duration::plain(4), notes, text: None, stroke: None, whammy: None, chord: None })
            .collect();
        Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            bars: vec![bar],
            tracks: vec![Track {
                name: "g".into(),
                instrument: Instrument::Guitar,
                stem: None,
                strings: vec![64, 59, 55, 50, 45, 40],
                frets: 22,
                capo: 0,
                program: 27,
                bars: vec![Bar { beats }],
            }],
            drums: vec![],
            source: None,
        }
    }

    fn events_of(s: &Score, part: Part) -> Vec<Ev> {
        events(s, part, 0, 0.0)
    }

    /// The notes struck as (time to 10 ms, channel, key), by channel: struck notes come a few
    /// milliseconds early or late.
    fn ons(ev: &[Ev]) -> Vec<(f64, u8, u8)> {
        let mut v: Vec<(f64, u8, u8)> = ev
            .iter()
            .filter_map(|&(t, ch, m)| match m {
                Msg::On(k, _) => Some(((t * 100.0).round() / 100.0, ch, k)),
                _ => None,
            })
            .collect();
        v.sort_by_key(|x| x.1);
        v
    }

    #[test]
    fn hammer_ons_bend_the_ringing_note() {
        let mut a = Note::new(3, 5);
        a.hammer = true;
        let b = Note::new(3, 7);
        let ev = events_of(&guitar(vec![vec![a], vec![b]]), Part::Track(0));
        // struck once, on a G string channel, then bent up two semitones
        assert_eq!(ons(&ev), vec![(0.0, 4, 60)]);
        let up = ev.iter().find(|e| e.0 >= 0.5 && matches!(e.2, Msg::Bend(_))).unwrap();
        assert_eq!(up.2, Msg::Bend(bend_value(2.0)));
        assert!(ev.iter().all(|e| e.1 == 4));
    }

    #[test]
    fn strings_bend_alone_and_palm_mutes_are_short() {
        let mut bent = Note::new(2, 8);
        bent.bend = Some(Bend::up(2.0));
        let mut pm = Note::new(6, 0);
        pm.palm_mute = true;
        let ev = events_of(&guitar(vec![vec![bent, pm]]), Part::Track(0));
        assert_eq!(ons(&ev), vec![(0.0, 2, 67), (0.0, 11, 40)]);
        // the bend goes on the B string's channel only, up to a whole step
        let bends: Vec<u16> = ev.iter().filter_map(|e| if let Msg::Bend(v) = e.2 { Some(v) } else { None }).collect();
        assert!(ev.iter().filter(|e| matches!(e.2, Msg::Bend(_))).all(|e| e.1 == 2));
        assert_eq!(bends.iter().max(), Some(&bend_value(2.0)));
        let off = ev.iter().find(|e| e.1 == 11 && matches!(e.2, Msg::Off(_))).unwrap();
        assert!(off.0 <= PALM + 0.01, "{}", off.0);
    }

    #[test]
    fn a_new_note_leaves_the_bent_one_alone() {
        let mut bent = Note::new(2, 8);
        bent.bend = Some(Bend::up(2.0));
        let ev = events_of(&guitar(vec![vec![bent], vec![Note::new(2, 5)]]), Part::Track(0));
        // the second note on the other B string channel, the first one's bend untouched
        assert_eq!(ons(&ev), vec![(0.0, 2, 67), (0.5, 3, 64)]);
        assert!(!ev.iter().any(|e| e.1 == 2 && e.0 >= 0.45 && matches!(e.2, Msg::Bend(_))));
    }

    #[test]
    fn chords_are_strummed() {
        let chord = |frets: [u8; 3]| frets.iter().enumerate().map(|(i, &f)| Note::new(6 - i as u8, f)).collect();
        let s = guitar(vec![chord([0, 2, 2]), vec![], chord([3, 5, 5]), vec![]]);
        let mut s8 = s.clone();
        // the second chord an eighth later: struck up
        s8.tracks[0].bars[0].beats[0].dur = Duration::plain(8);
        for (s, down) in [(s, true), (s8, false)] {
            let ev = events_of(&s, Part::Track(0));
            let mut second: Vec<(f64, u8)> = ev
                .iter()
                .filter_map(|&(t, _, m)| match m {
                    Msg::On(k, _) if t > 0.2 => Some((t, k)),
                    _ => None,
                })
                .collect();
            second.sort_by(|a, b| a.0.total_cmp(&b.0));
            let keys: Vec<u8> = second.iter().map(|x| x.1).collect();
            assert_eq!(keys, if down { vec![43, 50, 55] } else { vec![55, 50, 43] }, "{second:?}");
            let spread = second[2].0 - second[0].0;
            assert!(spread > 0.004 && spread < 0.03, "{spread}");
        }
    }

    #[test]
    fn filters_in_one_pass_are_the_filters_one_by_one() {
        let rate = 48_000;
        let noise = |seed: u32| -> Vec<f32> {
            let mut h = seed;
            (0..20_000)
                .map(|_| {
                    h ^= h << 13;
                    h ^= h >> 17;
                    h ^= h << 5;
                    h as f32 / u32::MAX as f32 - 0.5
                })
                .collect()
        };
        for preset in [27u8, 30, 25, 33] {
            let filters = tone(&Preset { bank: 0, preset, name: String::new() });
            let (mut l, mut r) = (noise(1), noise(2));
            let (mut l1, mut r1) = (l.clone(), r.clone());
            for f in &filters {
                f.run(&mut l1, rate);
                f.run(&mut r1, rate);
            }
            run_all(&filters, &mut l, &mut r, rate);
            assert!(l == l1 && r == r1, "{preset}");
        }
    }

    #[test]
    fn a_long_part_played_in_pieces_sounds_as_in_one_go() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/sounds/basic.sf2");
        let Ok(bytes) = std::fs::read(path) else { return };
        let font = load(&bytes).unwrap();
        // 30 bars of 2 s over every string: bends, let-ring chords held across the cuts
        let mut s = guitar(vec![]);
        s.bars.clear();
        s.tracks[0].bars.clear();
        for b in 0..30usize {
            let mut m = MasterBar::new(4, 4);
            m.times = (0..=4).map(|i| b as f64 * 2.0 + i as f64 * 0.5).collect();
            s.bars.push(m);
            let beats = (0..4usize)
                .map(|i| {
                    let mut notes: Vec<Note> = vec![Note::new(1 + ((b + i) % 6) as u8, ((b * 3 + i) % 12) as u8)];
                    if i == 1 {
                        let at = |at: f32, semitones: f32| BendPoint { at, semitones };
                        notes[0].bend = Some(Bend { points: vec![at(0.0, 0.0), at(0.5, 1.0), at(1.0, 2.0)] });
                    }
                    if b % 7 == 6 && i == 3 {
                        notes = (1..=6).map(|st| Note { let_ring: true, ..Note::new(st, 2) }).collect();
                    }
                    Beat { dur: Duration::plain(4), notes, text: None, stroke: None, whammy: None, chord: None }
                })
                .collect();
            s.tracks[0].bars.push(Bar { beats });
        }
        let rate = 44_100;
        let frames = rate as usize * 62;
        let clean = Preset { bank: 0, preset: 27, name: String::new() };
        let whole = render_take_in(&s, Part::Track(0), &font, &clean, rate, frames, 0, 0.0, 1).unwrap();
        let cut = render_take_in(&s, Part::Track(0), &font, &clean, rate, frames, 0, 0.0, 5).unwrap();
        let most = |x: &[f32]| x.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(most(&whole[0]) > 0.05);
        for c in 0..2 {
            let diff = whole[c].iter().zip(&cut[c]).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
            assert_eq!(whole[c].len(), cut[c].len());
            assert!(diff < 1e-6, "{diff}");
        }
        // and the room, in pieces
        let [mut l1, mut r1] = whole.clone();
        let [mut l2, mut r2] = whole;
        room_in(&mut l1, &mut r1, rate, 1.0, 1);
        room_in(&mut l2, &mut r2, rate, 1.0, 5);
        let diff = l1.iter().zip(&l2).chain(r1.iter().zip(&r2)).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(diff < 1e-6, "{diff}");
    }

    #[test]
    fn bends_sound_bent() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/sounds/basic.sf2");
        let Ok(bytes) = std::fs::read(path) else { return };
        let font = load(&bytes).unwrap();
        let clean = Preset { bank: 0, preset: 27, name: String::new() };
        // A (440 Hz) on the high E string, held for the bar, bent a whole step in its second half
        let mut n = Note::new(1, 5);
        let at = |at: f32, semitones: f32| BendPoint { at, semitones };
        n.bend = Some(Bend { points: vec![at(0.0, 0.0), at(0.5, 0.0), at(0.75, 2.0), at(1.0, 2.0)] });
        let mut s = guitar(vec![vec![n]]);
        s.tracks[0].bars[0].beats[0].dur = Duration::plain(1);
        let rate = 44_100;
        let [l, _] = render(&s, Part::Track(0), &font, &clean, rate, rate as usize * 2).unwrap();
        let pitch = |a: f64| {
            let x = &l[(a * rate as f64) as usize..((a + 0.1) * rate as f64) as usize];
            let c = |lag: usize| x.iter().zip(&x[lag..]).map(|(p, q)| p * q).sum::<f32>();
            rate as f64 / (60..200).max_by(|&a, &b| c(a).total_cmp(&c(b))).unwrap() as f64
        };
        assert!((pitch(0.1) - 440.0).abs() < 10.0, "{}", pitch(0.1));
        assert!((pitch(1.6) - 493.9).abs() < 12.0, "{}", pitch(1.6));
    }

    /// A bar of eighth notes on a drum track, each beat these notes.
    fn drums(beats: Vec<Vec<Note>>) -> Score {
        let mut s = guitar(vec![]);
        s.tracks.clear();
        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        s.bars = vec![bar];
        let beats = beats
            .into_iter()
            .map(|notes| Beat { dur: Duration::plain(8), notes, text: None, stroke: None, whammy: None, chord: None })
            .collect();
        s.drums = vec![Track {
            name: "Drums".into(),
            instrument: Instrument::Drums,
            stem: None,
            strings: vec![],
            frets: 0,
            capo: 0,
            program: 0,
            bars: vec![Bar { beats }],
        }];
        s
    }

    fn velocities(s: &Score) -> Vec<(u8, u8)> {
        events_of(s, Part::Drums(0))
            .iter()
            .filter_map(|e| match e.2 {
                Msg::On(k, v) => Some((k, v)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn drums_lean_on_the_beat() {
        let hat = Note::new(1, 42);
        let snare = Note::new(1, 38);
        let s = drums(
            (0..8).map(|i| if i % 4 == 2 { vec![hat.clone(), snare.clone()] } else { vec![hat.clone()] }).collect(),
        );
        let v = velocities(&s);
        let hats: Vec<i32> = v.iter().filter(|x| x.0 == 42).map(|x| x.1 as i32).collect();
        // the hi-hat on the beats louder than between them
        let on: i32 = hats.iter().step_by(2).sum::<i32>() / 4;
        let off: i32 = hats.iter().skip(1).step_by(2).sum::<i32>() / 4;
        assert!(on > off + 4, "{hats:?}");
        // the snare well over the hi-hat
        assert!(v.iter().filter(|x| x.0 == 38).all(|x| x.1 as i32 > on + 15), "{v:?}");
    }

    #[test]
    fn dynamics_are_taken_against_the_part() {
        let mut loud = Note::new(1, 38);
        loud.velocity = Some(127);
        let mut soft = Note::new(1, 38);
        soft.velocity = Some(47);
        // a part marked fff throughout plays at its usual level, not all at the top
        let fff = velocities(&drums(vec![vec![loud.clone()]; 8]));
        let f = velocities(&drums(vec![vec![Note::new(1, 38)]; 8]));
        let mean = |v: &[(u8, u8)]| v.iter().map(|x| x.1 as i32).sum::<i32>() / v.len() as i32;
        assert!((mean(&fff) - mean(&f)).abs() <= 3, "{fff:?} {f:?}");
        // a piano note in a forte part is soft
        let mut beats = vec![vec![Note::new(1, 38)]; 8];
        beats[4] = vec![soft];
        let v = velocities(&drums(beats));
        assert!((v[4].1 as i32) < mean(&f) - 30, "{v:?}");
    }

    #[test]
    fn plays_the_built_in_sounds() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/sounds/basic.sf2");
        let Ok(bytes) = std::fs::read(path) else { return };
        let font = load(&bytes).unwrap();
        let ps = presets(&font);
        assert!(ps.iter().any(|p| p.bank == 128), "{ps:?}");
        assert!(ps.iter().any(|p| p.bank == 0 && p.preset == 33), "{ps:?}");

        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        let beat = |notes: Vec<Note>| Beat {
            dur: Duration::plain(4),
            notes,
            text: None,
            stroke: None,
            whammy: None,
            chord: None,
        };
        let kick = Note::new(1, 36);
        let snare = Note::new(1, 38);
        let mut s = Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            bars: vec![bar],
            tracks: vec![],
            drums: vec![Track {
                name: "Drums".into(),
                instrument: Instrument::Drums,
                stem: None,
                strings: vec![],
                frets: 0,
                capo: 0,
                program: 0,
                bars: vec![Bar {
                    beats: vec![
                        beat(vec![kick.clone()]),
                        beat(vec![snare.clone()]),
                        beat(vec![kick]),
                        beat(vec![snare]),
                    ],
                }],
            }],
            source: None,
        };
        let kit = ps.iter().find(|p| p.bank == 128).unwrap();
        let [l, _] = render(&s, Part::Drums(0), &font, kit, 22_050, 22_050 * 3).unwrap();
        let loud = |a: usize, b: usize| l[a..b].iter().fold(0f32, |m, x| m.max(x.abs()));
        // a hit on every beat, quiet before the first
        assert!(loud(0, 10) < 1e-3);
        for k in 0..4 {
            let at = k * 11_025;
            assert!(loud(at, at + 2000) > 0.02, "beat {k}: {}", loud(at, at + 2000));
        }
        s.drums.clear();
        assert!(render(&s, Part::Drums(0), &font, kit, 22_050, 100).is_ok());
    }
}
