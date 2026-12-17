//! Guitar Pro 3, 4 and 5 files: read into a `Score`, and a `Score` written as Guitar Pro 5
//! (version 5.00). The layouts were checked against PyGuitarPro's readers and writers
//! (`guitarpro/gp3.py`, `gp4.py`, `gp5.py`), and the reader against real files.
//!
//! Drum tracks are kept apart (`Score::drums`), their frets being percussion keys.
//! What the model has no place for is read past and left out: voices past the second,
//! trills, pick strokes, mix-table changes other than tempo, chord
//! diagrams (their names are kept as beat text) and page layout.

use crate::*;
use anyhow::{bail, ensure, Context, Result};

/// Things read past and left out, to tell the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    /// Beats of the third and fourth voices (GP6 and later), which the model has no place for.
    pub more_voice_beats: usize,
    pub grace_notes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Version {
    Gp3,
    Gp4,
    Gp500,
    Gp510,
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
    v: Version,
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        ensure!(self.p + n <= self.b.len(), "the file ends early (at byte {})", self.p);
        let s = &self.b[self.p..self.p + n];
        self.p += n;
        Ok(s)
    }
    fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }
    fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    fn i16(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn count(&mut self, max: i32, what: &str) -> Result<usize> {
        let n = self.i32()?;
        ensure!((0..=max).contains(&n), "bad {what} count {n} at byte {}", self.p - 4);
        Ok(n as usize)
    }
    /// `size` bytes holding a string of the length in the byte before them.
    fn byte_size_string(&mut self, size: usize) -> Result<String> {
        let len = self.u8()? as usize;
        let s = self.take(size)?;
        Ok(text(&s[..len.min(size)]))
    }
    fn int_byte_size_string(&mut self) -> Result<String> {
        let size = self.i32()? - 1;
        if size < 0 {
            // some writers put 0 for an empty string, with no length byte after it
            return Ok(String::new());
        }
        ensure!(size < 1 << 16, "bad string length at byte {}", self.p - 4);
        self.byte_size_string(size as usize)
    }
    fn int_size_string(&mut self) -> Result<String> {
        let n = self.count(1 << 20, "string")?;
        Ok(text(self.take(n)?))
    }
}

/// UTF-8 when it is, else Latin-1 (what Guitar Pro mostly wrote).
fn text(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.trim_end_matches('\0').to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

pub fn read(bytes: &[u8]) -> Result<(Score, Skipped)> {
    let mut r = R { b: bytes, p: 0, v: Version::Gp3 };
    let version = r.byte_size_string(30)?;
    r.v = match version.as_str() {
        "FICHIER GUITAR PRO v3.00" => Version::Gp3,
        "FICHIER GUITAR PRO v4.00" | "FICHIER GUITAR PRO v4.06" | "FICHIER GUITAR PRO L4.06" => Version::Gp4,
        "FICHIER GUITAR PRO v5.00" => Version::Gp500,
        "FICHIER GUITAR PRO v5.10" => Version::Gp510,
        v if v.starts_with("CLIPBOARD") => bail!("a Guitar Pro clipboard file, not a score"),
        v => bail!("not a Guitar Pro 3-5 file (it says {v:?})"),
    };
    let v = r.v;
    let skipped = Skipped::default();

    // song information
    let title = r.int_byte_size_string()?;
    let _subtitle = r.int_byte_size_string()?;
    let artist = r.int_byte_size_string()?;
    let n_info = if v >= Version::Gp500 { 6 } else { 5 }; // album, words, (music), copyright, tab, instructions
    for _ in 0..n_info {
        r.int_byte_size_string()?;
    }
    for _ in 0..r.count(1000, "notice line")? {
        r.int_byte_size_string()?;
    }
    let mut triplet_feel = false;
    if v < Version::Gp500 {
        triplet_feel = r.bool()?;
    }
    if v >= Version::Gp4 {
        // lyrics: track, then five lines
        r.i32()?;
        for _ in 0..5 {
            r.i32()?;
            r.int_size_string()?;
        }
    }
    if v == Version::Gp510 {
        // RSE master effect: volume, unknown, 11-band equalizer
        r.skip(4 + 4 + 11)?;
    }
    if v >= Version::Gp500 {
        // page setup: size, margins, proportion, header/footer flags, then ten texts
        r.skip(7 * 4 + 2)?;
        for _ in 0..10 {
            r.int_byte_size_string()?;
        }
        r.int_byte_size_string()?; // tempo name
    }
    let tempo = r.i32()?;
    if v == Version::Gp510 {
        r.bool()?; // tempo hidden
    }
    match v {
        Version::Gp3 => {
            r.i32()?;
        }
        Version::Gp4 => {
            r.i32()?;
            r.i8()?;
        }
        _ => {
            r.i8()?;
            r.i32()?;
        }
    }
    // MIDI channels: program, six controller bytes, two spare
    let mut programs = [0i32; 64];
    for p in programs.iter_mut() {
        *p = r.i32()?;
        r.skip(8)?;
    }
    if v >= Version::Gp500 {
        r.skip(19 * 2)?; // directions (coda, segno ...)
        r.i32()?; // master reverb
    }
    let n_bars = r.count(5000, "bar")?;
    let n_tracks = r.count(64, "track")?;
    ensure!(n_bars > 0, "the score has no bars");

    // bar headers
    let mut bars: Vec<MasterBar> = Vec::with_capacity(n_bars);
    for m in 0..n_bars {
        if v >= Version::Gp500 && m > 0 {
            r.skip(1)?;
        }
        let flags = r.u8()?;
        let prev = bars.last();
        let mut b = MasterBar::new(prev.map_or(4, |p| p.num), prev.map_or(4, |p| p.den));
        b.triplet_feel = triplet_feel;
        if flags & 0x01 != 0 {
            b.num = r.i8()?.max(1) as u8;
        }
        if flags & 0x02 != 0 {
            b.den = r.i8()?.max(1) as u8;
        }
        b.repeat_open = flags & 0x04 != 0;
        if flags & 0x08 != 0 {
            let raw = r.i8()?.max(0) as u8;
            // Guitar Pro 3-4 store the repeats, 5 the times played
            b.repeat_close = if v >= Version::Gp500 { raw.max(2) } else { raw.saturating_add(1).max(2) };
        }
        if v < Version::Gp500 && flags & 0x10 != 0 {
            // the ending's number: this bar is on that pass and on those earlier endings left out
            let n = r.u8()?.min(8);
            let mut taken = 0u8;
            for p in bars.iter().rev() {
                taken |= p.alternate;
                if p.repeat_open {
                    break;
                }
            }
            b.alternate = (((1u16 << n) - 1) as u8) & !taken;
        }
        if flags & 0x20 != 0 {
            let name = r.int_byte_size_string()?;
            r.skip(4)?; // colour
            b.section = Some(name.trim().to_string()).filter(|n| !n.is_empty());
        }
        if flags & 0x40 != 0 {
            r.skip(2)?; // key
        }
        if v >= Version::Gp500 {
            if flags & 0x10 != 0 {
                b.alternate = r.u8()?;
            }
            if flags & 0x03 != 0 {
                r.skip(4)?; // beam groups
            }
            if flags & 0x10 == 0 {
                r.skip(1)?;
            }
            b.triplet_feel = r.u8()? != 0;
        }
        bars.push(b);
    }

    // tracks
    struct TrackHead {
        drums: bool,
        track: Track,
    }
    let mut heads = Vec::with_capacity(n_tracks);
    for i in 0..n_tracks {
        if v >= Version::Gp500 && (i == 0 || v == Version::Gp500) {
            r.skip(1)?;
        }
        let flags = r.u8()?;
        let name = r.byte_size_string(40)?;
        let n_strings = r.count(7, "string")?;
        let mut strings = Vec::with_capacity(n_strings);
        for s in 0..7 {
            let p = r.i32()?;
            if s < n_strings {
                strings.push(p.clamp(0, 127) as u8);
            }
        }
        r.i32()?; // port
        let channel = r.i32()? - 1;
        r.i32()?; // effect channel
        let frets = r.i32()?.clamp(1, 36) as u8;
        let capo = r.i32()?.clamp(0, 24) as u8;
        r.skip(4)?; // colour
        if v >= Version::Gp500 {
            r.skip(2 + 1 + 1)?; // display flags, auto accentuation, bank
            r.skip(1 + 3 * 4 + 12)?; // humanize, clef transposes, unknown, spare
            r.skip(3 * 4)?; // RSE instrument
            if v == Version::Gp500 {
                r.skip(2 + 1)?;
            } else {
                r.skip(4)?;
                r.skip(4)?; // equalizer
                r.int_byte_size_string()?;
                r.int_byte_size_string()?;
            }
        }
        let program = programs.get(channel.max(0) as usize).copied().unwrap_or(0).clamp(0, 127) as u8;
        let drums = flags & 0x01 != 0 || channel == 9 || n_strings == 0;
        let instrument = if drums {
            Instrument::Drums
        } else if (32..40).contains(&program) || (n_strings <= 5 && strings.last().is_some_and(|&p| p < 36)) {
            Instrument::Bass
        } else {
            Instrument::Guitar
        };
        heads.push(TrackHead {
            drums,
            track: Track {
                name: name.trim().to_string(),
                instrument,
                stem: None,
                strings,
                frets,
                capo,
                program,
                bars: Vec::with_capacity(n_bars),
            },
        });
    }
    if v >= Version::Gp500 {
        r.skip(if v == Version::Gp500 { 2 } else { 1 })?;
    }

    // bars of every track
    let mut per_track: Vec<Vec<Bar>> = vec![Vec::with_capacity(n_bars); n_tracks];
    let n_voices = if v >= Version::Gp500 { 2 } else { 1 };
    for (m, bar) in bars.iter_mut().enumerate() {
        for (ti, head) in heads.iter().enumerate() {
            for voice in 0..n_voices {
                let n_beats = r.count(1024, "beat").with_context(|| format!("bar {}, track {}", m + 1, ti + 1))?;
                let mut beats = Vec::new();
                for _ in 0..n_beats {
                    let beat = read_beat(&mut r, &head.track, bar)
                        .with_context(|| format!("bar {}, track {}", m + 1, ti + 1))?;
                    beats.extend(beat);
                }
                if voice == 0 {
                    per_track[ti].push(Bar::new(beats));
                } else if beats.iter().any(|b| !b.is_rest()) {
                    // a second voice with something in it; one of rests alone is left out
                    per_track[ti][m].voice2 = beats;
                }
            }
            if v >= Version::Gp500 && r.p < r.b.len() {
                r.u8()?; // line break
            }
        }
    }

    let mut tracks = Vec::new();
    let mut drums = Vec::new();
    for (head, bars_of) in heads.into_iter().zip(per_track) {
        let mut track = head.track;
        track.bars = bars_of;
        if head.drums {
            // the fret is the percussion key; ties and tunings mean nothing here
            for n in track.bars.iter_mut().flat_map(|b| b.beats.iter_mut()).flat_map(|b| b.notes.iter_mut()) {
                n.tie = false;
            }
            drums.push(track);
            continue;
        }
        fill_ties(&mut track);
        tracks.push(track);
    }
    let score = Score { title, artist, tempo: tempo.clamp(20, 400) as f32, bars, tracks, drums, source: None };
    Ok((score, skipped))
}

/// Tied notes carry the fret of the note they continue.
pub(crate) fn fill_ties(track: &mut Track) {
    // each voice ties to its own notes before
    let mut last = [[0u8; 8]; 2];
    for bar in &mut track.bars {
        for (v, voice) in [&mut bar.beats, &mut bar.voice2].into_iter().enumerate() {
            for beat in voice {
                for n in &mut beat.notes {
                    let s = (n.string as usize).min(7);
                    if n.tie {
                        n.fret = last[v][s];
                    } else {
                        last[v][s] = n.fret;
                    }
                }
            }
        }
    }
}

fn tuplet(n: i32) -> Option<[u8; 2]> {
    match n {
        3 => Some([3, 2]),
        5..=7 => Some([n as u8, 4]),
        9..=13 => Some([n as u8, 8]),
        _ => None,
    }
}

/// One beat; `None` for an "empty" beat, which takes no time.
fn read_beat(r: &mut R, track: &Track, bar: &mut MasterBar) -> Result<Option<Beat>> {
    let v = r.v;
    let flags = r.u8()?;
    let mut empty = false;
    if flags & 0x40 != 0 {
        empty = r.u8()? == 0;
    }
    let value = r.i8()?;
    ensure!((-2..=4).contains(&value), "bad note value {value} at byte {}", r.p - 1);
    let mut dur = Duration::plain(1 << (value + 2));
    if flags & 0x01 != 0 {
        dur.dots = 1;
    }
    if flags & 0x20 != 0 {
        dur.tuplet = tuplet(r.i32()?);
    }
    let mut text: Option<String> = None;
    let mut chord = None;
    if flags & 0x02 != 0 {
        let (name, diagram) = read_chord(r, track.strings.len())?;
        if !name.trim().is_empty() {
            text = Some(name.trim().to_string());
            chord = diagram;
        }
    }
    if flags & 0x04 != 0 {
        let t = r.int_byte_size_string()?;
        if !t.trim().is_empty() {
            // the text takes the chord's place over the beat: the diagram no longer goes with it
            text = Some(t.trim().to_string());
            chord = None;
        }
    }
    // effects of the beat that belong to its notes in our model
    let mut vibrato = false;
    let mut harmonic = None;
    let mut stroke = None;
    let mut whammy = None;
    if flags & 0x08 != 0 {
        if v == Version::Gp3 {
            let f1 = r.u8()?;
            vibrato = f1 & 0x01 != 0 || f1 & 0x02 != 0;
            if f1 & 0x20 != 0 {
                // the whammy bar (0), only ever dipped and let back, or tap/slap/pop
                let kind = r.u8()?;
                let depth = r.i32()? as f32 / BEND_SEMITONE;
                if kind == 0 && depth.abs() > 0.01 {
                    whammy = Some(Bend {
                        points: vec![
                            BendPoint { at: 0.0, semitones: 0.0 },
                            BendPoint { at: 0.5, semitones: -depth.abs() },
                            BendPoint { at: 1.0, semitones: 0.0 },
                        ],
                    });
                }
            }
            if f1 & 0x40 != 0 {
                stroke = read_stroke(r)?;
            }
            if f1 & 0x04 != 0 {
                harmonic = Some(Harmonic::Natural);
            }
            if f1 & 0x08 != 0 {
                harmonic = Some(Harmonic::Artificial);
            }
        } else {
            let f1 = r.u8()?;
            let f2 = r.u8()?;
            vibrato = f1 & 0x02 != 0;
            if f1 & 0x20 != 0 {
                r.u8()?; // tap/slap/pop
            }
            if f2 & 0x04 != 0 {
                whammy = read_bend(r)?.filter(|b| b.points.iter().any(|p| p.semitones.abs() > 0.01));
            }
            if f1 & 0x40 != 0 {
                stroke = read_stroke(r)?;
            }
            if f2 & 0x02 != 0 {
                r.i8()?; // pick stroke
            }
        }
    }
    if flags & 0x10 != 0 {
        if let Some(t) = read_mix_table(r)? {
            if bar.tempo.is_none() {
                bar.tempo = Some(t as f32);
            }
        }
    }
    let strings = r.u8()?;
    let mut notes = Vec::new();
    for s in 1..=track.strings.len() as u8 {
        if strings & (1 << (7 - s)) != 0 {
            let mut n = read_note(r, s)?;
            n.vibrato |= vibrato;
            if harmonic.is_some() && n.harmonic.is_none() {
                n.harmonic = harmonic;
            }
            notes.push(n);
        }
    }
    if v >= Version::Gp500 {
        let f2 = r.i16()?;
        if f2 & 0x0800 != 0 {
            r.u8()?;
        }
    }
    if empty {
        return Ok(None);
    }
    if notes.is_empty() {
        whammy = None;
    }
    Ok(Some(Beat { dur, notes, text, stroke, whammy, chord }))
}

/// A strum: two speeds, one per direction, the one set saying which way (GP3-4 down first, GP5 up
/// first, as PyGuitarPro has it). 1 = a 128th … 6 = a quarter.
fn read_stroke(r: &mut R) -> Result<Option<Stroke>> {
    let (a, b) = (r.i8()?, r.i8()?);
    let (down, up) = if r.v >= Version::Gp500 { (b, a) } else { (a, b) };
    let value = |v: i8| 1u8 << (8 - v.clamp(1, 6));
    Ok(if up > 0 {
        Some(Stroke { up: true, value: value(up) })
    } else if down > 0 {
        Some(Stroke { up: false, value: value(down) })
    } else {
        None
    })
}

/// A chord diagram; only its name is kept.
/// A chord: its name and, when the file has one, its diagram (frets by string from string 1, -1
/// where not played; `strings` of them).
fn read_chord(r: &mut R, strings: usize) -> Result<(String, Option<Chord>)> {
    let mut frets = Vec::new();
    let new_format = r.bool()?;
    let name = if !new_format {
        let name = r.int_byte_size_string()?;
        let first = r.i32()?;
        if first != 0 {
            for _ in 0..6 {
                frets.push(r.i32()?);
            }
        }
        name
    } else if r.v == Version::Gp3 {
        // sharp, 3 spare, root, type, extension, bass, tonality (ints), add
        r.skip(1 + 3 + 5 * 4 + 1)?;
        let name = r.byte_size_string(22)?;
        // fifth, ninth, eleventh, first fret, then 6 frets
        r.skip(3 * 4 + 4)?;
        for _ in 0..6 {
            frets.push(r.i32()?);
        }
        // barre count, 2 frets, 2 starts, 2 ends, 7 omissions, 1 spare
        r.skip(4 + 6 * 4 + 7 + 1)?;
        name
    } else {
        // sharp, 3 spare, root, type, extension (bytes), bass, tonality (ints), add
        r.skip(1 + 3 + 3 + 2 * 4 + 1)?;
        let name = r.byte_size_string(22)?;
        // fifth, ninth, eleventh (bytes), first fret, then 7 frets
        r.skip(3 + 4)?;
        for _ in 0..7 {
            frets.push(r.i32()?);
        }
        // barre count, 5 frets, 5 starts, 5 ends, 7 omissions, 1 spare, 7 fingerings, shown
        r.skip(1 + 15 + 7 + 1 + 7 + 1)?;
        name
    };
    frets.resize(strings.max(frets.len()), -1);
    frets.truncate(strings);
    let frets: Vec<i8> = frets.iter().map(|&f| if (0..=36).contains(&f) { f as i8 } else { -1 }).collect();
    Ok((name, frets.iter().any(|&f| f >= 0).then_some(Chord { frets })))
}

/// A mix table change; returns its tempo, if it sets one.
fn read_mix_table(r: &mut R) -> Result<Option<i32>> {
    let v = r.v;
    let instrument = r.i8()?;
    let _ = instrument;
    if v >= Version::Gp500 {
        r.skip(3 * 4)?; // RSE instrument
        if v == Version::Gp500 {
            r.skip(2 + 1)?;
            r.skip(1)?;
        } else {
            r.skip(4)?;
        }
    }
    let mut values = [0i8; 6]; // volume, balance, chorus, reverb, phaser, tremolo
    for x in values.iter_mut() {
        *x = r.i8()?;
    }
    if v >= Version::Gp500 {
        r.int_byte_size_string()?; // tempo name
    }
    let tempo = r.i32()?;
    for x in values {
        if x >= 0 {
            r.i8()?; // duration
        }
    }
    if tempo >= 0 {
        r.i8()?;
        if v == Version::Gp510 {
            r.bool()?; // hidden
        }
    }
    if v >= Version::Gp4 {
        r.u8()?; // applies to all tracks
    }
    if v >= Version::Gp500 {
        r.i8()?; // wah
        if v == Version::Gp510 {
            r.int_byte_size_string()?;
            r.int_byte_size_string()?;
        }
    }
    Ok((tempo > 0).then_some(tempo))
}

/// A chord diagram in the GP4-5 layout: only its name, first fret and frets; no root, type,
/// barres or fingering (Guitar Pro works the name out again when edited).
fn write_chord(w: &mut W, c: &Chord, name: &str) {
    w.i8(1); // the newer layout
    w.u8(1); // sharps
    w.zeros(3);
    w.zeros(3); // root, type, extension
    w.i32(0); // bass
    w.i32(0); // tonality
    w.u8(0); // add
    w.byte_size_string(name, 22);
    w.zeros(3); // fifth, ninth, eleventh
    w.i32(c.first_fret() as i32);
    for k in 0..7 {
        w.i32(c.frets.get(k).map_or(-1, |&f| f as i32));
    }
    w.u8(0); // barres
    w.zeros(15);
    for _ in 0..7 {
        w.u8(1); // nothing left out
    }
    w.zeros(1);
    for _ in 0..7 {
        w.i8(-2); // fingering unknown
    }
    w.u8(1); // shown
}

/// A bend or whammy bar curve: its type, its deepest value and its points.
fn write_bend(w: &mut W, kind: i8, b: &Bend) {
    w.i8(kind);
    let deepest = b.points.iter().map(|p| p.semitones).fold(0.0f32, |m, s| if s.abs() > m.abs() { s } else { m });
    w.i32((deepest * BEND_SEMITONE).round() as i32);
    w.i32(b.points.len() as i32);
    for p in &b.points {
        w.i32((p.at * BEND_POSITION).round() as i32);
        w.i32((p.semitones * BEND_SEMITONE).round() as i32);
        w.u8(0);
    }
}

/// GP units per semitone in bends: 100 is a whole tone.
const BEND_SEMITONE: f32 = 50.0;
/// GP bend positions run from 0 to this.
const BEND_POSITION: f32 = 60.0;

fn read_bend(r: &mut R) -> Result<Option<Bend>> {
    r.i8()?; // type
    r.i32()?; // value
    let n = r.count(64, "bend point")?;
    let mut points = Vec::with_capacity(n);
    for _ in 0..n {
        let at = r.i32()? as f32 / BEND_POSITION;
        let semitones = r.i32()? as f32 / BEND_SEMITONE;
        r.bool()?; // vibrato
        points.push(BendPoint { at: at.clamp(0.0, 1.0), semitones });
    }
    Ok((!points.is_empty()).then_some(Bend { points }))
}

fn read_note(r: &mut R, string: u8) -> Result<Note> {
    let v = r.v;
    let flags = r.u8()?;
    let mut n = Note::new(string, 0);
    n.ghost = flags & 0x04 != 0;
    n.accent = flags & 0x40 != 0 || flags & 0x02 != 0;
    if flags & 0x20 != 0 {
        match r.u8()? {
            2 => n.tie = true,
            3 => n.dead = true,
            _ => {}
        }
    }
    if v < Version::Gp500 && flags & 0x01 != 0 {
        r.skip(2)?; // own duration and tuplet
    }
    if flags & 0x10 != 0 {
        n.velocity = dynamic_velocity(r.i8()?);
    }
    if flags & 0x20 != 0 {
        n.fret = r.i8()?.clamp(0, 99) as u8;
    }
    if flags & 0x80 != 0 {
        r.skip(2)?; // fingering
    }
    if v >= Version::Gp500 {
        if flags & 0x01 != 0 {
            r.skip(8)?; // duration percent
        }
        r.u8()?;
    }
    if flags & 0x08 != 0 {
        if v == Version::Gp3 {
            let f = r.u8()?;
            n.hammer = f & 0x02 != 0;
            n.let_ring = f & 0x08 != 0;
            if f & 0x01 != 0 {
                n.bend = read_bend(r)?;
            }
            if f & 0x10 != 0 {
                n.grace = Some(read_grace(r)?);
            }
            if f & 0x04 != 0 {
                n.slide = Some(Slide::Shift);
            }
        } else {
            let f1 = r.u8()?;
            let f2 = r.u8()?;
            n.hammer = f1 & 0x02 != 0;
            n.let_ring = f1 & 0x08 != 0;
            n.staccato = f2 & 0x01 != 0;
            n.palm_mute = f2 & 0x02 != 0;
            n.vibrato = f2 & 0x40 != 0;
            if f1 & 0x01 != 0 {
                n.bend = read_bend(r)?;
            }
            if f1 & 0x10 != 0 {
                n.grace = Some(read_grace(r)?);
            }
            if f2 & 0x04 != 0 {
                n.tremolo = match r.i8()? {
                    1 => Some(8),
                    2 => Some(16),
                    3 => Some(32),
                    _ => None,
                };
            }
            if f2 & 0x08 != 0 {
                let s = r.u8()?;
                n.slide = if v >= Version::Gp500 {
                    match s {
                        s if s & 0x01 != 0 => Some(Slide::Shift),
                        s if s & 0x02 != 0 => Some(Slide::Legato),
                        s if s & 0x04 != 0 => Some(Slide::OutDown),
                        s if s & 0x08 != 0 => Some(Slide::OutUp),
                        s if s & 0x10 != 0 => Some(Slide::InFromBelow),
                        s if s & 0x20 != 0 => Some(Slide::InFromAbove),
                        _ => None,
                    }
                } else {
                    match s as i8 {
                        -2 => Some(Slide::InFromAbove),
                        -1 => Some(Slide::InFromBelow),
                        1 => Some(Slide::Shift),
                        2 => Some(Slide::Legato),
                        3 => Some(Slide::OutDown),
                        4 => Some(Slide::OutUp),
                        _ => None,
                    }
                };
            }
            if f2 & 0x10 != 0 {
                let t = r.i8()?;
                n.harmonic = match (v >= Version::Gp500, t) {
                    (_, 1) => Some(Harmonic::Natural),
                    (true, 2) => {
                        r.skip(3)?;
                        Some(Harmonic::Artificial)
                    }
                    (true, 3) => {
                        r.u8()?;
                        Some(Harmonic::Tapped)
                    }
                    (false, 3) => Some(Harmonic::Tapped),
                    (_, 4) => Some(Harmonic::Pinch),
                    (_, 5) => Some(Harmonic::Semi),
                    (false, 15 | 17 | 22) => Some(Harmonic::Artificial),
                    _ => None,
                };
            }
            if f2 & 0x20 != 0 {
                r.skip(2)?; // trill
            }
        }
    }
    Ok(n)
}

/// A grace note: fret, dynamic, transition and length, then (GP5) flags.
fn read_grace(r: &mut R) -> Result<Grace> {
    let fret = r.i8()?;
    r.u8()?; // dynamic
    let into = r.i8()?;
    let length = r.u8()?;
    let flags = if r.v >= Version::Gp500 { r.u8()? } else { 0 };
    Ok(Grace {
        fret: fret.clamp(0, 36) as u8,
        dead: fret < 0 || flags & 0x01 != 0,
        on_beat: flags & 0x02 != 0,
        // 1 = a 64th, 2 = a 32nd, 3 = a 16th
        value: 1u8 << (7 - length.clamp(1, 3)),
        into: match into {
            1 => GraceInto::Slide,
            2 => GraceInto::Bend,
            3 => GraceInto::Hammer,
            _ => GraceInto::None,
        },
    })
}

// ---------------------------------------------------------------------------------------------
// Writing (Guitar Pro 5.00)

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
pub fn latin1(s: &str, max: usize) -> Vec<u8> {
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

/// MIDI channel (0-based) of track `i`, skipping the drum channel; its effect channel is the next one.
fn channel(i: usize) -> usize {
    // two channels a track (the second for effects), never the drum channel
    let c = 2 * i;
    if c + 1 >= 9 {
        c + 2
    } else {
        c
    }
}

/// The drum channel (10th, counted from 0).
const DRUM_CHANNEL: usize = 9;

/// A drum beat as GP5 keeps it: each note on its own "string" 1..=6 (at most six a beat), the
/// fret being the percussion key.
fn drum_beat_out(b: &Beat) -> Beat {
    let mut out = b.clone();
    out.notes.truncate(6);
    for (k, n) in out.notes.iter_mut().enumerate() {
        n.string = k as u8 + 1;
        n.tie = false;
    }
    out
}

/// GP's note value byte: -2 whole ... 4 sixty-fourth.
fn value_byte(value: u8) -> i8 {
    value.max(1).trailing_zeros() as i8 - 2
}

pub fn write(score: &Score) -> Vec<u8> {
    let mut w = W(Vec::with_capacity(1 << 16));
    w.byte_size_string("FICHIER GUITAR PRO v5.00", 30);

    // title, subtitle, artist, album, words, music, copyright, tab, instructions, notice lines
    for s in [score.title.as_str(), "", score.artist.as_str(), "", "", "", "", "Prisjam", ""] {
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
    w.i32(score.tempo.round() as i32);
    w.i8(0); // key
    w.i32(0); // octave

    // 64 MIDI channels: program, volume, balance, chorus, reverb, phaser, tremolo (in eighths), 2 spare
    for c in 0..64 {
        let track = score.tracks.iter().enumerate().find(|(i, _)| c == channel(*i) || c == channel(*i) + 1);
        let program = match track {
            Some((_, t)) => t.program as i32,
            None if c == DRUM_CHANNEL && !score.drums.is_empty() => 0,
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
    w.i32(score.bars.len() as i32);
    // the fretted tracks, then the drums
    let all: Vec<&Track> = score.tracks.iter().chain(&score.drums).collect();
    w.i32(all.len() as i32);

    // bar headers
    let mut previous: Option<&MasterBar> = None;
    for (m, b) in score.bars.iter().enumerate() {
        if m > 0 {
            w.zeros(1);
        }
        let mut flags = 0u8;
        if previous.is_none_or(|p| p.num != b.num) {
            flags |= 0x01;
        }
        if previous.is_none_or(|p| p.den != b.den) {
            flags |= 0x02;
        }
        if b.repeat_open {
            flags |= 0x04;
        }
        if b.repeat_close > 0 {
            flags |= 0x08;
        }
        if b.alternate != 0 {
            flags |= 0x10;
        }
        let marker = b.section.as_ref().map(|name| {
            if latin1(name, 255).is_empty() {
                format!("Section {}", 1 + score.bars[..m].iter().filter(|x| x.section.is_some()).count())
            } else {
                name.clone()
            }
        });
        if marker.is_some() {
            flags |= 0x20;
        }
        if m == 0 {
            flags |= 0x40;
        }
        w.u8(flags);
        if flags & 0x01 != 0 {
            w.i8(b.num as i8);
        }
        if flags & 0x02 != 0 {
            w.i8(b.den as i8);
        }
        if flags & 0x08 != 0 {
            w.i8(b.repeat_close as i8);
        }
        if let Some(name) = &marker {
            w.int_byte_size_string(name);
            w.0.extend([200, 40, 40, 0]);
        }
        if flags & 0x40 != 0 {
            w.i8(0);
            w.i8(0);
        }
        if flags & 0x10 != 0 {
            w.u8(b.alternate);
        }
        if flags & 0x03 != 0 {
            for _ in 0..4 {
                w.u8(2);
            }
        }
        if flags & 0x10 == 0 {
            w.zeros(1);
        }
        w.u8(b.triplet_feel as u8);
        previous = Some(b);
    }

    for (i, t) in all.iter().enumerate() {
        let drums = t.instrument == Instrument::Drums;
        w.zeros(1);
        w.u8(if drums { 0x09 } else { 0x08 }); // visible, drum track
        w.byte_size_string(&t.name, 40);
        if drums {
            // six "strings" tuned to nothing; the frets are the percussion keys
            w.i32(6);
            for _ in 0..7 {
                w.i32(0);
            }
        } else {
            w.i32(t.strings.len() as i32);
            for s in 0..7 {
                w.i32(t.strings.get(s).copied().unwrap_or(0) as i32);
            }
        }
        w.i32(1); // port
        let ch = if drums { DRUM_CHANNEL } else { channel(i) };
        w.i32(ch as i32 + 1);
        w.i32(if drums { ch } else { ch + 1 } as i32 + 1);
        w.i32(if drums { 99 } else { t.frets as i32 });
        w.i32(t.capo as i32);
        let color = match t.instrument {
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
        let transpose = if !drums && t.strings.last().is_some_and(|&p| p < 35) { 12 } else { 0 };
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

    for (m, bar) in score.bars.iter().enumerate() {
        for (ti, t) in all.iter().enumerate() {
            let drums = t.instrument == Instrument::Drums;
            let empty = Bar::default();
            let beats = &t.bars.get(m).unwrap_or(&empty).beats;
            if beats.is_empty() {
                // a whole-bar rest
                w.i32(1);
                write_beat(&mut w, &Beat::rest(Duration::plain(1)), if ti == 0 { bar.tempo } else { None });
            } else {
                w.i32(beats.len() as i32);
                for (bi, b) in beats.iter().enumerate() {
                    let tempo = if ti == 0 && bi == 0 { bar.tempo } else { None };
                    if drums {
                        write_beat(&mut w, &drum_beat_out(b), tempo);
                    } else {
                        write_beat(&mut w, b, tempo);
                    }
                }
            }
            let voice2 = &t.bars.get(m).unwrap_or(&empty).voice2;
            if voice2.is_empty() {
                // no second voice: one empty beat
                w.i32(1);
                w.u8(0x40);
                w.u8(0x00);
                w.i8(0);
                w.u8(0);
                w.i16(0);
            } else {
                w.i32(voice2.len() as i32);
                for b in voice2 {
                    if drums {
                        write_beat(&mut w, &drum_beat_out(b), None);
                    } else {
                        write_beat(&mut w, b, None);
                    }
                }
            }
            w.u8(0); // line break
        }
    }
    w.0
}

fn write_beat(w: &mut W, b: &Beat, tempo: Option<f32>) {
    let text = b.text.as_deref().filter(|t| !latin1(t, 255).is_empty());
    // a named chord with its diagram goes as a chord, the name in it; other text as text
    let chord = b.chord.as_ref().zip(text);
    let text = text.filter(|_| chord.is_none());
    let mut flags = 0u8;
    if b.dur.dots > 0 {
        flags |= 0x01;
    }
    if chord.is_some() {
        flags |= 0x02;
    }
    if text.is_some() {
        flags |= 0x04;
    }
    let stroke = b.stroke.filter(|_| !b.notes.is_empty());
    let whammy = b.whammy.as_ref().filter(|_| !b.notes.is_empty());
    if stroke.is_some() || whammy.is_some() {
        flags |= 0x08;
    }
    if tempo.is_some() {
        flags |= 0x10;
    }
    if b.dur.tuplet.is_some() {
        flags |= 0x20;
    }
    if b.notes.is_empty() {
        flags |= 0x40;
    }
    w.u8(flags);
    if b.notes.is_empty() {
        w.u8(0x02); // rest
    }
    w.i8(value_byte(b.dur.value));
    if let Some([n, _]) = b.dur.tuplet {
        w.i32(n as i32);
    }
    if let Some((c, name)) = chord {
        write_chord(w, c, name);
    }
    if let Some(text) = text {
        w.int_byte_size_string(text);
    }
    if stroke.is_some() || whammy.is_some() {
        // beat effects: the strum and the whammy bar
        w.u8(if stroke.is_some() { 0x40 } else { 0 });
        w.u8(if whammy.is_some() { 0x04 } else { 0 });
        if let Some(wb) = whammy {
            // a dip when it comes back, a dive when it stays down
            let back = wb.points.last().is_some_and(|p| p.semitones.abs() < 0.01);
            write_bend(w, if back { 6 } else { 7 }, wb);
        }
        if let Some(st) = stroke {
            // its speed in the byte of its direction (up first in GP5)
            let speed = 8 - st.value.clamp(4, 128).ilog2() as i8;
            let (up, down) = if st.up { (speed, 0) } else { (0, speed) };
            w.i8(up);
            w.i8(down);
        }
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
        w.i32(bpm.round() as i32);
        w.i8(0); // at once
        w.u8(0); // applies to this track's channel settings: none
        w.i8(-1); // wah: none
    }
    w.u8(b.notes.iter().fold(0, |m, n| m | 1 << (7 - n.string.clamp(1, 7))));
    let mut notes: Vec<&Note> = b.notes.iter().collect();
    notes.sort_by_key(|n| n.string);
    for n in notes {
        write_note(w, n);
    }
    w.i16(0);
}

fn write_note(w: &mut W, n: &Note) {
    let (f1, f2) = note_effect_flags(n);
    let mut flags = 0x20u8;
    if n.ghost {
        flags |= 0x04;
    }
    if n.accent {
        flags |= 0x40;
    }
    if f1 | f2 != 0 {
        flags |= 0x08;
    }
    if n.velocity.is_some() {
        flags |= 0x10;
    }
    w.u8(flags);
    w.u8(if n.tie {
        2
    } else if n.dead {
        3
    } else {
        1
    });
    if let Some(v) = n.velocity {
        w.i8(velocity_dynamic(v));
    }
    w.i8(if n.tie { 0 } else { n.fret as i8 });
    w.u8(0);
    if flags & 0x08 == 0 {
        return;
    }
    w.u8(f1);
    w.u8(f2);
    if let Some(b) = &n.bend {
        write_bend(w, 1, b); // a bend
    }
    if let Some(g) = n.grace {
        w.u8(if g.dead { 0 } else { g.fret });
        w.u8(velocity_dynamic(n.velocity.unwrap_or(FORTE)) as u8);
        w.u8(match g.into {
            GraceInto::None => 0,
            GraceInto::Slide => 1,
            GraceInto::Bend => 2,
            GraceInto::Hammer => 3,
        });
        w.u8(7 - g.value.max(1).ilog2() as u8);
        w.u8(g.dead as u8 | (g.on_beat as u8) << 1);
    }
    if let Some(t) = n.tremolo {
        w.i8(match t {
            8 => 1,
            32 => 3,
            _ => 2,
        });
    }
    if let Some(s) = n.slide {
        w.u8(match s {
            Slide::Shift => 0x01,
            Slide::Legato => 0x02,
            Slide::OutDown => 0x04,
            Slide::OutUp => 0x08,
            Slide::InFromBelow => 0x10,
            Slide::InFromAbove => 0x20,
        });
    }
    if let Some(h) = n.harmonic {
        match h {
            Harmonic::Natural => w.i8(1),
            Harmonic::Artificial => {
                w.i8(2);
                w.u8(n.fret % 12);
                w.i8(0);
                w.u8(1); // an octave up
            }
            Harmonic::Tapped => {
                w.i8(3);
                w.u8(n.fret.saturating_add(12));
            }
            Harmonic::Pinch => w.i8(4),
            Harmonic::Semi => w.i8(5),
        }
    }
}

fn note_effect_flags(n: &Note) -> (u8, u8) {
    let mut f1 = 0u8;
    let mut f2 = 0u8;
    if n.bend.is_some() {
        f1 |= 0x01;
    }
    if n.hammer {
        f1 |= 0x02;
    }
    if n.let_ring {
        f1 |= 0x08;
    }
    if n.grace.is_some() {
        f1 |= 0x10;
    }
    if n.tremolo.is_some() {
        f2 |= 0x04;
    }
    if n.staccato {
        f2 |= 0x01;
    }
    if n.palm_mute {
        f2 |= 0x02;
    }
    if n.slide.is_some() {
        f2 |= 0x08;
    }
    if n.harmonic.is_some() {
        f2 |= 0x10;
    }
    if n.vibrato {
        f2 |= 0x40;
    }
    (f1, f2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Score {
        let mut bars = vec![MasterBar::new(4, 4), MasterBar::new(4, 4), MasterBar::new(3, 4), MasterBar::new(3, 4)];
        bars[0].section = Some("Intro".into());
        bars[1].repeat_open = true;
        bars[1].tempo = Some(140.0);
        bars[2].repeat_close = 3;
        bars[2].alternate = 1;
        bars[3].alternate = 2;
        bars[3].triplet_feel = true;
        let q = Duration::plain(4);
        let mut n = Note::new(3, 5);
        n.bend = Some(Bend::up(2.0));
        n.vibrato = true;
        let mut pm = Note::new(6, 0);
        pm.palm_mute = true;
        let mut sl = Note::new(2, 7);
        sl.slide = Some(Slide::Legato);
        sl.hammer = true;
        let mut h = Note::new(1, 12);
        h.harmonic = Some(Harmonic::Natural);
        h.let_ring = true;
        let mut tie = Note::new(3, 5);
        tie.tie = true;
        let mut dead = Note::new(4, 0);
        dead.dead = true;
        dead.ghost = true;
        dead.velocity = Some(47); // p
        let g = |beats: Vec<Beat>| Bar::new(beats);
        let guitar = Track {
            name: "Guitar".into(),
            instrument: Instrument::Guitar,
            stem: None,
            strings: vec![64, 59, 55, 50, 45, 40],
            frets: 22,
            capo: 2,
            program: 29,
            bars: vec![
                g(vec![
                    Beat {
                        dur: q,
                        notes: vec![n.clone(), pm],
                        text: Some("Em".into()),
                        stroke: None,
                        whammy: None,
                        chord: Some(Chord { frets: vec![0, 0, 0, 2, 2, 0] }),
                    },
                    Beat {
                        dur: q,
                        notes: vec![tie],
                        text: None,
                        stroke: None,
                        whammy: Some(Bend {
                            points: vec![BendPoint { at: 0.0, semitones: 0.0 }, BendPoint { at: 1.0, semitones: -2.5 }],
                        }),
                        chord: None,
                    },
                    Beat::rest(Duration::dotted(4)),
                    Beat {
                        dur: Duration::plain(8),
                        notes: vec![sl, dead],
                        text: None,
                        stroke: None,
                        whammy: None,
                        chord: None,
                    },
                ]),
                g(vec![
                    Beat {
                        dur: Duration::triplet(8),
                        notes: vec![h.clone()],
                        text: None,
                        stroke: None,
                        whammy: None,
                        chord: None,
                    },
                    Beat {
                        dur: Duration::triplet(8),
                        notes: vec![Note {
                            grace: Some(Grace { into: GraceInto::Hammer, value: 16, ..Grace::new(1) }),
                            ..Note::new(1, 3)
                        }],
                        text: None,
                        stroke: Some(Stroke { up: true, value: 32 }),
                        whammy: Some(Bend {
                            points: vec![
                                BendPoint { at: 0.0, semitones: 0.0 },
                                BendPoint { at: 0.5, semitones: -1.0 },
                                BendPoint { at: 1.0, semitones: 0.0 },
                            ],
                        }),
                        chord: None,
                    },
                    Beat {
                        dur: Duration::triplet(8),
                        notes: vec![Note {
                            tremolo: Some(32),
                            grace: Some(Grace { dead: true, on_beat: true, ..Grace::new(0) }),
                            ..Note::new(1, 5)
                        }],
                        text: None,
                        stroke: Some(Stroke::down()),
                        whammy: None,
                        chord: None,
                    },
                    Beat::rest(Duration::dotted(2)),
                ]),
                // a second voice under the rest: the bass, a quarter then a half
                Bar {
                    voice2: vec![
                        Beat {
                            dur: q,
                            notes: vec![Note::new(6, 0)],
                            text: None,
                            stroke: None,
                            whammy: None,
                            chord: None,
                        },
                        Beat {
                            dur: Duration::plain(2),
                            notes: vec![Note::new(5, 2)],
                            text: None,
                            stroke: None,
                            whammy: None,
                            chord: None,
                        },
                    ],
                    ..g(vec![Beat::rest(Duration::dotted(2))])
                },
                g(vec![]),
            ],
        };
        let bass = Track {
            name: "Bass".into(),
            instrument: Instrument::Bass,
            stem: None,
            strings: vec![43, 38, 33, 28],
            frets: 24,
            capo: 0,
            program: 33,
            bars: vec![
                g(vec![Beat {
                    dur: Duration::plain(1),
                    notes: vec![Note { velocity: Some(127), ..Note::new(4, 0) }],
                    text: None,
                    stroke: None,
                    whammy: None,
                    chord: None,
                }]),
                g(vec![Beat::rest(Duration::plain(1))]),
                g(vec![Beat::rest(Duration::dotted(2))]),
                g(vec![Beat::rest(Duration::dotted(2))]),
            ],
        };
        Score {
            title: "Test".into(),
            artist: "Someone".into(),
            tempo: 120.0,
            bars,
            tracks: vec![guitar, bass],
            drums: Vec::new(),
            source: None,
        }
    }

    #[test]
    fn round_trip() {
        let s = sample();
        let bytes = write(&s);
        let (back, skipped) = read(&bytes).unwrap();
        assert_eq!(skipped, Skipped::default());
        let mut want = s.clone();
        // an empty bar is written as a whole rest
        want.tracks[0].bars[3] = Bar::new(vec![Beat::rest(Duration::plain(1))]);
        assert_eq!(back.bars, want.bars);
        assert_eq!(back.tracks[1], want.tracks[1]);
        for (m, (a, b)) in back.tracks[0].bars.iter().zip(&want.tracks[0].bars).enumerate() {
            assert_eq!(a, b, "bar {}", m + 1);
        }
        assert_eq!(back, want);
    }

    #[test]
    fn drums_are_written_and_read_back() {
        let mut s = sample();
        let hit = |keys: &[u8]| Beat {
            dur: Duration::plain(4),
            // the reader's strings say nothing for drums; the writer renumbers them
            notes: keys.iter().map(|&k| Note::new(7, k)).collect(),
            text: None,
            stroke: None,
            whammy: None,
            chord: None,
        };
        let mut groove = Bar::new(vec![hit(&[36, 42]), hit(&[38, 42]), hit(&[36, 42, 49]), hit(&[38, 46])]);
        // the feet in the second voice: the kick on 1 and 3
        groove.voice2 = vec![hit(&[36]), Beat::rest(Duration::plain(4)), hit(&[36]), Beat::rest(Duration::plain(4))];
        s.drums.push(Track {
            name: "Drums".into(),
            instrument: Instrument::Drums,
            stem: None,
            strings: vec![],
            frets: 0,
            capo: 0,
            program: 0,
            bars: vec![groove.clone(), groove.clone(), Bar::default(), Bar::default()],
        });
        let (back, _) = read(&write(&s)).unwrap();
        assert_eq!(back.tracks, read(&write(&sample())).unwrap().0.tracks, "the fretted tracks don't change");
        assert_eq!(back.drums.len(), 1);
        let d = &back.drums[0];
        assert_eq!(d.name, "Drums");
        let keys =
            |b: &Bar| b.beats.iter().map(|x| x.notes.iter().map(|n| n.fret).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(keys(&d.bars[0]), keys(&groove));
        assert_eq!(keys(&d.bars[1]), keys(&groove));
        let feet =
            |b: &Bar| b.voice2.iter().map(|x| x.notes.iter().map(|n| n.fret).collect::<Vec<_>>()).collect::<Vec<_>>();
        assert_eq!(feet(&d.bars[0]), vec![vec![36], vec![], vec![36], vec![]]);
        assert!(d.bars[2].voice2.is_empty());
        assert!(d.bars[2].beats.iter().all(|b| b.notes.is_empty()));
    }
}
