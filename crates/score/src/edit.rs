//! Changes to a score, as commands the UI sends, with undo and redo.
//!
//! Bars keep their length: making a beat longer takes the time from the beats after it, making it
//! shorter leaves a rest, and a note put between two beats splits the beat it falls in. So a score
//! tied to a recording stays in step with it whatever is changed.

use crate::*;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};

/// Why an edit can't be made, said to the person editing: an English sentence with `{name}`
/// slots, which the app translates from the sentence itself, and what goes in the slots.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Said {
    pub text: &'static str,
    pub args: std::collections::BTreeMap<&'static str, String>,
}

impl std::fmt::Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = self.text.to_string();
        for (k, v) in &self.args {
            out = out.replace(&format!("{{{k}}}"), v);
        }
        f.write_str(&out)
    }
}

impl std::error::Error for Said {}

fn said(text: &'static str, args: &[(&'static str, String)]) -> anyhow::Error {
    anyhow::Error::new(Said { text, args: args.iter().cloned().collect() })
}

/// `Err(said(..))` unless `ok`.
fn check(ok: bool, text: &'static str, args: &[(&'static str, String)]) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(said(text, args))
    }
}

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
    /// Tremolo picking, in sixteenths.
    Tremolo,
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
    /// `count` empty bars before bar `at` (`at` = the number of bars: at the end), in the time
    /// signature of the bar before them. Not in a score tied to a recording.
    InsertBars {
        at: usize,
        count: usize,
    },
    /// Bars `from` .. `from + count`, in every track. Not in a score tied to a recording.
    DeleteBars {
        from: usize,
        count: usize,
    },
    /// A new time signature from bar `bar` up to the next bar written in another one. What no
    /// longer fits a bar is cut off; what is missing is a rest. Not in a score tied to a recording.
    SetTimeSignature {
        bar: usize,
        num: u8,
        den: u8,
    },
    /// The tempo written at the start of a bar, quarter notes per minute; `None` takes a change
    /// away (bar 0 always has one: the score's tempo).
    SetTempo {
        bar: usize,
        tempo: Option<f32>,
    },
    /// Every beat of the range becomes a rest of the same length.
    ClearRange {
        range: Range,
    },
    /// The notes of the range `semitones` higher (or lower), each on its string where the neck
    /// allows, else on the nearest string that is free on its beat.
    Transpose {
        range: Range,
        semitones: i8,
    },
    /// Writes `clip` (from `copy`) over the track from the start of `at`'s beat on, for as long as
    /// the clip lasts, across bar lines (a note held over one is tied into the next bar). Past
    /// the last bar, bars are added (a score tied to a recording stops at its end).
    Paste {
        at: Cursor,
        clip: Clip,
    },
    /// The bend of a note, as points over its length (`None`: unbent). Points are kept in order,
    /// 0 .. 1 along the note, 0 .. 4 semitones (a pre-bend starts above 0, a release comes down).
    SetBend {
        at: Cursor,
        bend: Option<Bend>,
    },
    /// The grace note leading into a note (`None`: none); its fret on the note's string.
    SetGrace {
        at: Cursor,
        grace: Option<Grace>,
    },
    /// The beat strummed down or up across its strings (`None`: struck all at once).
    SetStroke {
        at: Cursor,
        stroke: Option<Stroke>,
    },
    /// The whammy bar over a beat (`None`: none): every note of it bent together, in semitones.
    SetWhammy {
        at: Cursor,
        whammy: Option<Bend>,
    },
    /// Makes a beat `n` notes in its time (3: a triplet, 5, 6 ...): the first keeps the beat's
    /// notes, the others are rests to fill in. Setting a beat's duration plainly undoes it.
    Tuplet {
        at: Cursor,
        n: u8,
    },
    /// The tuplet group `at` is in, back to the one plain beat it was made from: its notes are
    /// the group's first notes (a rest if it had none).
    Untuplet {
        at: Cursor,
    },
    /// The repeat signs on a bar: a repeat starts here, it closes here to be played `close`
    /// times (0: no repeat; 2: twice), and on which passes the bar is played (an alternate
    /// ending: bit 0 = the first time; 0: every time). Not in a score tied to a recording.
    SetRepeat {
        bar: usize,
        open: bool,
        close: u8,
        alternate: u8,
    },
    /// A section's name from this bar on ("Verse", "Chorus"); `None` takes it away.
    SetSection {
        bar: usize,
        name: Option<String>,
    },
    /// A new fretted track at the end, its bars rests: `strings` its open strings' MIDI pitches,
    /// highest first (4 to 8 of them).
    AddTrack {
        name: String,
        instrument: Instrument,
        strings: Vec<u8>,
    },
    /// A fretted track taken out (a score keeps at least one).
    RemoveTrack {
        track: usize,
    },
    RenameTrack {
        track: usize,
        name: String,
    },
}

/// A new score to write in: `bars` empty bars of `num`/`den` at `tempo`, one track in standard
/// tuning (six-string guitar, or four-string bass).
pub fn blank(
    title: &str,
    artist: &str,
    instrument: Instrument,
    tempo: f32,
    num: u8,
    den: u8,
    bars: usize,
) -> Result<Score> {
    let mut score = Score {
        title: title.trim().to_string(),
        artist: artist.trim().to_string(),
        tempo: 120.0,
        bars: vec![MasterBar::new(4, 4)],
        tracks: Vec::new(),
        drums: Vec::new(),
        source: None,
    };
    let (name, strings) = match instrument {
        Instrument::Bass => ("Bass", vec![43, 38, 33, 28]),
        _ => ("Guitar", vec![64, 59, 55, 50, 45, 40]),
    };
    apply(&mut score, &Edit::AddTrack { name: name.into(), instrument, strings })?;
    apply(&mut score, &Edit::SetTempo { bar: 0, tempo: Some(tempo) })?;
    apply(&mut score, &Edit::SetTimeSignature { bar: 0, num, den })?;
    if bars > 1 {
        apply(&mut score, &Edit::InsertBars { at: 1, count: bars - 1 })?;
    }
    Ok(score)
}

/// A stretch of one track: from a beat of a bar to a beat of a bar, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Range {
    pub track: usize,
    pub from: Spot,
    pub to: Spot,
}

/// A beat of a bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Spot {
    pub bar: usize,
    pub beat: usize,
}

/// Copied beats, bar lines left out: what `Paste` writes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub beats: Vec<Beat>,
}

/// The beats of `range`, to paste elsewhere.
pub fn copy(score: &Score, range: &Range) -> Result<Clip> {
    let spots = spots(score, range)?;
    let t = &score.tracks[range.track];
    Ok(Clip { beats: spots.iter().map(|s| t.bars[s.bar].beats[s.beat].clone()).collect() })
}

/// The beats a range covers, in order (it may be given back to front).
fn spots(score: &Score, range: &Range) -> Result<Vec<Spot>> {
    let t = score.tracks.get(range.track).with_context(|| format!("no track {}", range.track))?;
    let (from, to) = if range.from <= range.to { (range.from, range.to) } else { (range.to, range.from) };
    ensure!(to.bar < t.bars.len(), "the range is past the track's bars");
    // a bar with no beats written (files have them) adds nothing; an end past a bar's beats is
    // its last beat
    let mut out = Vec::new();
    for bar in from.bar..=to.bar {
        let n = t.bars[bar].beats.len();
        let first = if bar == from.bar { from.beat } else { 0 };
        let last = if bar == to.bar { to.beat.min(n.saturating_sub(1)) } else { n.saturating_sub(1) };
        if n > 0 && first <= last {
            out.extend((first..=last).map(|beat| Spot { bar, beat }));
        }
    }
    Ok(out)
}

/// Whether the score's bars are where a recording has them (its bars can't be added or moved).
fn tied(score: &Score) -> bool {
    score.bars.iter().any(|b| !b.times.is_empty())
}

fn untied(score: &Score) -> Result<()> {
    check(
        !tied(score),
        "This score follows the song's recording, so its bars can't be added, removed or changed in length.",
        &[],
    )
}

/// Every track, fretted and drums, mutably.
fn all_tracks(score: &mut Score) -> impl Iterator<Item = &mut Track> {
    score.tracks.iter_mut().chain(score.drums.iter_mut())
}

/// `beats` cut or filled with rests to `ticks`.
fn refit(beats: &mut Vec<Beat>, ticks: u32) {
    let mut at = 0;
    let mut keep = 0;
    while keep < beats.len() {
        let len = beats[keep].dur.ticks();
        if at + len > ticks {
            break;
        }
        at += len;
        keep += 1;
    }
    let cut = beats.get(keep).cloned();
    beats.truncate(keep);
    if let Some(b) = cut {
        // the beat that crosses the new end keeps what fits of it
        beats.extend(beats_like(ticks - at, &b));
        at = ticks;
    }
    if at < ticks {
        beats.extend(beats_of(ticks - at, &[], None));
    }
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
            Edit::Paste { at, .. }
            | Edit::SetBend { at, .. }
            | Edit::SetGrace { at, .. }
            | Edit::SetStroke { at, .. }
            | Edit::SetWhammy { at, .. }
            | Edit::Tuplet { at, .. }
            | Edit::Untuplet { at } => Some(*at),
            Edit::SetTuning { .. }
            | Edit::InsertBars { .. }
            | Edit::DeleteBars { .. }
            | Edit::SetTimeSignature { .. }
            | Edit::SetTempo { .. }
            | Edit::ClearRange { .. }
            | Edit::Transpose { .. }
            | Edit::SetRepeat { .. }
            | Edit::SetSection { .. }
            | Edit::AddTrack { .. }
            | Edit::RemoveTrack { .. }
            | Edit::RenameTrack { .. } => None,
        }
    }
}

/// A note's grace moved along with it, `by` frets; dropped if that is off the neck.
fn shift_grace(n: &mut Note, by: i32, frets: i32) {
    if let Some(g) = &mut n.grace {
        let f = g.fret as i32 + by;
        if (0..=frets).contains(&f) {
            g.fret = f as u8;
        } else {
            n.grace = None;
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
            stroke: None,
            whammy: None,
            chord: None,
        })
        .collect()
}

/// As `beats_of`, the first beat struck as `b` is (its notes, text and strum).
fn beats_like(ticks: u32, b: &Beat) -> Vec<Beat> {
    let mut out = beats_of(ticks, &b.notes, b.text.clone());
    if let Some(first) = out.first_mut() {
        first.stroke = b.stroke;
        first.whammy = b.whammy.clone();
        first.chord = b.chord.clone();
    }
    out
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
            check(
                *fret <= frets,
                "The neck has {frets} frets; there's no fret {fret}.",
                &[("frets", frets.to_string()), ("fret", fret.to_string())],
            )?;
            let beat = beat_mut(score, at)?;
            set_note(beat, Note::new(at.string, *fret));
        }
        Edit::Put { at: c, tick, fret } => {
            let bar_ticks = score.bars.get(c.bar).context("no such bar")?.ticks();
            ensure!(*tick < bar_ticks, "tick {tick} is past the bar");
            let t = track_mut(score, c)?;
            check_string(t, c.string)?;
            check(
                *fret <= t.frets,
                "The neck has {frets} frets; there's no fret {fret}.",
                &[("frets", t.frets.to_string()), ("fret", fret.to_string())],
            )?;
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
            check(parts.len() == 1 && half > 0, "This beat can't be split into two equal note values.", &[])?;
            beat.dur = parts[0];
            let rest = Beat::rest(parts[0]);
            track_mut(score, at)?.bars[at.bar].beats.insert(at.beat + 1, rest);
        }
        Edit::MoveString { at: c, by } => {
            let t = track_mut(score, c)?;
            check_string(t, c.string)?;
            let to = c.string as i32 + *by as i32;
            check(to >= 1 && to as usize <= t.strings.len(), "There's no string there.", &[])?;
            let to = to as u8;
            let (from_open, to_open) = (t.strings[c.string as usize - 1] as i32, t.strings[to as usize - 1] as i32);
            let frets = t.frets as i32;
            let beat = t.bars.get_mut(c.bar).and_then(|b| b.beats.get_mut(c.beat)).context("no such beat")?;
            check(beat.notes.iter().all(|n| n.string != to), "That string already has a note on this beat.", &[])?;
            let note = beat
                .notes
                .iter_mut()
                .find(|n| n.string == c.string)
                .ok_or_else(|| said("There's no note on this string here.", &[]))?;
            let fret = note.fret as i32 + from_open - to_open;
            check((0..=frets).contains(&fret), "That note can't be played on that string.", &[])?;
            shift_grace(note, fret - note.fret as i32, frets);
            note.string = to;
            note.fret = fret as u8;
            beat.notes.sort_by_key(|n| n.string);
            at = Some(Cursor { string: to, ..*c });
        }
        Edit::Toggle { at, effect } => {
            let beat = beat_mut(score, at)?;
            let n = beat
                .notes
                .iter_mut()
                .find(|n| n.string == at.string)
                .ok_or_else(|| said("There's no note on this string here.", &[]))?;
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
                Effect::Tremolo => n.tremolo = if n.tremolo.is_some() { None } else { Some(16) },
            }
        }
        Edit::SetText { at, text } => {
            let beat = beat_mut(score, at)?;
            let text = text.trim();
            // a diagram goes with the chord's name: renamed, it no longer fits
            if beat.text.as_deref() != Some(text) {
                beat.chord = None;
            }
            beat.text = (!text.is_empty()).then(|| text.to_string());
        }
        Edit::SetTuning { track, strings, capo } => {
            let t = score.tracks.get_mut(*track).context("no such track")?;
            ensure!(strings.len() == t.strings.len(), "the number of strings can't change");
            check(*capo <= 12, "The capo goes up to the 12th fret.", &[])?;
            t.strings = strings.clone();
            t.capo = *capo;
        }
        Edit::InsertBars { at: i, count } => {
            untied(score)?;
            ensure!(*i <= score.bars.len(), "no bar {i}");
            check(*count >= 1 && *count <= 999, "Add between 1 and 999 bars at a time.", &[])?;
            let like = score.bars.get(i.saturating_sub(1)).or(score.bars.first()).cloned();
            let mut bar = like.map_or_else(|| MasterBar::new(4, 4), |b| MasterBar::new(b.num, b.den));
            bar.triplet_feel = score.bars.get(i.saturating_sub(1)).is_some_and(|b| b.triplet_feel);
            let ticks = bar.ticks();
            score.bars.splice(*i..*i, std::iter::repeat_n(bar, *count));
            for t in all_tracks(score) {
                let empty = Bar::new(beats_of(ticks, &[], None));
                let at = (*i).min(t.bars.len());
                t.bars.splice(at..at, std::iter::repeat_n(empty, *count));
            }
        }
        Edit::DeleteBars { from, count } => {
            untied(score)?;
            let end = from.checked_add(*count).filter(|e| *e <= score.bars.len()).context("past the last bar")?;
            ensure!(*count >= 1, "no bars to delete");
            check(end - from < score.bars.len(), "A score keeps at least one bar.", &[])?;
            // a tempo written on the first bar removed carries on from the bar after
            let tempo = score.bars[*from..end].iter().rev().find_map(|b| b.tempo);
            score.bars.drain(*from..end);
            if let (Some(t), Some(next)) = (tempo, score.bars.get_mut(*from)) {
                if next.tempo.is_none() && *from > 0 {
                    next.tempo = Some(t);
                }
            }
            for t in all_tracks(score) {
                let e = end.min(t.bars.len());
                t.bars.drain((*from).min(e)..e);
            }
        }
        Edit::SetTimeSignature { bar, num, den } => {
            untied(score)?;
            ensure!(*bar < score.bars.len(), "no bar {bar}");
            check((1..=32).contains(num), "A bar has 1 to 32 beats.", &[])?;
            check(
                [1, 2, 4, 8, 16, 32].contains(den),
                "The beat is a whole, half, quarter, eighth, 16th or 32nd note.",
                &[],
            )?;
            let old = (score.bars[*bar].num, score.bars[*bar].den);
            let end = (*bar..score.bars.len())
                .find(|&i| (score.bars[i].num, score.bars[i].den) != old)
                .unwrap_or(score.bars.len());
            for b in &mut score.bars[*bar..end] {
                b.num = *num;
                b.den = *den;
            }
            let ticks = score.bars[*bar].ticks();
            for t in all_tracks(score) {
                for b in t.bars.iter_mut().take(end).skip(*bar) {
                    refit(&mut b.beats, ticks);
                    if !b.voice2.is_empty() {
                        refit(&mut b.voice2, ticks);
                    }
                }
            }
        }
        Edit::SetTempo { bar, tempo } => {
            ensure!(*bar < score.bars.len(), "no bar {bar}");
            if let Some(t) = tempo {
                check((20.0..=400.0).contains(t), "The tempo has to be between 20 and 400.", &[])?;
            }
            if *bar == 0 {
                score.tempo = tempo.ok_or_else(|| said("The first bar always has a tempo.", &[]))?;
                score.bars[0].tempo = None;
            } else {
                score.bars[*bar].tempo = *tempo;
            }
        }
        Edit::ClearRange { range } => {
            for s in spots(score, range)? {
                let b = &mut score.tracks[range.track].bars[s.bar].beats[s.beat];
                b.notes.clear();
                b.text = None;
                b.chord = None;
            }
        }
        Edit::Transpose { range, semitones } => {
            let list = spots(score, range)?;
            let t = &mut score.tracks[range.track];
            let (strings, frets) = (t.strings.clone(), t.frets as i32);
            for s in list {
                let beat = &mut t.bars[s.bar].beats[s.beat];
                let pitches: Vec<(i32, Note)> = beat
                    .notes
                    .iter()
                    .map(|n| (strings[n.string as usize - 1] as i32 + n.fret as i32 + *semitones as i32, n.clone()))
                    .collect();
                let mut placed: Vec<Note> = Vec::new();
                // the highest notes first, each on its own string if it can stay there
                for (pitch, n) in pitches {
                    let fret_was = n.fret as i32;
                    let free = |k: usize| !placed.iter().any(|p| p.string as usize == k + 1);
                    let fret_on = |k: usize| pitch - strings[k] as i32;
                    let on_own = n.string as usize - 1;
                    let k = if free(on_own) && (0..=frets).contains(&fret_on(on_own)) {
                        Some(on_own)
                    } else {
                        (0..strings.len())
                            .filter(|&k| free(k) && (0..=frets).contains(&fret_on(k)))
                            .min_by_key(|&k| (k as i32 - on_own as i32).abs())
                    };
                    let k = k.ok_or_else(|| {
                        let args = [("bar", (s.bar + 1).to_string()), ("n", semitones.unsigned_abs().to_string())];
                        if *semitones < 0 {
                            said("Moved down {n}, a note in bar {bar} would be lower than this tuning goes. To play the part lower, tune the strings down instead.", &args)
                        } else {
                            said("Moved up {n}, a note in bar {bar} would be past the top of the neck.", &args)
                        }
                    })?;
                    let mut n = Note { string: k as u8 + 1, fret: fret_on(k) as u8, ..n };
                    shift_grace(&mut n, fret_on(k) - fret_was, frets);
                    placed.push(n);
                }
                placed.sort_by_key(|n| n.string);
                beat.notes = placed;
            }
        }
        Edit::Paste { at: c, clip } => {
            check(!clip.beats.is_empty(), "Nothing has been copied to paste.", &[])?;
            let t = score.tracks.get(c.track).with_context(|| format!("no track {}", c.track))?;
            let bar = t.bars.get(c.bar).with_context(|| format!("no bar {}", c.bar))?;
            ensure!(c.beat <= bar.beats.len(), "no beat {} in bar {}", c.beat, c.bar);
            // a bar written longer than its signature (files have them): from its end at most
            let start: u32 =
                bar.beats[..c.beat].iter().map(|b| b.dur.ticks()).sum::<u32>().min(score.bars[c.bar].ticks());
            let strings = t.strings.len() as u8;
            let frets = t.frets;
            let total: u32 = clip.beats.iter().map(|b| b.dur.ticks()).sum();
            // bars enough to hold it, added if the track runs out (and the score may grow)
            let mut need = total;
            let mut last = c.bar;
            let mut room = score.bars[c.bar].ticks().saturating_sub(start);
            while need > room {
                need -= room;
                last += 1;
                if last >= score.bars.len() {
                    if tied(score) {
                        break;
                    }
                    apply(score, &Edit::InsertBars { at: score.bars.len(), count: 1 })?;
                }
                room = score.bars[last].ticks();
            }
            let beats: Vec<Beat> = clip
                .beats
                .iter()
                .map(|b| Beat {
                    notes: b
                        .notes
                        .iter()
                        .filter(|n| n.string >= 1 && n.string <= strings && n.fret <= frets)
                        .cloned()
                        .collect(),
                    ..b.clone()
                })
                .collect();
            write_over(score, c.track, c.bar, start, &beats);
            at = Some(Cursor { beat: c.beat.min(score.tracks[c.track].bars[c.bar].beats.len() - 1), ..*c });
        }
        Edit::SetBend { at, bend } => {
            let beat = beat_mut(score, at)?;
            let n = beat
                .notes
                .iter_mut()
                .find(|n| n.string == at.string)
                .ok_or_else(|| said("There's no note on this string here.", &[]))?;
            n.bend = match bend {
                None => None,
                Some(b) => {
                    let mut points: Vec<BendPoint> = b
                        .points
                        .iter()
                        .filter(|p| p.at.is_finite() && p.semitones.is_finite())
                        .map(|p| BendPoint { at: p.at.clamp(0.0, 1.0), semitones: p.semitones.clamp(0.0, 4.0) })
                        .collect();
                    points.sort_by(|a, b| a.at.total_cmp(&b.at));
                    check(points.len() >= 2, "A bend needs at least two points.", &[])?;
                    // all at 0 is no bend
                    points.iter().any(|p| p.semitones > 0.0).then_some(Bend { points })
                }
            };
        }
        Edit::SetGrace { at, grace } => {
            let frets = track_mut(score, at)?.frets;
            if let Some(g) = grace {
                check(g.fret <= frets, "That fret is past the top of the neck.", &[])?;
                check([16, 32, 64].contains(&g.value), "A grace note is a 16th, 32nd or 64th.", &[])?;
            }
            let beat = beat_mut(score, at)?;
            let n = beat
                .notes
                .iter_mut()
                .find(|n| n.string == at.string)
                .ok_or_else(|| said("There's no note on this string here.", &[]))?;
            n.grace = *grace;
        }
        Edit::SetStroke { at, stroke } => {
            if let Some(st) = stroke {
                check(
                    st.value.is_power_of_two() && (4..=128).contains(&st.value),
                    "A strum takes a quarter to a 128th.",
                    &[],
                )?;
            }
            let beat = beat_mut(score, at)?;
            check(!beat.notes.is_empty() || stroke.is_none(), "There's nothing to strum on a rest.", &[])?;
            beat.stroke = *stroke;
        }
        Edit::SetWhammy { at, whammy } => {
            if let Some(w) = whammy {
                check(
                    (2..=16).contains(&w.points.len())
                        && w.points.windows(2).all(|p| p[0].at <= p[1].at)
                        && w.points
                            .iter()
                            .all(|p| (0.0..=1.0).contains(&p.at) && (-24.0..=12.0).contains(&p.semitones)),
                    "A whammy bar goes from 2 octaves down to an octave up over its beat.",
                    &[],
                )?;
            }
            let beat = beat_mut(score, at)?;
            check(!beat.notes.is_empty() || whammy.is_none(), "There's no note here for the whammy bar.", &[])?;
            beat.whammy = whammy.clone().filter(|w| w.points.iter().any(|p| p.semitones.abs() > 0.01));
        }
        Edit::Tuplet { at, n } => {
            let beat = beat_mut(score, at)?.clone();
            let d = beat.dur;
            check(
                d.dots == 0 && d.tuplet.is_none(),
                "Only a plain note value (no dot, not already a tuplet) can be split into a tuplet.",
                &[],
            )?;
            check((3..=13).contains(n) && !n.is_power_of_two(), "A tuplet has 3, 5, 6, 7, 9 to 13 notes.", &[])?;
            // n in the time of the power of two below it: a triplet is 3 in the time of 2
            let m = 1u8 << (7 - n.leading_zeros());
            let value = d.value as u32 * m as u32;
            let each = Duration { value: value.min(255) as u8, dots: 0, tuplet: Some([*n, m]) };
            check(
                value <= 64 && each.ticks() * *n as u32 == d.ticks(),
                "This beat can't be divided into {n} equal notes.",
                &[("n", n.to_string())],
            )?;
            let mut parts = vec![Beat { dur: each, ..beat.clone() }];
            parts.extend((1..*n).map(|_| Beat::rest(each)));
            track_mut(score, at)?.bars[at.bar].beats.splice(at.beat..at.beat + 1, parts);
        }
        Edit::Untuplet { at: c } => {
            let d = beat_mut(score, c)?.dur;
            let Some([n, m]) = d.tuplet else {
                return Err(said("This beat isn't part of a tuplet.", &[]));
            };
            let beats = &mut track_mut(score, c)?.bars[c.bar].beats;
            // the run of beats like it, cut into groups of n from its start
            let mut first = c.beat;
            while first > 0 && beats[first - 1].dur == d {
                first -= 1;
            }
            let mut last = c.beat;
            while last + 1 < beats.len() && beats[last + 1].dur == d {
                last += 1;
            }
            let start = first + (c.beat - first) / n as usize * n as usize;
            let end = (start + n as usize - 1).min(last);
            let ticks: u32 = beats[start..=end].iter().map(|b| b.dur.ticks()).sum();
            let notes =
                beats[start..=end].iter().find(|b| !b.notes.is_empty()).map(|b| b.notes.clone()).unwrap_or_default();
            let text = beats[start..=end].iter().find_map(|b| b.text.clone());
            let chord = beats[start..=end].iter().find(|b| b.text.is_some()).and_then(|b| b.chord.clone());
            let stroke = beats[start..=end].iter().find(|b| !b.notes.is_empty()).and_then(|b| b.stroke);
            let whammy = beats[start..=end].iter().find(|b| !b.notes.is_empty()).and_then(|b| b.whammy.clone());
            let plain = Duration::plain((d.value as u32 / m as u32).max(1) as u8);
            let mut merged = if plain.ticks() == ticks {
                vec![Beat { dur: plain, notes, text, stroke: None, whammy: None, chord: None }]
            } else {
                beats_of(ticks, &notes, text)
            };
            merged[0].stroke = stroke;
            merged[0].whammy = whammy;
            merged[0].chord = chord;
            beats.splice(start..=end, merged);
            at = Some(Cursor { beat: start, ..*c });
        }
        Edit::SetRepeat { bar, open, close, alternate } => {
            untied(score)?;
            let b = score.bars.get_mut(*bar).with_context(|| format!("no bar {bar}"))?;
            check(*close == 0 || (2..=8).contains(close), "A repeat is played 2 to 8 times.", &[])?;
            b.repeat_open = *open;
            b.repeat_close = *close;
            b.alternate = *alternate;
        }
        Edit::SetSection { bar, name } => {
            let b = score.bars.get_mut(*bar).with_context(|| format!("no bar {bar}"))?;
            b.section = name.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        }
        Edit::AddTrack { name, instrument, strings } => {
            check(*instrument != Instrument::Drums, "Only guitar and bass tracks can be added here.", &[])?;
            check((4..=8).contains(&strings.len()), "A track has 4 to 8 strings.", &[])?;
            check(strings.iter().all(|p| (16..=88).contains(p)), "A string's pitch is out of range.", &[])?;
            let bars = score.bars.iter().map(|b| Bar::new(beats_of(b.ticks(), &[], None))).collect();
            let name = name.trim();
            score.tracks.push(Track {
                name: if name.is_empty() { format!("Track {}", score.tracks.len() + 1) } else { name.to_string() },
                instrument: *instrument,
                stem: None,
                strings: strings.clone(),
                frets: if *instrument == Instrument::Bass { 20 } else { 24 },
                capo: 0,
                program: if *instrument == Instrument::Bass { 33 } else { 27 },
                bars,
            });
            at = Some(Cursor { track: score.tracks.len() - 1, bar: 0, beat: 0, string: 1 });
        }
        Edit::RemoveTrack { track } => {
            ensure!(*track < score.tracks.len(), "no track {track}");
            check(score.tracks.len() > 1, "A score keeps at least one guitar or bass track.", &[])?;
            score.tracks.remove(*track);
        }
        Edit::RenameTrack { track, name } => {
            let t = score.tracks.get_mut(*track).with_context(|| format!("no track {track}"))?;
            let name = name.trim();
            check(!name.is_empty(), "A track needs a name.", &[])?;
            t.name = name.to_string();
        }
    }
    Ok(at)
}

/// Writes `beats` over a track from `tick` of bar `bar` on, splitting what is there at both ends
/// and carrying on over bar lines (a beat cut by one goes on, tied, in the next bar), until the
/// beats or the bars run out.
fn write_over(score: &mut Score, track: usize, mut bar: usize, mut tick: u32, beats: &[Beat]) {
    let mut queue: std::collections::VecDeque<Beat> = beats.iter().cloned().collect();
    while !queue.is_empty() && bar < score.bars.len() {
        let bar_ticks = score.bars[bar].ticks();
        if tick >= bar_ticks {
            bar += 1;
            tick = 0;
            continue;
        }
        // what of the queue fits in this bar
        let mut here: Vec<Beat> = Vec::new();
        let mut at = tick;
        while let Some(b) = queue.pop_front() {
            let len = b.dur.ticks();
            if at + len <= bar_ticks {
                at += len;
                here.push(b);
                if at == bar_ticks {
                    break;
                }
            } else {
                let fits = bar_ticks - at;
                here.extend(beats_like(fits, &b));
                // the rest of the cut beat goes on in the next bar, held over (tied)
                let tied: Vec<Note> =
                    b.notes.iter().map(|n| Note { tie: true, ..Note::new(n.string, n.fret) }).collect();
                let rest = beats_of(len - fits, &[], None);
                for r in rest.into_iter().rev() {
                    queue.push_front(Beat { notes: tied.clone(), ..r });
                }
                at = bar_ticks;
                break;
            }
        }
        let t = &mut score.tracks[track];
        let b = &mut t.bars[bar];
        let first = split_at(b, tick, bar_ticks);
        let last = if at < bar_ticks { split(b, at, bar_ticks, false) } else { b.beats.len() };
        b.beats.splice(first..last, here);
        bar += 1;
        tick = 0;
    }
}

/// Puts `note` on its string of the beat, replacing what was there.
fn set_note(beat: &mut Beat, note: Note) {
    beat.notes.retain(|n| n.string != note.string);
    beat.notes.push(note);
    beat.notes.sort_by_key(|n| n.string);
}

/// Makes a beat start at `tick` (splitting the one it falls in) and returns its index.
fn split_at(bar: &mut Bar, tick: u32, bar_ticks: u32) -> usize {
    split(bar, tick, bar_ticks, true)
}

/// As `split_at`; `ringing`: the part after `tick` holds the beat's notes on (tied), else it is a
/// rest (what was struck there has been written over).
fn split(bar: &mut Bar, tick: u32, bar_ticks: u32, ringing: bool) -> usize {
    let mut start = 0;
    for i in 0..bar.beats.len() {
        let len = bar.beats[i].dur.ticks();
        if start == tick {
            return i;
        }
        if tick < start + len {
            let old = bar.beats.remove(i);
            let mut head = beats_like(tick - start, &old);
            // the rest of the old beat: its notes keep ringing, the new note goes on top
            let ringing: Vec<Note> = if ringing {
                old.notes.iter().map(|n| Note { tie: true, ..Note::new(n.string, n.fret) }).collect()
            } else {
                Vec::new()
            };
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
            let rest = beats_like(t - need, &next);
            bar.beats.splice(i + 1..i + 1, rest);
            need = 0;
        }
    }
    let text = bar.beats[i].text.take();
    let stroke = bar.beats[i].stroke;
    let whammy = bar.beats[i].whammy.take();
    let chord = bar.beats[i].chord.take();
    let mut replaced = if written.len() == 1 {
        vec![Beat { dur: written[0], notes, text, stroke: None, whammy: None, chord: None }]
    } else {
        beats_of(new, &notes, text)
    };
    replaced[0].stroke = stroke;
    replaced[0].whammy = whammy;
    replaced[0].chord = chord;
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
        let Some(prev) = self.undo.pop() else { return Err(said("Nothing to undo.", &[])) };
        self.redo.push(std::mem::replace(score, prev));
        Ok(())
    }
    pub fn redo(&mut self, score: &mut Score) -> Result<()> {
        let Some(next) = self.redo.pop() else { return Err(said("Nothing to redo.", &[])) };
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
                bars: vec![Bar::new(beats)],
            }],
        }
    }
    fn at(beat: usize, string: u8) -> Cursor {
        Cursor { track: 0, bar: 0, beat, string }
    }
    fn q(fret: u8) -> Beat {
        Beat {
            dur: Duration::plain(4),
            notes: vec![Note::new(1, fret)],
            text: None,
            stroke: None,
            whammy: None,
            chord: None,
        }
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
            Beat {
                dur: Duration::plain(2),
                notes: vec![Note::new(2, 3)],
                text: Some("C".into()),
                stroke: None,
                whammy: None,
                chord: None,
            },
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

    fn bars(n: usize, beats: impl Fn(usize) -> Vec<Beat>) -> Score {
        let mut s = score(beats(0));
        s.bars = vec![MasterBar::new(4, 4); n];
        s.tracks[0].bars = (0..n).map(|i| Bar::new(beats(i))).collect();
        s
    }
    fn frets(s: &Score, bar: usize) -> Shape {
        s.tracks[0].bars[bar]
            .beats
            .iter()
            .map(|b| (b.dur.ticks(), b.notes.iter().map(|n| (n.string, n.fret, n.tie)).collect()))
            .collect()
    }
    fn range(from: (usize, usize), to: (usize, usize)) -> Range {
        Range { track: 0, from: Spot { bar: from.0, beat: from.1 }, to: Spot { bar: to.0, beat: to.1 } }
    }
    fn lengths_hold(s: &Score) {
        for t in &s.tracks {
            assert_eq!(t.bars.len(), s.bars.len());
            for (b, m) in t.bars.iter().zip(&s.bars) {
                assert_eq!(b.ticks(), m.ticks(), "{b:?}");
            }
        }
    }

    #[test]
    fn bars_come_and_go() {
        let mut s = bars(2, |i| vec![q(i as u8); 4]);
        s.bars[1].tempo = Some(90.0);
        apply(&mut s, &Edit::InsertBars { at: 1, count: 2 }).unwrap();
        assert_eq!(s.bars.len(), 4);
        assert!(s.tracks[0].bars[1].beats.iter().all(|b| b.is_rest()));
        assert_eq!(frets(&s, 3)[0].1, vec![(1, 1, false)]);
        lengths_hold(&s);
        apply(&mut s, &Edit::InsertBars { at: 4, count: 1 }).unwrap();
        assert_eq!(s.bars.len(), 5);
        // deleting the bar with the tempo change moves it to the bar after
        apply(&mut s, &Edit::DeleteBars { from: 3, count: 1 }).unwrap();
        assert_eq!(s.bars[3].tempo, Some(90.0));
        assert!(apply(&mut s, &Edit::DeleteBars { from: 0, count: 4 }).is_err());
        assert!(apply(&mut s, &Edit::DeleteBars { from: 3, count: 2 }).is_err());
        lengths_hold(&s);
        // a score on a recording keeps its bars
        let mut tied = bars(2, |_| vec![q(0); 4]);
        tied.bars[0].times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        assert!(apply(&mut tied, &Edit::InsertBars { at: 1, count: 1 }).is_err());
        assert!(apply(&mut tied, &Edit::SetTimeSignature { bar: 0, num: 3, den: 4 }).is_err());
    }

    #[test]
    fn time_signatures_refit_the_bars() {
        let mut s = bars(3, |_| vec![q(1), q(2), q(3), q(4)]);
        s.bars[2] = MasterBar::new(6, 8);
        s.tracks[0].bars[2].beats = vec![Beat::rest(Duration::dotted(4)), Beat::rest(Duration::dotted(4))];
        apply(&mut s, &Edit::SetTimeSignature { bar: 0, num: 3, den: 4 }).unwrap();
        // up to the bar already in another signature
        assert_eq!((s.bars[1].num, s.bars[2].num), (3, 6));
        assert_eq!(frets(&s, 0).len(), 3);
        lengths_hold(&s);
        apply(&mut s, &Edit::SetTimeSignature { bar: 0, num: 5, den: 4 }).unwrap();
        assert_eq!(frets(&s, 0)[3], (1920, vec![]));
        lengths_hold(&s);
        apply(&mut s, &Edit::SetTempo { bar: 0, tempo: Some(100.0) }).unwrap();
        apply(&mut s, &Edit::SetTempo { bar: 2, tempo: Some(140.0) }).unwrap();
        assert_eq!((s.tempo, s.bars[2].tempo), (100.0, Some(140.0)));
        assert!(apply(&mut s, &Edit::SetTempo { bar: 0, tempo: None }).is_err());
    }

    #[test]
    fn the_second_voice_goes_with_its_bar_and_is_refitted() {
        let mut s = bars(2, |_| vec![q(1), q(2), q(3), q(4)]);
        let half = |fret| Beat { notes: vec![Note::new(6, fret)], ..Beat::rest(Duration::plain(2)) };
        s.tracks[0].bars[0].voice2 = vec![half(0), half(3)];
        // a bar put before it moves it along; the new bar has none
        apply(&mut s, &Edit::InsertBars { at: 0, count: 1 }).unwrap();
        assert!(s.tracks[0].bars[0].voice2.is_empty());
        assert_eq!(s.tracks[0].bars[1].voice2, vec![half(0), half(3)]);
        // into 3/4: the second half note keeps what fits of it
        apply(&mut s, &Edit::SetTimeSignature { bar: 0, num: 3, den: 4 }).unwrap();
        let v2 = &s.tracks[0].bars[1].voice2;
        assert_eq!(v2.iter().map(|b| b.dur.ticks()).sum::<u32>(), s.bars[1].ticks());
        assert_eq!(v2[0], half(0));
        assert_eq!(v2[1].notes[0].fret, 3);
        lengths_hold(&s);
        // deleting the bar takes it away
        apply(&mut s, &Edit::DeleteBars { from: 1, count: 1 }).unwrap();
        assert!(s.tracks[0].bars.iter().all(|b| b.voice2.is_empty()));
    }

    #[test]
    fn transposing_moves_strings_where_it_must() {
        let mut s = score(vec![
            Beat {
                dur: Duration::plain(4),
                notes: vec![Note::new(1, 3), Note::new(2, 3)],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            },
            Beat {
                dur: Duration::plain(4),
                notes: vec![Note::new(2, 21)],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            },
            Beat {
                dur: Duration::plain(4),
                notes: vec![Note::new(6, 0)],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            },
            q(0),
        ]);
        apply(&mut s, &Edit::Transpose { range: range((0, 0), (0, 1)), semitones: 2 }).unwrap();
        assert_eq!(frets(&s, 0)[0].1, vec![(1, 5, false), (2, 5, false)]);
        // past the 22nd fret: onto the next free string, same pitch
        let n = &s.tracks[0].bars[0].beats[1].notes[0];
        assert_eq!((n.string, s.tracks[0].pitch(n.string, n.fret)), (1, 59 + 23));
        // the low E can't go lower: said so, with the way out
        let e = apply(&mut s, &Edit::Transpose { range: range((0, 2), (0, 2)), semitones: -1 }).unwrap_err();
        let said = e.downcast_ref::<Said>().unwrap();
        assert_eq!(said.args["bar"], "1");
        assert!(e.to_string().starts_with("Moved down 1, a note in bar 1 would be lower than this tuning goes."));
    }

    #[test]
    fn grace_notes_move_with_their_notes() {
        let mut s = score(vec![
            Beat {
                dur: Duration::plain(4),
                notes: vec![Note::new(2, 5)],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            },
            q(0),
            q(0),
            q(0),
        ]);
        let c = Cursor { track: 0, bar: 0, beat: 0, string: 2 };
        apply(&mut s, &Edit::SetGrace { at: c, grace: Some(Grace::new(3)) }).unwrap();
        assert!(apply(&mut s, &Edit::SetGrace { at: c, grace: Some(Grace { value: 8, ..Grace::new(3) }) }).is_err());
        let note = |s: &Score| s.tracks[0].bars[0].beats[0].notes[0].clone();
        // onto the G string: five frets up, the grace too
        apply(&mut s, &Edit::MoveString { at: c, by: 1 }).unwrap();
        assert_eq!((note(&s).fret, note(&s).grace.unwrap().fret), (9, 7));
        apply(&mut s, &Edit::Transpose { range: range((0, 0), (0, 0)), semitones: -2 }).unwrap();
        assert_eq!((note(&s).fret, note(&s).grace.unwrap().fret), (7, 5));
        let c = Cursor { string: 3, ..c };
        apply(&mut s, &Edit::Toggle { at: c, effect: Effect::Tremolo }).unwrap();
        assert_eq!(note(&s).tremolo, Some(16));
        apply(&mut s, &Edit::SetGrace { at: c, grace: None }).unwrap();
        assert_eq!(note(&s).grace, None);
    }

    #[test]
    fn strums_stay_with_their_beats() {
        let mut s = score(vec![q(5), q(7), q(0), q(0)]);
        let c = Cursor { track: 0, bar: 0, beat: 0, string: 1 };
        apply(&mut s, &Edit::SetStroke { at: c, stroke: Some(Stroke::up()) }).unwrap();
        assert!(apply(&mut s, &Edit::SetStroke { at: c, stroke: Some(Stroke { up: true, value: 12 }) }).is_err());
        // longer, then cut in three: the first part is still strummed
        apply(&mut s, &Edit::SetDuration { at: c, dur: Duration::plain(2) }).unwrap();
        assert_eq!(s.tracks[0].bars[0].beats[0].stroke, Some(Stroke::up()));
        apply(&mut s, &Edit::Tuplet { at: c, n: 3 }).unwrap();
        let beats = &s.tracks[0].bars[0].beats;
        assert_eq!((beats[0].stroke, beats[1].stroke), (Some(Stroke::up()), None));
        apply(&mut s, &Edit::Untuplet { at: c }).unwrap();
        assert_eq!(s.tracks[0].bars[0].beats[0].stroke, Some(Stroke::up()));
    }

    #[test]
    fn copy_and_paste_over_bar_lines() {
        let mut s =
            bars(2, |i| if i == 0 { vec![q(1), q(2), q(3), q(4)] } else { vec![Beat::rest(Duration::plain(1))] });
        let clip = copy(&s, &range((0, 1), (0, 2))).unwrap();
        assert_eq!(clip.beats.len(), 2);
        // a half note's worth from the 4th beat: the second quarter goes into the next bar
        apply(&mut s, &Edit::Paste { at: Cursor { track: 0, bar: 0, beat: 3, string: 1 }, clip: clip.clone() })
            .unwrap();
        assert_eq!(frets(&s, 0)[3], (960, vec![(1, 2, false)]));
        assert_eq!(frets(&s, 1)[0], (960, vec![(1, 3, false)]));
        assert_eq!(frets(&s, 1)[1..].iter().map(|b| b.0).sum::<u32>(), 2880);
        assert!(frets(&s, 1)[1..].iter().all(|b| b.1.is_empty()));
        lengths_hold(&s);
        // a whole note pasted on the second beat of the last bar: held over the bar line, tied,
        // into a bar added for it
        let long = Clip {
            beats: vec![Beat {
                dur: Duration::plain(1),
                notes: vec![Note::new(3, 7)],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            }],
        };
        apply(&mut s, &Edit::Paste { at: Cursor { track: 0, bar: 1, beat: 1, string: 1 }, clip: long }).unwrap();
        assert_eq!(frets(&s, 1)[1], (2880, vec![(3, 7, false)]));
        lengths_hold(&s);
        let last = s.bars.len() - 1;
        assert_eq!(last, 2);
        assert_eq!(frets(&s, 2)[0], (960, vec![(3, 7, true)]));
        // clearing a range leaves rests of the same length
        apply(&mut s, &Edit::ClearRange { range: range((0, 0), (1, 0)) }).unwrap();
        assert!(frets(&s, 0).iter().all(|b| b.1.is_empty()) && frets(&s, 1)[0].1.is_empty());
        lengths_hold(&s);
    }

    #[test]
    fn bends_and_tuplets() {
        let mut s = score(vec![
            q(5),
            q(7),
            q(0),
            Beat { dur: Duration::dotted(4), notes: vec![], text: None, stroke: None, whammy: None, chord: None },
        ]);
        s.tracks[0].bars[0].beats.truncate(3);
        s.tracks[0].bars[0].beats.push(q(0));
        let p = |at: f32, semitones: f32| BendPoint { at, semitones };
        // a bend and release, given out of order and too far: sorted and held to 4 semitones
        let bend = Bend { points: vec![p(1.0, 0.0), p(0.0, 0.0), p(0.5, 9.0)] };
        apply(&mut s, &Edit::SetBend { at: at(0, 1), bend: Some(bend) }).unwrap();
        let b = s.tracks[0].bars[0].beats[0].notes[0].bend.clone().unwrap();
        assert_eq!(b.points, vec![p(0.0, 0.0), p(0.5, 4.0), p(1.0, 0.0)]);
        apply(&mut s, &Edit::SetBend { at: at(0, 1), bend: None }).unwrap();
        assert!(s.tracks[0].bars[0].beats[0].notes[0].bend.is_none());
        assert!(apply(&mut s, &Edit::SetBend { at: at(0, 3), bend: Some(Bend::up(1.0)) }).is_err());

        // a quarter as a triplet of eighths, as a quintuplet of sixteenths
        apply(&mut s, &Edit::Tuplet { at: at(1, 1), n: 3 }).unwrap();
        let bar = &s.tracks[0].bars[0];
        assert_eq!(bar.beats[1].dur, Duration::triplet(8));
        assert_eq!((bar.beats.len(), bar.beats[1].notes.len(), bar.beats[2].notes.len()), (6, 1, 0));
        assert_eq!(bar.ticks(), 3840);
        apply(&mut s, &Edit::Tuplet { at: at(4, 1), n: 5 }).unwrap();
        assert_eq!(s.tracks[0].bars[0].beats[4].dur, Duration { value: 16, dots: 0, tuplet: Some([5, 4]) });
        assert_eq!(s.tracks[0].bars[0].ticks(), 3840);
        // not evenly, not twice, not a power of two
        assert!(apply(&mut s, &Edit::Tuplet { at: at(0, 1), n: 7 }).is_err());
        assert!(apply(&mut s, &Edit::Tuplet { at: at(1, 1), n: 3 }).is_err());
        assert!(apply(&mut s, &Edit::Tuplet { at: at(0, 1), n: 4 }).is_err());
        // back to plain: the whole group, from any of its beats
        apply(&mut s, &Edit::Untuplet { at: at(3, 1) }).unwrap();
        assert_eq!(s.tracks[0].bars[0].beats[1].dur, Duration::plain(4));
        assert_eq!(s.tracks[0].bars[0].beats[1].notes[0].fret, 7);
        assert_eq!(s.tracks[0].bars[0].ticks(), 3840);
        assert!(apply(&mut s, &Edit::Untuplet { at: at(0, 1) }).is_err());
        apply(&mut s, &Edit::Tuplet { at: at(1, 1), n: 3 }).unwrap();
        // what a Guitar Pro file keeps of them
        let back = crate::gp::read(&crate::gp::write(&s)).unwrap().0;
        assert_eq!(back.tracks[0].bars[0].beats[1].dur, Duration::triplet(8));
        assert_eq!(back.tracks[0].bars[0].beats[4].dur.tuplet, Some([5, 4]));
    }

    #[test]
    fn repeats_sections_and_tracks() {
        let mut s = bars(4, |i| vec![q(i as u8); 4]);
        apply(&mut s, &Edit::SetRepeat { bar: 1, open: true, close: 0, alternate: 0 }).unwrap();
        apply(&mut s, &Edit::SetRepeat { bar: 2, open: false, close: 2, alternate: 1 }).unwrap();
        apply(&mut s, &Edit::SetRepeat { bar: 3, open: false, close: 0, alternate: 2 }).unwrap();
        // the first ending the first time, the second the second
        assert_eq!(s.play_order(), vec![0, 1, 2, 1, 3]);
        assert!(apply(&mut s, &Edit::SetRepeat { bar: 2, open: false, close: 9, alternate: 0 }).is_err());
        apply(&mut s, &Edit::SetSection { bar: 1, name: Some(" Chorus ".into()) }).unwrap();
        assert_eq!(s.bars[1].section.as_deref(), Some("Chorus"));
        apply(&mut s, &Edit::SetSection { bar: 1, name: Some("".into()) }).unwrap();
        assert_eq!(s.bars[1].section, None);

        let c = apply(
            &mut s,
            &Edit::AddTrack { name: "Bass".into(), instrument: Instrument::Bass, strings: vec![43, 38, 33, 28] },
        )
        .unwrap()
        .unwrap();
        assert_eq!(c.track, 1);
        lengths_hold(&s);
        assert!(s.tracks[1].bars.iter().all(|b| b.beats.iter().all(|b| b.is_rest())));
        apply(&mut s, &Edit::SetFret { at: Cursor { track: 1, bar: 2, beat: 0, string: 4 }, fret: 3 }).unwrap();
        apply(&mut s, &Edit::RenameTrack { track: 1, name: "Bass 1".into() }).unwrap();
        apply(&mut s, &Edit::RemoveTrack { track: 0 }).unwrap();
        assert_eq!(s.tracks[0].name, "Bass 1");
        assert!(apply(&mut s, &Edit::RemoveTrack { track: 0 }).is_err());
        assert!(apply(
            &mut s,
            &Edit::AddTrack { name: "x".into(), instrument: Instrument::Guitar, strings: vec![64, 59] }
        )
        .is_err());

        let b = blank(" New song ", "", Instrument::Guitar, 96.0, 3, 4, 16).unwrap();
        assert_eq!((b.title.as_str(), b.tempo, b.bars.len(), b.bars[15].num), ("New song", 96.0, 16, 3));
        lengths_hold(&b);
        let back = crate::gp::read(&crate::gp::write(&b)).unwrap().0;
        assert_eq!((back.bars.len(), back.tracks.len(), back.tempo), (16, 1, 96.0));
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
