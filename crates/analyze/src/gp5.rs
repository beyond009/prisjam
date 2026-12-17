//! Scores from `tab::Tab`s, and Guitar Pro 5 files of them (written by `score::gp`): one track
//! per tab, bars and time signatures from the beat grid, each bar tied to where it was played,
//! the tempo following the grid bar by bar (so Guitar Pro's playback keeps pace with the
//! recording), section markers on bars and chord names over the first track.
//! tools/ci/check_gp5.py reads the files back with PyGuitarPro.

#[cfg(test)]
use crate::tab::Instrument;
use crate::tab::{Event, Fretted, Grid, Tab, TICKS_PER_BEAT};
use anyhow::Result;
use std::path::Path;

pub struct Track<'a> {
    pub name: &'a str,
    pub tab: &'a Tab,
    /// General MIDI program for playback.
    pub program: u8,
}

pub struct Song<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub grid: &'a Grid,
    pub tracks: Vec<Track<'a>>,
    /// Section names from their start (seconds), placed on the nearest bar.
    pub sections: Vec<(f64, String)>,
    /// Chord names from their start (seconds), placed on the nearest beat.
    pub chords: Vec<(f64, String)>,
}

/// How far (seconds) Guitar Pro's playback may drift from the recording before a new tempo is
/// written: small enough to stay in step, large enough that jitter in the beats doesn't put a
/// tempo mark on every bar.
const MAX_DRIFT: f64 = 0.06;
/// Most a written tempo differs from the bar's own while catching up.
const MAX_CATCH_UP: f64 = 0.08;
/// Bars a new tempo is chosen for.
const AHEAD: usize = 4;

/// The tempo at the start and where it changes (per bar): kept until playback at it would be
/// more than `MAX_DRIFT` off the recording, then set so the bar ends where it was played.
fn tempo_marks(grid: &Grid) -> (i32, Vec<Option<i32>>) {
    let bar = |m: usize| {
        let r = grid.bar(m);
        (r.len() as f64, grid.beats[r.end] - grid.beats[r.start])
    };
    let to_bpm = |beats: f64, secs: f64| (60.0 * beats / secs.max(0.05)).round().clamp(30.0, 300.0) as i32;
    let first = if grid.bars.is_empty() { grid.bpm().round() as i32 } else { to_bpm(bar(0).0, bar(0).1) };
    let mut current = first;
    // playback minus recording at the start of the bar, seconds
    let mut drift = 0.0;
    let marks = (0..grid.bars.len())
        .map(|m| {
            let (beats, secs) = bar(m);
            let mut mark = None;
            if m > 0 && (drift + 60.0 * beats / current as f64 - secs).abs() > MAX_DRIFT {
                // the tempo of the next few bars, making up the drift over them, but within
                // MAX_CATCH_UP of their own tempo (so it does not overshoot and swing back)
                let (b, t) =
                    (m..(m + AHEAD).min(grid.bars.len())).map(bar).fold((0.0, 0.0), |a, x| (a.0 + x.0, a.1 + x.1));
                let own = 60.0 * b / t.max(0.05);
                let t =
                    (60.0 * b / (t - drift).max(0.05)).clamp(own * (1.0 - MAX_CATCH_UP), own * (1.0 + MAX_CATCH_UP));
                let t = t.round().clamp(30.0, 300.0) as i32;
                if t != current {
                    current = t;
                    mark = Some(t);
                }
            }
            drift += 60.0 * beats / current as f64 - secs;
            mark
        })
        .collect();
    (first, marks)
}

/// The bar starting nearest `t`.
fn nearest_bar(grid: &Grid, t: f64) -> usize {
    (0..grid.bars.len())
        .min_by(|&a, &b| (grid.beats[grid.bars[a]] - t).abs().total_cmp(&(grid.beats[grid.bars[b]] - t).abs()))
        .unwrap_or(0)
}

/// The tick of the beat starting nearest `t`.
fn nearest_beat(grid: &Grid, t: f64) -> u64 {
    let (k, f) = grid.locate(t);
    (k as u64 + (f >= 0.5) as u64) * TICKS_PER_BEAT
}

pub fn encode(song: &Song) -> Vec<u8> {
    score::gp::write(&to_score(song))
}

/// The tabs as a score, bars tied to the grid's beats.
pub fn to_score(song: &Song) -> score::Score {
    let grid = song.grid;
    let (tempo, marks) = tempo_marks(grid);
    let mut bars: Vec<score::MasterBar> = (0..grid.bars.len())
        .map(|m| {
            let r = grid.bar(m);
            let mut b = score::MasterBar::new(r.len() as u8, 4);
            b.times = grid.beats[r.start..=r.end].to_vec();
            b.tempo = marks[m].map(|t| t as f32);
            b
        })
        .collect();
    for (t, name) in &song.sections {
        if !bars.is_empty() {
            bars[nearest_bar(grid, *t)].section = Some(name.clone());
        }
    }

    // chord names over the first track, each on the beat nearest its start
    let mut chords: Vec<(u64, &str)> = Vec::new();
    for (t, name) in &song.chords {
        let tick = nearest_beat(grid, *t);
        match chords.last().copied() {
            // two on one beat: the later one
            Some((at, _)) if at == tick => chords.last_mut().unwrap().1 = name,
            Some((_, same)) if same == name => {}
            _ => chords.push((tick, name)),
        }
    }
    let cuts: Vec<u64> = chords.iter().map(|c| c.0).collect();

    let tracks: Vec<score::Track> = song
        .tracks
        .iter()
        .enumerate()
        .map(|(ti, t)| score::Track {
            name: t.name.to_string(),
            instrument: t.tab.instrument,
            stem: None,
            strings: t.tab.tuning.strings.clone(),
            frets: t.tab.tuning.frets,
            capo: 0,
            program: t.program,
            bars: (0..grid.bars.len())
                .map(|m| score::Bar {
                    voice2: Vec::new(),
                    beats: bar_beats(t.tab, grid, m, if ti == 0 { &cuts } else { &[] })
                        .into_iter()
                        .map(|b| score::Beat {
                            dur: b.dur.to_score(),
                            // a drum hit isn't held: what's left of one carried over a beat or bar is a rest
                            notes: if b.tie && t.tab.instrument == crate::tab::Instrument::Drums {
                                Vec::new()
                            } else {
                                b.notes
                                    .iter()
                                    .map(|f| score::Note { tie: b.tie, ..score::Note::new(f.string, f.fret) })
                                    .collect()
                            },
                            text: if ti == 0 {
                                chords.binary_search_by_key(&b.tick, |c| c.0).ok().map(|i| chords[i].1.to_string())
                            } else {
                                None
                            },
                            stroke: None,
                            whammy: None,
                            chord: None,
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    score::Score {
        title: song.title.to_string(),
        artist: song.artist.to_string(),
        tempo: tempo as f32,
        bars,
        // drum parts go apart, without strings
        tracks: tracks.iter().filter(|t| t.instrument != crate::tab::Instrument::Drums).cloned().collect(),
        drums: tracks.into_iter().filter(|t| t.instrument == crate::tab::Instrument::Drums).collect(),
        source: None,
    }
}

pub fn write(path: &Path, song: &Song) -> Result<()> {
    std::fs::write(path, encode(song))?;
    Ok(())
}

/// A note value: `value` is -2 whole, -1 half, 0 quarter, 1 eighth, 2 sixteenth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dur {
    value: i8,
    dotted: bool,
    triplet: bool,
}

impl Dur {
    fn to_score(self) -> score::Duration {
        score::Duration {
            value: 1 << (self.value + 2),
            dots: self.dotted as u8,
            tuplet: self.triplet.then_some([3, 2]),
        }
    }
}

const fn dur(value: i8, dotted: bool, triplet: bool) -> Dur {
    Dur { value, dotted, triplet }
}

/// Whole-beat values in ticks, longest first.
const BEATS: [(u64, Dur); 5] = [
    (48, dur(-2, false, false)),
    (36, dur(-1, true, false)),
    (24, dur(-1, false, false)),
    (18, dur(0, true, false)),
    (12, dur(0, false, false)),
];

/// Cuts `t..end` (inside one bar) into written note values: whole beats from a beat start, else
/// values that stay inside the beat and fit its division.
fn split(mut t: u64, end: u64, bar_start: u64, subs: &[u8]) -> Vec<Dur> {
    let mut out = Vec::new();
    while t < end {
        let beat = (t / TICKS_PER_BEAT) as usize;
        let o = t % TICKS_PER_BEAT;
        let left = end - t;
        let whole = (o == 0)
            .then(|| {
                BEATS.iter().find(|(d, _)| {
                    *d <= left
                        && (*d != 48 || t == bar_start)
                        // a dotted quarter ends half way into the next beat, which must be in sixteenths
                        && (*d != 18 || subs.get(beat + 1) == Some(&4))
                })
            })
            .flatten();
        let (d, v) = match whole {
            Some(&(d, v)) => (d, v),
            None => {
                let room = left.min(TICKS_PER_BEAT - o);
                // (ticks, value, offsets in the beat it may start at)
                let options: &[(u64, Dur, &[u64])] = if subs.get(beat) == Some(&3) {
                    &[(8, dur(0, false, true), &[0, 4]), (4, dur(1, false, true), &[0, 4, 8])]
                } else {
                    &[
                        (9, dur(1, true, false), &[0, 3]),
                        (6, dur(1, false, false), &[0, 6]),
                        (3, dur(2, false, false), &[0, 3, 6, 9]),
                    ]
                };
                match options.iter().find(|(d, _, at)| *d <= room && at.contains(&o)) {
                    Some(&(d, v, _)) => (d, v),
                    // off the beat's division (should not happen): its shortest value
                    None => {
                        let &(d, v, _) = options.last().unwrap();
                        (d, v)
                    }
                }
            }
        };
        out.push(v);
        t += d;
    }
    out
}

/// A written beat: a rest, or notes (tied over from the previous beat when `tie`).
struct Beat {
    tick: u64,
    dur: Dur,
    notes: Vec<Fretted>,
    tie: bool,
}

/// The beats of one bar, also split at `cuts` (ticks where a chord name goes) so that a beat
/// starts there.
fn bar_beats(tab: &Tab, grid: &Grid, bar: usize, cuts: &[u64]) -> Vec<Beat> {
    let beats = grid.bar(bar);
    let (t0, t1) = (beats.start as u64 * TICKS_PER_BEAT, beats.end as u64 * TICKS_PER_BEAT);
    // (from, to, notes, tied over at `from`)
    let mut spans: Vec<(u64, u64, &[Fretted], bool)> = Vec::new();
    let mut t = t0;
    let first = tab.events.partition_point(|e: &Event| e.tick + e.len <= t0);
    for e in tab.events[first..].iter().take_while(|e| e.tick < t1) {
        let (a, b) = (e.tick.max(t0), (e.tick + e.len).min(t1));
        if a > t {
            spans.push((t, a, &[], false));
        }
        spans.push((a, b, &e.notes, e.tick < t0));
        t = b;
    }
    if t < t1 {
        spans.push((t, t1, &[], false));
    }
    let mut out = Vec::new();
    for (a, b, notes, tied) in spans {
        let mut at = a;
        for end in cuts.iter().copied().filter(|&c| c > a && c < b).chain([b]) {
            let mut tick = at;
            for (i, dur) in split(at, end, t0, &tab.subs).into_iter().enumerate() {
                out.push(Beat {
                    tick,
                    dur,
                    notes: notes.to_vec(),
                    tie: !notes.is_empty() && (tied || at > a || i > 0),
                });
                tick += dur_ticks(dur);
            }
            at = end;
        }
    }
    out
}

fn dur_ticks(d: Dur) -> u64 {
    let base = match d.value {
        -2 => 48,
        -1 => 24,
        0 => 12,
        1 => 6,
        _ => 3,
    };
    if d.dotted {
        base * 3 / 2
    } else if d.triplet {
        base * 2 / 3
    } else {
        base
    }
}

#[cfg(test)]
struct W(Vec<u8>);

#[cfg(test)]
impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn i8(&mut self, v: i8) {
        self.0.push(v as u8);
    }
    fn i16(&mut self, v: i16) {
        self.0.extend(v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend(v.to_le_bytes());
    }
    fn zeros(&mut self, n: usize) {
        self.0.extend(std::iter::repeat_n(0, n));
    }
    /// One length byte, then the text padded to `size`.
    fn byte_size_string(&mut self, s: &str, size: usize) {
        let b = latin1(s, size);
        self.u8(b.len() as u8);
        self.0.extend(&b);
        self.zeros(size - b.len());
    }
    /// Length + 1 as an int, the length as a byte, the text.
    fn int_byte_size_string(&mut self, s: &str) {
        let b = latin1(s, 255);
        self.i32(b.len() as i32 + 1);
        self.u8(b.len() as u8);
        self.0.extend(&b);
    }
}

#[cfg(test)]
/// Text as Guitar Pro 5 stores it (one byte per character). Anything outside Latin-1, such as a
/// Chinese title, would come out garbled, so it is left out.
fn latin1(s: &str, max: usize) -> Vec<u8> {
    let s: String = s
        .chars()
        .map(|c| match c {
            '♯' => '#',
            '♭' => 'b',
            c => c,
        })
        .collect();
    if s.chars().any(|c| c as u32 > 0xff) {
        return Vec::new();
    }
    s.chars().take(max).map(|c| c as u8).collect()
}

#[cfg(test)]
/// MIDI channel (0-based) of track `i`, skipping the drum channel; its effect channel is the next one.
fn channel(i: usize) -> usize {
    let c = 2 * i;
    if c >= 9 {
        c + 2
    } else {
        c
    }
}

#[cfg(test)]
fn encode_old(song: &Song) -> Vec<u8> {
    let grid = song.grid;
    let mut w = W(Vec::with_capacity(1 << 16));
    w.byte_size_string("FICHIER GUITAR PRO v5.00", 30);

    // title, subtitle, artist, album, words, music, copyright, tab, instructions, notice lines
    for s in [song.title, "", song.artist, "", "", "", "", "Prisjam", ""] {
        w.int_byte_size_string(s);
    }
    w.i32(0);
    // lyrics: track, then five lines (first bar, text)
    w.i32(0);
    for _ in 0..5 {
        w.i32(1);
        w.i32(0);
    }
    // page setup: size, margins (left, right, top, bottom), scale, header/footer flags and texts
    for v in [210, 297, 10, 10, 15, 10, 100] {
        w.i32(v);
    }
    w.u8(0xff);
    w.u8(0x01);
    for s in [
        "%TITLE%",
        "%SUBTITLE%",
        "%ARTIST%",
        "%ALBUM%",
        "Words by %WORDS%",
        "Music by %MUSIC%",
        "Words & Music by %WORDSMUSIC%",
        "Copyright %COPYRIGHT%",
        "All Rights Reserved - International Copyright Secured",
        "Page %N%/%P%",
    ] {
        w.int_byte_size_string(s);
    }
    let (tempo, tempo_marks) = tempo_marks(grid);
    w.int_byte_size_string("Moderate");
    w.i32(tempo);
    w.i8(0); // key
    w.i32(0); // octave

    // 64 MIDI channels: program, volume, balance, chorus, reverb, phaser, tremolo (in eighths), 2 spare
    for c in 0..64 {
        let track = song.tracks.iter().enumerate().find(|(i, _)| c == channel(*i) || c == channel(*i) + 1);
        let program = match track {
            Some((_, t)) => t.program as i32,
            None if c % 16 == 9 => -1,
            None => 25,
        };
        w.i32(program);
        for v in [13, 8, 0, 0, 0, 0] {
            w.i8(v);
        }
        w.zeros(2);
    }
    // no coda / segno directions
    for _ in 0..19 {
        w.i16(-1);
    }
    w.i32(0); // master reverb
    w.i32(grid.bars.len() as i32);
    w.i32(song.tracks.len() as i32);

    // bar headers: time signature when it changes (always with beam groups), key on the first,
    // section markers
    let mut markers: Vec<Option<String>> = vec![None; grid.bars.len()];
    for (i, (t, name)) in song.sections.iter().enumerate() {
        let name = if latin1(name, 255).is_empty() { format!("Section {}", i + 1) } else { name.clone() };
        markers[nearest_bar(grid, *t)] = Some(name);
    }
    let mut previous = 0;
    for (m, marker) in markers.iter().enumerate() {
        let beats = grid.bar(m).len();
        if m > 0 {
            w.zeros(1);
        }
        let mut flags = 0u8;
        if beats != previous {
            flags |= 0x01;
        }
        if m == 0 {
            flags |= 0x02 | 0x40;
        }
        if marker.is_some() {
            flags |= 0x20;
        }
        w.u8(flags);
        if flags & 0x01 != 0 {
            w.i8(beats as i8);
        }
        if flags & 0x02 != 0 {
            w.i8(4);
        }
        if let Some(name) = marker {
            w.int_byte_size_string(name);
            w.0.extend([200, 40, 40, 0]);
        }
        if flags & 0x40 != 0 {
            w.i8(0);
            w.i8(0);
        }
        if flags & 0x03 != 0 {
            for _ in 0..4 {
                w.u8(2);
            }
        }
        w.zeros(1);
        w.u8(0); // triplet feel
        previous = beats;
    }

    for (i, t) in song.tracks.iter().enumerate() {
        let tuning = &t.tab.tuning;
        w.zeros(1);
        w.u8(0x08); // visible
        w.byte_size_string(t.name, 40);
        w.i32(tuning.strings.len() as i32);
        for s in 0..7 {
            w.i32(tuning.strings.get(s).copied().unwrap_or(0) as i32);
        }
        w.i32(1); // port
        w.i32(channel(i) as i32 + 1);
        w.i32(channel(i) as i32 + 2);
        w.i32(24); // frets shown
        w.i32(0); // capo
        let color = match t.tab.instrument {
            Instrument::Guitar => [214, 140, 69],
            Instrument::Bass => [86, 124, 176],
            Instrument::Drums => [176, 96, 80],
        };
        w.0.extend(color);
        w.zeros(1);
        w.i16(0x0043); // tablature, notation, chord diagram list
        w.u8(0); // auto accentuation
        w.u8(0); // bank
        w.u8(0); // humanize
        let transpose = if tuning.lowest() < 35 { 12 } else { 0 };
        w.i32(transpose);
        w.i32(transpose);
        w.i32(100);
        w.zeros(12);
        // RSE instrument: none
        w.i32(-1);
        w.i32(-1);
        w.i32(-1);
        w.i16(-1);
        w.zeros(1);
    }
    w.zeros(2);

    // chord names over the first track, each on the beat nearest its start
    let mut chords: Vec<(u64, &str)> = Vec::new();
    for (t, name) in &song.chords {
        let tick = nearest_beat(grid, *t);
        match chords.last().copied() {
            // two on one beat: the later one
            Some((at, _)) if at == tick => chords.last_mut().unwrap().1 = name,
            Some((_, same)) if same == name => {}
            _ => chords.push((tick, name)),
        }
    }
    chords.retain(|c| !latin1(c.1, 255).is_empty());
    let cuts: Vec<u64> = chords.iter().map(|c| c.0).collect();

    for (m, &tempo_mark) in tempo_marks.iter().enumerate() {
        for (ti, t) in song.tracks.iter().enumerate() {
            let beats = bar_beats(t.tab, grid, m, if ti == 0 { &cuts } else { &[] });
            w.i32(beats.len() as i32);
            for (bi, b) in beats.iter().enumerate() {
                let text = if ti == 0 {
                    chords.binary_search_by_key(&b.tick, |c| c.0).ok().map(|i| chords[i].1)
                } else {
                    None
                };
                let tempo = if ti == 0 && bi == 0 { tempo_mark } else { None };
                let mut flags = 0u8;
                if b.dur.dotted {
                    flags |= 0x01;
                }
                if text.is_some() {
                    flags |= 0x04;
                }
                if tempo.is_some() {
                    flags |= 0x10;
                }
                if b.dur.triplet {
                    flags |= 0x20;
                }
                if b.notes.is_empty() {
                    flags |= 0x40;
                }
                w.u8(flags);
                if b.notes.is_empty() {
                    w.u8(0x02); // rest
                }
                w.i8(b.dur.value);
                if b.dur.triplet {
                    w.i32(3);
                }
                if let Some(text) = text {
                    w.int_byte_size_string(text);
                }
                if let Some(bpm) = tempo {
                    // mix table: only the tempo changes (instrument, RSE instrument, volume ... tremolo unset)
                    w.i8(-1);
                    w.i32(-1);
                    w.i32(-1);
                    w.i32(-1);
                    w.i16(-1);
                    w.zeros(1);
                    w.zeros(1);
                    for _ in 0..6 {
                        w.i8(-1);
                    }
                    w.int_byte_size_string("");
                    w.i32(bpm);
                    w.i8(0); // at once
                    w.u8(0); // applies to this track's channel settings: none
                    w.i8(-1); // wah: none
                }
                w.u8(b.notes.iter().fold(0, |m, n| m | 1 << (7 - n.string)));
                for n in &b.notes {
                    w.u8(0x20); // type and fret follow
                    w.u8(if b.tie { 2 } else { 1 });
                    w.i8(if b.tie { 0 } else { n.fret as i8 });
                    w.u8(0);
                }
                w.i16(0);
            }
            // second voice: one empty beat
            w.i32(1);
            w.u8(0x40);
            w.u8(0x00);
            w.i8(0);
            w.u8(0);
            w.i16(0);
            w.u8(0); // line break
        }
    }
    w.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: Dur = dur(0, false, false);
    const E: Dur = dur(1, false, false);
    const S: Dur = dur(2, false, false);

    #[test]
    fn note_values() {
        let straight = [4u8; 8];
        assert_eq!(split(0, 48, 0, &straight), vec![dur(-2, false, false)]);
        assert_eq!(split(12, 48, 0, &straight), vec![dur(-1, true, false)]);
        assert_eq!(split(0, 18, 0, &straight), vec![dur(0, true, false)]);
        assert_eq!(split(6, 24, 0, &straight), vec![E, Q]);
        assert_eq!(split(3, 12, 0, &straight), vec![dur(1, true, false)]);
        assert_eq!(split(3, 15, 0, &straight), vec![dur(1, true, false), S]);
        assert_eq!(split(9, 21, 0, &straight), vec![S, dur(1, true, false)]);
        let trip = [3u8, 4, 4, 4];
        assert_eq!(split(0, 8, 0, &trip), vec![dur(0, false, true)]);
        assert_eq!(split(8, 12, 0, &trip), vec![dur(1, false, true)]);
        // no dotted quarter into a triplet beat
        assert_eq!(split(0, 20, 0, &[4, 3, 4]), vec![Q, dur(0, false, true)]);
    }

    #[test]
    fn tempo_follows_the_recording() {
        // steady with a little jitter: no changes
        let b: Vec<f64> = (0..65).map(|i| i as f64 * 0.5 + if i % 2 == 1 { 0.004 } else { 0.0 }).collect();
        let d: Vec<f64> = b.iter().step_by(4).copied().collect();
        let (first, marks) = tempo_marks(&Grid::new(&b, &d, Some(4), 0.0));
        assert_eq!(first, 120);
        assert!(marks.iter().all(|m| m.is_none()), "{marks:?}");
        // half way, the beats get 10% faster: a change there, and playback ends in step
        let b: Vec<f64> =
            (0..65).map(|i| if i <= 32 { i as f64 * 0.5 } else { 16.0 + (i - 32) as f64 * 0.45 }).collect();
        let d: Vec<f64> = b.iter().step_by(4).copied().collect();
        let grid = Grid::new(&b, &d, Some(4), 0.0);
        let (first, marks) = tempo_marks(&grid);
        assert_eq!(marks.iter().flatten().copied().collect::<Vec<_>>(), vec![133]);
        let mut t = 0.0;
        let mut bpm = first as f64;
        for (m, mark) in marks.iter().enumerate() {
            bpm = mark.map_or(bpm, |x| x as f64);
            t += 60.0 * grid.bar(m).len() as f64 / bpm;
        }
        assert!((t - grid.beats[*grid.bars.last().unwrap() + 4]).abs() < MAX_DRIFT, "{t}");
    }

    /// The score route writes the same bytes as the old direct writer did, on a busy random tab.
    #[test]
    fn same_as_the_direct_writer() {
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let beats: Vec<f64> = (0..130).map(|i| i as f64 * 0.31 + 0.01 * (i % 3) as f64).collect();
        let downbeats: Vec<f64> = beats.iter().step_by(4).copied().collect();
        let grid = Grid::new(&beats, &downbeats, Some(4), 0.0);
        let mut notes = Vec::new();
        let mut t = 0.2;
        while t < 38.0 {
            let len = 0.05 + rnd() * 0.6;
            for k in 0..1 + (rnd() * 3.0) as usize {
                notes.push(crate::Note {
                    start: t,
                    end: t + len,
                    pitch: 40 + (rnd() * 36.0) as u8 + k as u8,
                    amplitude: 0.5,
                    bends: None,
                });
            }
            t += 0.07 + rnd() * 0.5;
        }
        let tab = Tab::new(&notes, &grid, Instrument::Guitar, crate::tab::Tuning::guitar());
        let song = Song {
            title: "Random",
            artist: "Nobody",
            grid: &grid,
            tracks: vec![
                Track { name: "Guitar", tab: &tab, program: 27 },
                Track { name: "Again", tab: &tab, program: 29 },
            ],
            sections: vec![(0.0, "Intro".into()), (10.0, "Verse".into()), (20.5, "Chorus".into())],
            chords: (0..30).map(|i| (i as f64 * 1.27, ["C", "G", "Am", "F♯m"][i % 4].to_string())).collect(),
        };
        let mut s = to_score(&song);
        for t in &mut s.tracks {
            t.frets = 24;
        }
        assert_eq!(score::gp::write(&s), encode_old(&song));
    }

    #[test]
    fn ties_over_the_bar() {
        let b: Vec<f64> = (0..8).map(|i| i as f64 * 0.5).collect();
        let grid = Grid::new(&b, &[0.0, 2.0], Some(4), 0.0);
        let tab = Tab {
            instrument: Instrument::Guitar,
            tuning: crate::tab::Tuning::guitar(),
            subs: vec![4; 8],
            events: vec![Event { tick: 36, len: 24, notes: vec![Fretted { string: 1, fret: 3 }] }],
            dropped: 0,
        };
        let one = bar_beats(&tab, &grid, 0, &[]);
        assert_eq!(one.len(), 2); // dotted half rest, quarter
        assert!(one[0].notes.is_empty() && one[0].dur == dur(-1, true, false));
        assert!(!one[1].tie && one[1].dur == Q);
        let two = bar_beats(&tab, &grid, 1, &[]);
        assert!(two[0].tie && two[0].dur == Q);
        assert!(two[1].notes.is_empty());
        // a chord name half way through the held note splits it
        let cut = bar_beats(&tab, &grid, 0, &[42]);
        assert_eq!(cut.iter().map(|b| (b.tick, b.tie)).collect::<Vec<_>>(), vec![(0, false), (36, false), (42, true)]);
        let bytes = encode(&Song {
            title: "t",
            artist: "",
            grid: &grid,
            tracks: vec![Track { name: "Guitar", tab: &tab, program: 27 }],
            sections: vec![(2.0, "Chorus".into())],
            chords: vec![(1.5, "C".into())],
        });
        assert_eq!(&bytes[1..25], b"FICHIER GUITAR PRO v5.00");
        let song = Song {
            title: "t",
            artist: "",
            grid: &grid,
            tracks: vec![Track { name: "Guitar", tab: &tab, program: 27 }],
            sections: vec![(2.0, "Chorus".into())],
            chords: vec![(1.5, "C".into())],
        };
        let mut s = to_score(&song);
        s.tracks[0].frets = 24; // the old writer always said 24
        assert_eq!(score::gp::write(&s), encode_old(&song));
    }
}
