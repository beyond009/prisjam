//! Guitar Pro 5 files (version 5.00) from `tab::Tab`s: one track per tab, bars and time signatures
//! from the beat grid, tempo from its median beat. The layout follows PyGuitarPro's GP5 writer
//! (`guitarpro/gp5.py`), which the tests in tools/ci/check_gp5.py read the result back with.

use crate::tab::{Event, Fretted, Grid, Instrument, Tab, TICKS_PER_BEAT};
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
    dur: Dur,
    notes: Vec<Fretted>,
    tie: bool,
}

fn bar_beats(tab: &Tab, grid: &Grid, bar: usize) -> Vec<Beat> {
    let beats = grid.bar(bar);
    let (t0, t1) = (beats.start as u64 * TICKS_PER_BEAT, beats.end as u64 * TICKS_PER_BEAT);
    let mut out = Vec::new();
    let rest = |out: &mut Vec<Beat>, a: u64, b: u64| {
        out.extend(split(a, b, t0, &tab.subs).into_iter().map(|dur| Beat { dur, notes: Vec::new(), tie: false }))
    };
    let mut t = t0;
    let first = tab.events.partition_point(|e: &Event| e.tick + e.len <= t0);
    for e in tab.events[first..].iter().take_while(|e| e.tick < t1) {
        let (a, b) = (e.tick.max(t0), (e.tick + e.len).min(t1));
        if a > t {
            rest(&mut out, t, a);
        }
        for (i, dur) in split(a, b, t0, &tab.subs).into_iter().enumerate() {
            out.push(Beat { dur, notes: e.notes.clone(), tie: i > 0 || e.tick < t0 });
        }
        t = b;
    }
    if t < t1 {
        rest(&mut out, t, t1);
    }
    out
}

struct W(Vec<u8>);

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

/// Text as Guitar Pro 5 stores it (one byte per character). Anything outside Latin-1, such as a
/// Chinese title, would come out garbled, so it is left out.
fn latin1(s: &str, max: usize) -> Vec<u8> {
    if s.chars().any(|c| c as u32 > 0xff) {
        return Vec::new();
    }
    s.chars().take(max).map(|c| c as u8).collect()
}

/// MIDI channel (0-based) of track `i`, skipping the drum channel; its effect channel is the next one.
fn channel(i: usize) -> usize {
    let c = 2 * i;
    if c >= 9 {
        c + 2
    } else {
        c
    }
}

pub fn encode(song: &Song) -> Vec<u8> {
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
    w.int_byte_size_string("Moderate");
    w.i32(grid.bpm().round().clamp(30.0, 300.0) as i32);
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

    // bar headers: time signature when it changes (always with beam groups), key on the first
    let mut previous = 0;
    for m in 0..grid.bars.len() {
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
        w.u8(flags);
        if flags & 0x01 != 0 {
            w.i8(beats as i8);
        }
        if flags & 0x02 != 0 {
            w.i8(4);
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

    for m in 0..grid.bars.len() {
        for t in &song.tracks {
            let beats = bar_beats(t.tab, grid, m);
            w.i32(beats.len() as i32);
            for b in &beats {
                let mut flags = 0u8;
                if b.dur.dotted {
                    flags |= 0x01;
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
        let one = bar_beats(&tab, &grid, 0);
        assert_eq!(one.len(), 2); // dotted half rest, quarter
        assert!(one[0].notes.is_empty() && one[0].dur == dur(-1, true, false));
        assert!(!one[1].tie && one[1].dur == Q);
        let two = bar_beats(&tab, &grid, 1);
        assert!(two[0].tie && two[0].dur == Q);
        assert!(two[1].notes.is_empty());
        let bytes = encode(&Song {
            title: "t",
            artist: "",
            grid: &grid,
            tracks: vec![Track { name: "Guitar", tab: &tab, program: 27 }],
        });
        assert_eq!(&bytes[1..25], b"FICHIER GUITAR PRO v5.00");
    }
}
