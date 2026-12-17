//! Scores for fretted instruments: tablature with the rhythm, the way Guitar Pro keeps it (bars of
//! beats, each a note value with the notes struck on it), plus where each bar falls in the song's
//! recording when the score was written from one. That tie is what lets a score be played, looped
//! and corrected against the recording.
//!
//! The model is the one source: `gp` reads and writes Guitar Pro files from and to it, `edit`
//! changes it, `synth` plays it.

pub mod align;
pub mod edit;
pub mod gp;
pub mod gpif;
pub mod model;
pub mod rig;
pub mod sf2;
pub mod sound;
pub mod synth;

use serde::{Deserialize, Serialize};

/// Ticks per quarter note (as Guitar Pro and MIDI files usually count).
/// Reads any Guitar Pro file we know: GP3, GP4, GP5 (`gp`), GP6 .gpx and GP7-8 .gp (`gpif`).
pub fn read(bytes: &[u8]) -> anyhow::Result<(Score, gp::Skipped)> {
    if gpif::is_gpif(bytes) {
        gpif::read(bytes)
    } else {
        gp::read(bytes)
    }
}

pub const QUARTER: u32 = 960;
pub const WHOLE: u32 = 4 * QUARTER;

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(v: &u8) -> bool {
    *v == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    /// Quarter notes per minute at the start (bars tied to a recording keep their own times).
    pub tempo: f32,
    pub bars: Vec<MasterBar>,
    pub tracks: Vec<Track>,
    /// Drum tracks, kept apart from the fretted ones (they have no strings).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drums: Vec<Track>,
    /// Where the score came from, when it was fetched from a tab site (shown with it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// A score's origin on the web: the site, the page, and what it calls the piece.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub site: String,
    pub url: String,
    pub artist: String,
    pub title: String,
}

/// What a bar is for every track: its time signature, repeats, section name, and where it lies
/// in the recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MasterBar {
    pub num: u8,
    pub den: u8,
    /// Where the bar's beats (`1/den` notes) start in the recording, in seconds, and where the bar
    /// ends: `num + 1` values. Empty for a score not tied to a recording; its bars follow the tempo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<f64>,
    /// Written tempo change at the start of the bar, quarter notes per minute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub repeat_open: bool,
    /// When the bar closes a repeat: how many times the passage is played (2 = twice). 0: no repeat.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub repeat_close: u8,
    /// The passes this bar is played on, when it is part of an alternate ending: bit 0 = first time.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub alternate: u8,
    #[serde(default, skip_serializing_if = "is_false")]
    pub triplet_feel: bool,
}

impl MasterBar {
    pub fn new(num: u8, den: u8) -> MasterBar {
        MasterBar {
            num,
            den,
            times: Vec::new(),
            tempo: None,
            section: None,
            repeat_open: false,
            repeat_close: 0,
            alternate: 0,
            triplet_feel: false,
        }
    }

    /// Length of the bar in ticks.
    pub fn ticks(&self) -> u32 {
        self.num as u32 * self.beat_ticks()
    }

    /// Length of one counted beat (`1/den` note) in ticks.
    pub fn beat_ticks(&self) -> u32 {
        WHOLE / self.den.max(1) as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Instrument {
    Guitar,
    Bass,
    /// A drum kit: its notes' `fret` is the General MIDI percussion key (36 kick, 38 snare…);
    /// `string` only tells notes struck together apart.
    Drums,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub name: String,
    pub instrument: Instrument,
    /// The stem the track was written from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stem: Option<String>,
    /// Open-string MIDI pitches, string 1 (the highest) first.
    pub strings: Vec<u8>,
    pub frets: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub capo: u8,
    /// General MIDI program (from 0), for files and for choosing a sound.
    pub program: u8,
    /// One per master bar.
    pub bars: Vec<Bar>,
}

impl Track {
    /// The sounding MIDI pitch of a fret on a string (1 = highest), capo included.
    pub fn pitch(&self, string: u8, fret: u8) -> u8 {
        self.strings[string as usize - 1] + self.capo + fret
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    pub beats: Vec<Beat>,
    /// A second voice, under the first: its own beats over the same bar (in fingerstyle often
    /// the bass). Empty for most parts. Edits change the first voice only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voice2: Vec<Beat>,
}

impl Bar {
    pub fn new(beats: Vec<Beat>) -> Self {
        Bar { beats, voice2: Vec::new() }
    }

    /// The beats of both voices with the tick each starts on, in time order (the first voice's
    /// before the second's on the same tick).
    pub fn timed(&self) -> Vec<(u32, &Beat)> {
        let mut out: Vec<(u32, &Beat)> = Vec::with_capacity(self.beats.len() + self.voice2.len());
        for voice in [&self.beats, &self.voice2] {
            let mut tick = 0;
            for b in voice {
                out.push((tick, b));
                tick += b.dur.ticks();
            }
        }
        // stable: on the same tick the first voice stays first
        out.sort_by_key(|(t, _)| *t);
        out
    }

    /// Ticks the beats add up to (not always the bar's length while it is being edited).
    pub fn ticks(&self) -> u32 {
        self.beats.iter().map(|b| b.dur.ticks()).sum()
    }
}

/// A note value with what is struck on it; a rest when there are no notes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Beat {
    pub dur: Duration,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// Text over the beat, usually a chord name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Strummed: the notes struck one after another across the strings, not all at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Stroke>,
    /// The whammy bar over the beat: every note of it bent together, in semitones (down below
    /// zero) over the beat's length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whammy: Option<Bend>,
    /// The chord diagram for the chord named in `text`: the shape the hand makes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chord: Option<Chord>,
}

/// A chord diagram: the fret held on each string, from string 1 (the highest); -1 for a string
/// not played, 0 for an open one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chord {
    pub frets: Vec<i8>,
}

impl Chord {
    /// The lowest fret held, where a diagram starts (1 when the shape is near the nut).
    pub fn first_fret(&self) -> u8 {
        let held = self.frets.iter().filter(|&&f| f > 0).map(|&f| f as u8);
        let (lo, hi) = held.fold((u8::MAX, 0), |(lo, hi), f| (lo.min(f), hi.max(f)));
        if lo == u8::MAX || hi <= 5 {
            1
        } else {
            lo
        }
    }
}

/// A strum across the strings of a beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stroke {
    /// Down: from the lowest string to the highest; up: back.
    pub up: bool,
    /// How long the strum takes, as a note value (4 = a quarter … 128); 16 unless the file says.
    pub value: u8,
}

impl Stroke {
    pub fn down() -> Stroke {
        Stroke { up: false, value: 16 }
    }
    pub fn up() -> Stroke {
        Stroke { up: true, value: 16 }
    }
}

impl Beat {
    pub fn rest(dur: Duration) -> Beat {
        Beat { dur, notes: Vec::new(), text: None, stroke: None, whammy: None, chord: None }
    }
    pub fn is_rest(&self) -> bool {
        self.notes.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Duration {
    /// 1 whole, 2 half, 4 quarter ... 64.
    pub value: u8,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dots: u8,
    /// `[n, m]`: n notes in the time of m (a triplet is `[3, 2]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuplet: Option<[u8; 2]>,
}

impl Duration {
    pub const fn plain(value: u8) -> Duration {
        Duration { value, dots: 0, tuplet: None }
    }
    pub const fn dotted(value: u8) -> Duration {
        Duration { value, dots: 1, tuplet: None }
    }
    pub const fn triplet(value: u8) -> Duration {
        Duration { value, dots: 0, tuplet: Some([3, 2]) }
    }

    pub fn ticks(&self) -> u32 {
        let base = WHOLE / self.value.max(1) as u32;
        let dotted = match self.dots {
            0 => base,
            1 => base * 3 / 2,
            _ => base * 7 / 4,
        };
        match self.tuplet {
            Some([n, m]) if n > 0 => dotted * m as u32 / n as u32,
            _ => dotted,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    /// 1 = the highest string.
    pub string: u8,
    pub fret: u8,
    /// Held on from the note before on this string, not struck again.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tie: bool,
    /// Muted: a percussive "x".
    #[serde(default, skip_serializing_if = "is_false")]
    pub dead: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ghost: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub accent: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub palm_mute: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub let_ring: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub staccato: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub vibrato: bool,
    /// Hammer-on or pull-off to the next note on the string.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hammer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<Slide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bend: Option<Bend>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harmonic: Option<Harmonic>,
    /// How hard, as a MIDI velocity, when the file marks a dynamic (ppp 15 … f 95 … fff 127);
    /// unmarked notes are forte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<u8>,
    /// A quick note on the same string leading into this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace: Option<Grace>,
    /// Picked over and over for the note's length: the note value of each stroke (8, 16 or 32).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tremolo: Option<u8>,
}

impl Note {
    pub fn new(string: u8, fret: u8) -> Note {
        Note { string, fret, ..Default::default() }
    }
}

/// Guitar Pro's dynamics, ppp to fff, as MIDI velocities (forte, the default, is 95).
pub const DYNAMICS: [u8; 8] = [15, 31, 47, 63, 79, 95, 111, 127];
pub const FORTE: u8 = 95;

/// The velocity of a dynamic (1 = ppp … 8 = fff); `None` for forte, which notes are unless marked.
pub fn dynamic_velocity(level: i8) -> Option<u8> {
    let v = DYNAMICS[(level.clamp(1, 8) - 1) as usize];
    (v != FORTE).then_some(v)
}

/// The nearest dynamic (1 = ppp … 8 = fff) of a velocity.
pub fn velocity_dynamic(v: u8) -> i8 {
    let k = DYNAMICS.iter().enumerate().min_by_key(|(_, d)| (**d as i32 - v as i32).abs()).map_or(5, |(k, _)| k);
    k as i8 + 1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Slide {
    /// To the next note, which is struck again.
    Shift,
    /// To the next note, which is not struck again.
    Legato,
    InFromBelow,
    InFromAbove,
    OutDown,
    OutUp,
}

/// A bend as points over the note's length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bend {
    pub points: Vec<BendPoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BendPoint {
    /// 0 at the note's start, 1 at its end.
    pub at: f32,
    pub semitones: f32,
}

impl Bend {
    /// Bent up by `semitones` and held.
    pub fn up(semitones: f32) -> Bend {
        Bend {
            points: vec![
                BendPoint { at: 0.0, semitones: 0.0 },
                BendPoint { at: 0.25, semitones },
                BendPoint { at: 1.0, semitones },
            ],
        }
    }
    /// The highest the bend goes.
    pub fn peak(&self) -> f32 {
        self.points.iter().map(|p| p.semitones).fold(0.0, f32::max)
    }
    /// Semitones at `at` (0..1), straight lines between points.
    pub fn at(&self, at: f32) -> f32 {
        let p = &self.points;
        match p.iter().position(|q| q.at >= at) {
            None => p.last().map_or(0.0, |q| q.semitones),
            Some(0) => p[0].semitones,
            Some(i) => {
                let (a, b) = (p[i - 1], p[i]);
                let f = if b.at > a.at { (at - a.at) / (b.at - a.at) } else { 1.0 };
                a.semitones + f * (b.semitones - a.semitones)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Harmonic {
    Natural,
    Artificial,
    Tapped,
    Pinch,
    Semi,
}

/// A grace note: a quick note on the string just before the beat (or on it, taking the start of
/// the note it leads into).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grace {
    pub fret: u8,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dead: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub on_beat: bool,
    /// Its note value: 16, 32 or 64.
    pub value: u8,
    /// How it goes into the main note.
    #[serde(default, skip_serializing_if = "GraceInto::is_none")]
    pub into: GraceInto,
}

impl Grace {
    pub fn new(fret: u8) -> Grace {
        Grace { fret, dead: false, on_beat: false, value: 32, into: GraceInto::None }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GraceInto {
    /// Struck again.
    #[default]
    None,
    Slide,
    Bend,
    /// Hammered on or pulled off.
    Hammer,
}

impl GraceInto {
    fn is_none(&self) -> bool {
        *self == GraceInto::None
    }
}

/// One pass through a bar while the score plays: which bar, and where its beats fall.
#[derive(Debug, Clone, PartialEq)]
pub struct Played {
    pub bar: usize,
    /// Start of each counted beat, then the end of the bar, in seconds: `num + 1` values.
    pub times: Vec<f64>,
}

impl Played {
    pub fn start(&self) -> f64 {
        self.times[0]
    }
    pub fn end(&self) -> f64 {
        *self.times.last().unwrap()
    }
    /// The time of a tick inside the bar, straight between the counted beats.
    pub fn time(&self, bar: &MasterBar, tick: u32) -> f64 {
        let bt = bar.beat_ticks() as f64;
        let n = self.times.len() - 1;
        let x = tick as f64 / bt;
        let k = (x.floor() as usize).min(n.saturating_sub(1));
        self.times[k] + (x - k as f64) * (self.times[k + 1] - self.times[k])
    }
}

impl Score {
    /// True when every bar has its place in a recording.
    pub fn anchored(&self) -> bool {
        !self.bars.is_empty() && self.bars.iter().all(|b| b.times.len() == b.num as usize + 1)
    }

    /// The bars in the order they are played, with their times. A score tied to a recording is
    /// played straight through at its own times; otherwise repeats and alternate endings are
    /// followed and the times come from the tempo.
    pub fn timeline(&self) -> Vec<Played> {
        if self.anchored() {
            return self.bars.iter().enumerate().map(|(bar, b)| Played { bar, times: b.times.clone() }).collect();
        }
        let mut out = Vec::new();
        let mut t = 0.0;
        let mut tempo = self.tempo.max(1.0) as f64;
        for i in self.play_order() {
            let b = &self.bars[i];
            if let Some(x) = b.tempo {
                tempo = x.max(1.0) as f64;
            }
            let beat = 60.0 / tempo * 4.0 / b.den.max(1) as f64;
            let times: Vec<f64> = (0..=b.num as usize).map(|k| t + k as f64 * beat).collect();
            t = *times.last().unwrap();
            out.push(Played { bar: i, times });
        }
        out
    }

    /// Bar indices in playing order, repeats and alternate endings followed.
    pub fn play_order(&self) -> Vec<usize> {
        let n = self.bars.len();
        let mut out = Vec::new();
        let (mut i, mut start, mut pass) = (0usize, 0usize, 1u8);
        while i < n && out.len() < 20 * n.max(1) {
            let b = &self.bars[i];
            if b.repeat_open && i != start {
                start = i;
                pass = 1;
            }
            if b.alternate != 0 && pass <= 8 && b.alternate & (1 << (pass - 1)) == 0 {
                i += 1;
                continue;
            }
            out.push(i);
            if b.repeat_close > 0 {
                if pass < b.repeat_close {
                    pass += 1;
                    i = start;
                    continue;
                }
                pass = 1;
                start = i + 1;
            }
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(Duration::plain(4).ticks(), 960);
        assert_eq!(Duration::dotted(8).ticks(), 720);
        assert_eq!(Duration::triplet(8).ticks(), 320);
        assert_eq!(Duration { value: 4, dots: 2, tuplet: None }.ticks(), 1680);
        assert_eq!(Duration { value: 16, dots: 0, tuplet: Some([5, 4]) }.ticks(), 192);
    }

    fn bars(n: usize) -> Vec<MasterBar> {
        (0..n).map(|_| MasterBar::new(4, 4)).collect()
    }

    #[test]
    fn repeats_and_endings() {
        let mut s = Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            bars: bars(6),
            tracks: vec![],
            drums: Vec::new(),
            source: None,
        };
        // |: 1 2 [1. 3 :| [2. 4 ] 5
        s.bars[1].repeat_open = true;
        s.bars[3].alternate = 1;
        s.bars[3].repeat_close = 2;
        s.bars[4].alternate = 2;
        assert_eq!(s.play_order(), vec![0, 1, 2, 3, 1, 2, 4, 5]);
        // played three times, no endings
        let mut s2 = s.clone();
        s2.bars[3].alternate = 0;
        s2.bars[4].alternate = 0;
        s2.bars[3].repeat_close = 3;
        assert_eq!(s2.play_order(), vec![0, 1, 2, 3, 1, 2, 3, 1, 2, 3, 4, 5]);
        let tl = s.timeline();
        assert_eq!(tl.len(), 8);
        assert!((tl[1].start() - 2.0).abs() < 1e-9);
        assert!((tl[7].end() - 16.0).abs() < 1e-9);
    }

    #[test]
    fn time_inside_a_bar() {
        let b = MasterBar::new(4, 4);
        let p = Played { bar: 0, times: vec![0.0, 0.5, 1.5, 2.0, 2.5] };
        assert!((p.time(&b, 0) - 0.0).abs() < 1e-9);
        assert!((p.time(&b, 1440) - 1.0).abs() < 1e-9);
        assert!((p.time(&b, 3840) - 2.5).abs() < 1e-9);
    }

    #[test]
    fn bends() {
        let b = Bend::up(2.0);
        assert_eq!(b.peak(), 2.0);
        assert!((b.at(0.125) - 1.0).abs() < 1e-6);
        assert_eq!(b.at(0.9), 2.0);
    }
}
