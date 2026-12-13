//! Changes to a score, as commands the UI sends, with undo and redo.
//!
//! Bars keep their length: making a beat longer takes the time from the beats after it, making it
//! shorter leaves a rest, and a note put between two beats splits the beat it falls in. So a score
//! tied to a recording stays in step with it whatever is changed.

use crate::*;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// Where an edit points: a beat of a track's bar, and a string of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub track: usize,
    pub bar: usize,
    pub beat: usize,
    pub string: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    Tie,
    Dead,
    Ghost,
    Accent,
    PalmMute,
    LetRing,
    Staccato,
    Vibrato,
    Hammer,
    /// Cycles none, shift, legato.
    Slide,
    /// Cycles none, half step, whole step, step and a half.
    Bend,
    Harmonic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Edit {
    /// Sets the fret on a string of a beat, replacing what was on that string.
    SetFret {
        at: Cursor,
        fret: u8,
    },
    /// Puts a note at a tick of a bar: on the beat starting there, or on a new beat split off the
    /// one the tick falls in. `at.beat` is ignored.
    Put {
        at: Cursor,
        tick: u32,
        fret: u8,
    },
    /// Takes the note off a string; a beat left with no notes is a rest.
    Remove {
        at: Cursor,
    },
    /// Takes all notes off a beat.
    Clear {
        at: Cursor,
    },
    /// A new note value for a beat; the bar keeps its length.
    SetDuration {
        at: Cursor,
        dur: Duration,
    },
    /// Splits a beat into two of half its length; the second is a rest.
    Split {
        at: Cursor,
    },
    /// Moves a note to the string above (-1) or below (+1), at the same pitch.
    MoveString {
        at: Cursor,
        by: i8,
    },
    Toggle {
        at: Cursor,
        effect: Effect,
    },
    /// The text over a beat (a chord name); empty removes it.
    SetText {
        at: Cursor,
        text: String,
    },
    /// Open-string pitches of a track, highest first, and its capo. Frets are kept.
    SetTuning {
        track: usize,
        strings: Vec<u8>,
        capo: u8,
    },
}

impl Edit {
    pub fn cursor(&self) -> Option<Cursor> {
        match self {
            Edit::SetFret { at, .. }
            | Edit::Put { at, .. }
            | Edit::Remove { at }
            | Edit::Clear { at }
            | Edit::SetDuration { at, .. }
            | Edit::Split { at }
            | Edit::MoveString { at, .. }
            | Edit::Toggle { at, .. }
            | Edit::SetText { at, .. } => Some(*at),
            Edit::SetTuning { .. } => None,
        }
    }
}

/// Note values a length is written with, longest first: plain, dotted and triplet values down to
/// sixty-fourths.
fn values() -> Vec<Duration> {
    let mut v = Vec::new();
    for value in [1u8, 2, 4, 8, 16, 32, 64] {
        v.push(Duration::dotted(value));
        v.push(Duration::plain(value));
        v.push(Duration::triplet(value));
    }
    v.sort_by_key(|d| std::cmp::Reverse(d.ticks()));
    v
}

/// A length in ticks as note values, longest first.
pub fn fill(mut ticks: u32) -> Vec<Duration> {
    let values = values();
    let mut out = Vec::new();
    while ticks > 0 {
        match values.iter().find(|d| d.ticks() <= ticks) {
            Some(d) => {
                out.push(*d);
                ticks -= d.ticks();
            }
            // shorter than a sixty-fourth triplet: dropped
            None => break,
        }
    }
    out
}

/// Beats of `ticks` length: the first with `notes`, the rest holding them on (tied), or rests.
fn beats_of(ticks: u32, notes: &[Note], text: Option<String>) -> Vec<Beat> {
    fill(ticks)
        .into_iter()
        .enumerate()
        .map(|(i, dur)| Beat {
            dur,
            notes: if i == 0 {
                notes.to_vec()
            } else {
                notes.iter().map(|n| Note { tie: true, ..Note::new(n.string, n.fret) }).collect()
            },
            text: if i == 0 { text.clone() } else { None },
        })
        .collect()
}

fn track_mut<'a>(score: &'a mut Score, at: &Cursor) -> Result<&'a mut Track> {
    score.tracks.get_mut(at.track).with_context(|| format!("no track {}", at.track))
}

fn check_string(track: &Track, string: u8) -> Result<()> {
    ensure!(string >= 1 && string as usize <= track.strings.len(), "no string {string}");
    Ok(())
}

fn beat_mut<'a>(score: &'a mut Score, at: &Cursor) -> Result<&'a mut Beat> {
    let t = track_mut(score, at)?;
    check_string(t, at.string)?;
    t.bars
        .get_mut(at.bar)
        .with_context(|| format!("no bar {}", at.bar))?
        .beats
        .get_mut(at.beat)
        .with_context(|| format!("no beat {} in bar {}", at.beat, at.bar))
}

/// Applies an edit; returns where the cursor goes after it.
pub fn apply(score: &mut Score, edit: &Edit) -> Result<Option<Cursor>> {
    let mut at = edit.cursor();
    match edit {
        Edit::SetFret { at, fret } => {
            let frets = track_mut(score, at)?.frets;
            ensure!(*fret <= frets, "fret {fret} is past the neck");
            let beat = beat_mut(score, at)?;
            set_note(beat, Note::new(at.string, *fret));
        }
        Edit::Put { at: c, tick, fret } => {
            let bar_ticks = score.bars.get(c.bar).context("no such bar")?.ticks();
            ensure!(*tick < bar_ticks, "tick {tick} is past the bar");
            let t = track_mut(score, c)?;
            check_string(t, c.string)?;
            ensure!(*fret <= t.frets, "fret {fret} is past the neck");
            let bar = t.bars.get_mut(c.bar).context("no such bar")?;
            let beat = split_at(bar, *tick, bar_ticks);
            set_note(&mut bar.beats[beat], Note::new(c.string, *fret));
            at = Some(Cursor { beat, ..*c });
        }
        Edit::Remove { at } => {
            let beat = beat_mut(score, at)?;
            beat.notes.retain(|n| n.string != at.string);
        }
        Edit::Clear { at } => {
            beat_mut(score, at)?.notes.clear();
        }
        Edit::SetDuration { at, dur } => {
            let bar_ticks = score.bars.get(at.bar).context("no such bar")?.ticks();
            beat_mut(score, at)?;
            let bar = &mut track_mut(score, at)?.bars[at.bar];
            set_duration(bar, at.beat, *dur, bar_ticks);
        }
        Edit::Split { at } => {
            let beat = beat_mut(score, at)?;
            let half = beat.dur.ticks() / 2;
            let parts = fill(half);
            ensure!(parts.len() == 1 && half > 0, "this beat can't be split in two equal note values");
            beat.dur = parts[0];
            let rest = Beat::rest(parts[0]);
            track_mut(score, at)?.bars[at.bar].beats.insert(at.beat + 1, rest);
        }
        Edit::MoveString { at: c, by } => {
            let t = track_mut(score, c)?;
            check_string(t, c.string)?;
            let to = c.string as i32 + *by as i32;
            ensure!(to >= 1 && to as usize <= t.strings.len(), "no string there");
            let to = to as u8;
            let (from_open, to_open) = (t.strings[c.string as usize - 1] as i32, t.strings[to as usize - 1] as i32);
            let frets = t.frets as i32;
            let beat = t.bars.get_mut(c.bar).and_then(|b| b.beats.get_mut(c.beat)).context("no such beat")?;
            ensure!(beat.notes.iter().all(|n| n.string != to), "that string is already played on this beat");
            let note = beat.notes.iter_mut().find(|n| n.string == c.string).context("no note on that string")?;
            let fret = note.fret as i32 + from_open - to_open;
            ensure!((0..=frets).contains(&fret), "that pitch can't be played on that string");
            note.string = to;
            note.fret = fret as u8;
            beat.notes.sort_by_key(|n| n.string);
            at = Some(Cursor { string: to, ..*c });
        }
        Edit::Toggle { at, effect } => {
            let beat = beat_mut(score, at)?;
            let n = beat.notes.iter_mut().find(|n| n.string == at.string).context("no note on that string")?;
            match effect {
                Effect::Tie => n.tie = !n.tie,
                Effect::Dead => n.dead = !n.dead,
                Effect::Ghost => n.ghost = !n.ghost,
                Effect::Accent => n.accent = !n.accent,
                Effect::PalmMute => n.palm_mute = !n.palm_mute,
                Effect::LetRing => n.let_ring = !n.let_ring,
                Effect::Staccato => n.staccato = !n.staccato,
                Effect::Vibrato => n.vibrato = !n.vibrato,
                Effect::Hammer => n.hammer = !n.hammer,
                Effect::Slide => {
                    n.slide = match n.slide {
                        None => Some(Slide::Shift),
                        Some(Slide::Shift) => Some(Slide::Legato),
                        _ => None,
                    }
                }
                Effect::Bend => {
                    let next = match n.bend.as_ref().map(|b| b.peak().round() as i32) {
                        None => Some(1.0),
                        Some(1) => Some(2.0),
                        Some(2) => Some(3.0),
                        _ => None,
                    };
                    n.bend = next.map(Bend::up);
                }
                Effect::Harmonic => n.harmonic = if n.harmonic.is_some() { None } else { Some(Harmonic::Natural) },
            }
        }
        Edit::SetText { at, text } => {
            let beat = beat_mut(score, at)?;
            let text = text.trim();
            beat.text = (!text.is_empty()).then(|| text.to_string());
        }
        Edit::SetTuning { track, strings, capo } => {
            let t = score.tracks.get_mut(*track).context("no such track")?;
            ensure!(strings.len() == t.strings.len(), "the number of strings can't change");
            ensure!(*capo <= 12, "capo past the 12th fret");
            t.strings = strings.clone();
            t.capo = *capo;
        }
    }
    Ok(at)
}

/// Puts `note` on its string of the beat, replacing what was there.
fn set_note(beat: &mut Beat, note: Note) {
    beat.notes.retain(|n| n.string != note.string);
    beat.notes.push(note);
    beat.notes.sort_by_key(|n| n.string);
}

/// Makes a beat start at `tick` (splitting the one it falls in) and returns its index.
fn split_at(bar: &mut Bar, tick: u32, bar_ticks: u32) -> usize {
    let mut start = 0;
    for i in 0..bar.beats.len() {
        let len = bar.beats[i].dur.ticks();
        if start == tick {
            return i;
        }
        if tick < start + len {
            let old = bar.beats.remove(i);
            let mut head = beats_of(tick - start, &old.notes, old.text.clone());
            // the rest of the old beat: its notes keep ringing, the new note goes on top
            let ringing: Vec<Note> =
                old.notes.iter().map(|n| Note { tie: true, ..Note::new(n.string, n.fret) }).collect();
            let tail = beats_of(start + len - tick, &ringing, None);
            let at = i + head.len();
            head.extend(tail);
            bar.beats.splice(i..i, head);
            return at;
        }
        start += len;
    }
    // past the written beats (an unfinished bar): rests up to the tick, then a beat to its end
    if tick > start {
        let rests = beats_of(tick - start, &[], None);
        bar.beats.extend(rests);
    }
    let at = bar.beats.len();
    bar.beats.extend(beats_of(bar_ticks - tick, &[], None));
    at
}

/// Gives beat `i` the value `dur`, taking time from (or giving it to) the beats after it so the
/// bar keeps `bar_ticks`.
fn set_duration(bar: &mut Bar, i: usize, dur: Duration, bar_ticks: u32) {
    let start: u32 = bar.beats[..i].iter().map(|b| b.dur.ticks()).sum();
    let room = bar_ticks.saturating_sub(start);
    let old = bar.beats[i].dur.ticks();
    let new = dur.ticks().min(room);
    if new == 0 {
        return;
    }
    let mut written = fill(new);
    if dur.ticks() <= room {
        written = vec![dur];
    }
    let notes = bar.beats[i].notes.clone();
    if new < old {
        bar.beats[i].dur = written[0];
        let rests = beats_of(old - new, &[], None);
        bar.beats.splice(i + 1..i + 1, rests);
        return;
    }
    // longer: swallow what follows, cutting the last beat it reaches
    let mut need = new - old;
    while need > 0 && i + 1 < bar.beats.len() {
        let t = bar.beats[i + 1].dur.ticks();
        if t <= need {
            bar.beats.remove(i + 1);
            need -= t;
        } else {
            let next = bar.beats.remove(i + 1);
            let rest = beats_of(t - need, &next.notes, next.text);
            bar.beats.splice(i + 1..i + 1, rest);
            need = 0;
        }
    }
    let text = bar.beats[i].text.take();
    let replaced =
        if written.len() == 1 { vec![Beat { dur: written[0], notes, text }] } else { beats_of(new, &notes, text) };
    bar.beats.splice(i..i + 1, replaced);
}

/// Edits with undo and redo, kept as whole scores (a few hundred kB each at most).
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Score>,
    redo: Vec<Score>,
}

const MAX_UNDO: usize = 200;

impl History {
    pub fn apply(&mut self, score: &mut Score, edit: &Edit) -> Result<Option<Cursor>> {
        let before = score.clone();
        match apply(score, edit) {
            Ok(c) => {
                if *score != before {
                    self.undo.push(before);
                    if self.undo.len() > MAX_UNDO {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                }
                Ok(c)
            }
            Err(e) => {
                *score = before;
                Err(e)
            }
        }
    }
    /// Records a change made outside `apply` (a new score, an import) so it can be undone.
    pub fn push(&mut self, before: Score) {
        self.undo.push(before);
        self.redo.clear();
    }
    pub fn undo(&mut self, score: &mut Score) -> Result<()> {
        let Some(prev) = self.undo.pop() else { bail!("nothing to undo") };
        self.redo.push(std::mem::replace(score, prev));
        Ok(())
    }
    pub fn redo(&mut self, score: &mut Score) -> Result<()> {
        let Some(next) = self.redo.pop() else { bail!("nothing to redo") };
        self.undo.push(std::mem::replace(score, next));
        Ok(())
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(beats: Vec<Beat>) -> Score {
        Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            drums: Vec::new(),
            source: None,
            bars: vec![MasterBar::new(4, 4)],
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
        }
    }
    fn at(beat: usize, string: u8) -> Cursor {
        Cursor { track: 0, bar: 0, beat, string }
    }
    fn q(fret: u8) -> Beat {
        Beat { dur: Duration::plain(4), notes: vec![Note::new(1, fret)], text: None }
    }
    type Shape = Vec<(u32, Vec<(u8, u8, bool)>)>;
    fn shape(s: &Score) -> Shape {
        s.tracks[0].bars[0]
            .beats
            .iter()
            .map(|b| (b.dur.ticks(), b.notes.iter().map(|n| (n.string, n.fret, n.tie)).collect()))
            .collect()
    }

    #[test]
    fn values_fill_lengths() {
        assert_eq!(fill(960), vec![Duration::plain(4)]);
        assert_eq!(fill(1440), vec![Duration::dotted(4)]);
        assert_eq!(fill(1200), vec![Duration::plain(4), Duration::plain(16)]);
        assert_eq!(fill(320), vec![Duration::triplet(8)]);
    }

    #[test]
    fn longer_beats_take_from_the_next() {
        let mut s = score(vec![q(1), q(2), q(3), q(4)]);
        apply(&mut s, &Edit::SetDuration { at: at(0, 1), dur: Duration::dotted(4) }).unwrap();
        // the second quarter is cut to an eighth, keeping its note (now starting later)
        assert_eq!(
            shape(&s),
            vec![
                (1440, vec![(1, 1, false)]),
                (480, vec![(1, 2, false)]),
                (960, vec![(1, 3, false)]),
                (960, vec![(1, 4, false)])
            ]
        );
        assert_eq!(s.tracks[0].bars[0].ticks(), 3840);
        apply(&mut s, &Edit::SetDuration { at: at(0, 1), dur: Duration::plain(8) }).unwrap();
        assert_eq!(s.tracks[0].bars[0].ticks(), 3840);
        assert_eq!(shape(&s)[0], (480, vec![(1, 1, false)]));
        assert_eq!(shape(&s)[1], (960, vec![]));
        // past the bar's end: clipped to what is left
        apply(&mut s, &Edit::SetDuration { at: at(4, 1), dur: Duration::plain(1) }).unwrap();
        assert_eq!(s.tracks[0].bars[0].ticks(), 3840);
    }

    #[test]
    fn put_between_beats() {
        let mut s = score(vec![
            Beat { dur: Duration::plain(2), notes: vec![Note::new(2, 3)], text: Some("C".into()) },
            Beat::rest(Duration::plain(2)),
        ]);
        let c = apply(&mut s, &Edit::Put { at: at(0, 1), tick: 480, fret: 5 }).unwrap().unwrap();
        assert_eq!(c.beat, 1);
        assert_eq!(
            shape(&s),
            vec![(480, vec![(2, 3, false)]), (1440, vec![(1, 5, false), (2, 3, true)]), (1920, vec![])]
        );
        assert_eq!(s.tracks[0].bars[0].beats[0].text.as_deref(), Some("C"));
        // on an existing beat start: no split
        let c = apply(&mut s, &Edit::Put { at: at(0, 6), tick: 1920, fret: 0 }).unwrap().unwrap();
        assert_eq!(c.beat, 2);
        assert_eq!(shape(&s).len(), 3);
    }

    #[test]
    fn strings_and_effects() {
        let mut s = score(vec![q(5), q(0), q(0), q(0)]);
        // A at the 5th fret of string 1 -> 10th fret of string 2
        let c = apply(&mut s, &Edit::MoveString { at: at(0, 1), by: 1 }).unwrap().unwrap();
        assert_eq!(c.string, 2);
        assert_eq!(shape(&s)[0].1, vec![(2, 10, false)]);
        assert!(apply(&mut s, &Edit::MoveString { at: at(1, 1), by: -1 }).is_err());
        apply(&mut s, &Edit::Toggle { at: at(0, 2), effect: Effect::Bend }).unwrap();
        apply(&mut s, &Edit::Toggle { at: at(0, 2), effect: Effect::Bend }).unwrap();
        assert_eq!(s.tracks[0].bars[0].beats[0].notes[0].bend.as_ref().unwrap().peak(), 2.0);
        apply(&mut s, &Edit::Split { at: at(1, 1) }).unwrap();
        assert_eq!(shape(&s)[1..3], [(480, vec![(1, 0, false)]), (480, vec![])]);
    }

    #[test]
    fn undo_redo() {
        let mut s = score(vec![q(1), q(2), q(3), q(4)]);
        let orig = s.clone();
        let mut h = History::default();
        h.apply(&mut s, &Edit::SetFret { at: at(0, 3), fret: 7 }).unwrap();
        h.apply(&mut s, &Edit::Remove { at: at(1, 1) }).unwrap();
        assert!(h.apply(&mut s, &Edit::SetFret { at: at(0, 3), fret: 99 }).is_err());
        let edited = s.clone();
        h.undo(&mut s).unwrap();
        h.undo(&mut s).unwrap();
        assert_eq!(s, orig);
        assert!(h.undo(&mut s).is_err());
        h.redo(&mut s).unwrap();
        h.redo(&mut s).unwrap();
        assert_eq!(s, edited);
    }
}
