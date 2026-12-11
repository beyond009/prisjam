//! Tablature from transcribed notes. The notes are placed on a grid of the song's own beats (each
//! beat in sixteenths, or in eighth-note triplets where those fit its onsets better), notes that
//! start together become chords, and every chord gets a string and fret per note from a shortest
//! path over its playable shapes: low frets, small stretches and small hand moves cost least.
//! `gp5` writes the result as a Guitar Pro 5 file.

use crate::notes::Note;

/// Grid ticks per beat: sixteenths (3 ticks) and eighth-note triplets (4 ticks) both land on whole ticks.
pub const TICKS_PER_BEAT: u64 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Instrument {
    Guitar,
    Bass,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tuning {
    pub name: &'static str,
    /// Open-string MIDI pitches, string 1 (the highest) first.
    pub strings: Vec<u8>,
    pub frets: u8,
}

impl Tuning {
    pub fn guitar() -> Tuning {
        Tuning { name: "Standard", strings: vec![64, 59, 55, 50, 45, 40], frets: 22 }
    }
    pub fn drop_d() -> Tuning {
        Tuning { name: "Drop D", strings: vec![64, 59, 55, 50, 45, 38], frets: 22 }
    }
    pub fn bass() -> Tuning {
        Tuning { name: "Standard", strings: vec![43, 38, 33, 28], frets: 22 }
    }
    pub fn bass5() -> Tuning {
        Tuning { name: "Five-string", strings: vec![43, 38, 33, 28, 23], frets: 22 }
    }

    /// The usual tuning, or drop D (a five-string bass) when enough notes need the lower string.
    pub fn choose(notes: &[Note], instrument: Instrument) -> Tuning {
        let (plain, low) = match instrument {
            Instrument::Guitar => (Tuning::guitar(), Tuning::drop_d()),
            Instrument::Bass => (Tuning::bass(), Tuning::bass5()),
        };
        let need = notes.iter().filter(|n| n.pitch < plain.lowest() && n.pitch >= low.lowest()).count();
        if need >= 4 && need * 100 >= notes.len() {
            low
        } else {
            plain
        }
    }

    pub fn lowest(&self) -> u8 {
        *self.strings.last().unwrap()
    }
    pub fn highest(&self) -> u8 {
        self.strings[0] + self.frets
    }

    /// A pitch moved by octaves into the instrument's range.
    pub fn fold(&self, mut p: u8) -> u8 {
        while p < self.lowest() {
            p += 12;
        }
        while p > self.highest() {
            p -= 12;
        }
        p
    }
}

/// The song's beats, extended to cover all of it, and its bars.
#[derive(Debug, Clone)]
pub struct Grid {
    /// Beat boundaries in seconds: beat `k` is `beats[k]..beats[k + 1]`.
    pub beats: Vec<f64>,
    /// First beat of each bar; the last bar ends with the last beat.
    pub bars: Vec<usize>,
    /// Median beat length in seconds.
    pub step: f64,
}

impl Grid {
    /// From the analysis: `beats` and `downbeats` in seconds, `until` the end of the last note.
    /// Bars before the first downbeat are counted back from it (a short first bar is a pickup);
    /// bars after the last one, and bars much longer than usual (a missed downbeat), are cut
    /// every `beats_per_bar` beats.
    pub fn new(beats: &[f64], downbeats: &[f64], beats_per_bar: Option<u32>, until: f64) -> Grid {
        let mut b: Vec<f64> = beats.iter().copied().filter(|t| t.is_finite()).collect();
        b.sort_by(f64::total_cmp);
        b.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        let step = if b.len() >= 2 {
            let mut d: Vec<f64> = b.windows(2).map(|w| w[1] - w[0]).collect();
            d.sort_by(f64::total_cmp);
            d[d.len() / 2].clamp(0.2, 2.0)
        } else {
            0.5
        };
        if b.is_empty() {
            b.push(0.0);
        }
        let per_bar = beats_per_bar.unwrap_or(4).clamp(1, 12) as usize;
        let found: Vec<usize> = (0..b.len()).filter(|&i| downbeats.iter().any(|d| (d - b[i]).abs() < 0.03)).collect();
        // a stray downbeat inside a bar (bars of 1 + 3 beats in 4/4) is dropped when there is
        // one a whole bar on
        let mut downs = Vec::with_capacity(found.len());
        let mut i = 0;
        while i < found.len() {
            let s = found[i];
            downs.push(s);
            let within = found[i + 1..].iter().take_while(|&&d| d <= s + per_bar);
            i += 1 + within.clone().position(|&d| d == s + per_bar).unwrap_or(0);
        }

        // beats back to the start of the song
        let mut front = Vec::new();
        let mut t = b[0];
        while t > 1e-6 {
            t -= step;
            front.push(t);
        }
        let pre = front.len();
        front.reverse();
        front.extend(b);
        let mut b = front;
        downs.iter_mut().for_each(|d| *d += pre);
        let first = downs.first().copied().unwrap_or(pre);

        let mut bars: Vec<usize> = Vec::new();
        if first > 0 {
            bars.push(0);
        }
        let mut k = first % per_bar;
        if k == 0 {
            k = per_bar;
        }
        while k < first {
            bars.push(k);
            k += per_bar;
        }
        // downbeats, with over-long bars cut up
        if downs.is_empty() {
            downs.push(first);
        }
        for (i, &d) in downs.iter().enumerate() {
            bars.push(d);
            if let Some(&next) = downs.get(i + 1) {
                if next - d > per_bar + per_bar / 2 {
                    let mut s = d + per_bar;
                    while s + per_bar / 2 < next {
                        bars.push(s);
                        s += per_bar;
                    }
                }
            }
        }

        // beats on to the end, then whole bars after the last downbeat
        while *b.last().unwrap() < until {
            b.push(b.last().unwrap() + step);
        }
        let mut last = *bars.last().unwrap();
        while b.len() - 1 > last + per_bar {
            last += per_bar;
            bars.push(last);
        }
        if b.len() - 1 == last && bars.len() > 1 {
            bars.pop();
            last = *bars.last().unwrap();
        }
        while b.len() - 1 < last + per_bar {
            b.push(b.last().unwrap() + step);
        }
        bars.dedup();
        Grid { beats: b, bars, step }
    }

    pub fn n_beats(&self) -> usize {
        self.beats.len() - 1
    }

    pub fn bpm(&self) -> f64 {
        60.0 / self.step
    }

    /// Beats of bar `m`.
    pub fn bar(&self, m: usize) -> std::ops::Range<usize> {
        self.bars[m]..self.bars.get(m + 1).copied().unwrap_or(self.n_beats())
    }

    /// The beat holding `t` and how far into it `t` is (0..1).
    pub fn locate(&self, t: f64) -> (usize, f64) {
        let n = self.n_beats();
        let k = self.beats.partition_point(|&x| x <= t).saturating_sub(1).min(n - 1);
        let f = (t - self.beats[k]) / (self.beats[k + 1] - self.beats[k]);
        (k, f.clamp(0.0, 1.0))
    }

    /// Seconds at a grid tick.
    pub fn time(&self, tick: u64) -> f64 {
        let k = (tick / TICKS_PER_BEAT) as usize;
        if k >= self.n_beats() {
            return *self.beats.last().unwrap();
        }
        let f = (tick % TICKS_PER_BEAT) as f64 / TICKS_PER_BEAT as f64;
        self.beats[k] + f * (self.beats[k + 1] - self.beats[k])
    }
}

/// One note on the neck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Fretted {
    /// 1 = the highest string.
    pub string: u8,
    pub fret: u8,
}

/// Notes struck together, held for `len` ticks.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub tick: u64,
    pub len: u64,
    /// By string, highest first.
    pub notes: Vec<Fretted>,
}

/// A tab note in seconds, for drawing.
#[derive(Debug, Clone, serde::Serialize)]
pub struct TabNote {
    pub start: f64,
    pub end: f64,
    pub string: u8,
    pub fret: u8,
}

#[derive(Debug, Clone)]
pub struct Tab {
    pub instrument: Instrument,
    pub tuning: Tuning,
    /// How each beat is divided: 4 (sixteenths) or 3 (eighth-note triplets).
    pub subs: Vec<u8>,
    pub events: Vec<Event>,
    /// Notes left out because their chord had no playable shape with them.
    pub dropped: usize,
}

struct Group {
    tick: u64,
    end: u64,
    /// First onset, seconds.
    onset: f64,
    /// (pitch, amplitude)
    pitches: Vec<(u8, f32)>,
}

impl Tab {
    pub fn new(notes: &[Note], grid: &Grid, instrument: Instrument, tuning: Tuning) -> Tab {
        Tab::with_cost(notes, grid, instrument, tuning, &FretCost::default())
    }

    pub fn with_cost(notes: &[Note], grid: &Grid, instrument: Instrument, tuning: Tuning, cost: &FretCost) -> Tab {
        let mut notes: Vec<&Note> = notes.iter().collect();
        notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        let subs = subdivisions(&notes, grid);
        let quant = |t: f64| {
            let (k, f) = grid.locate(t);
            let s = subs[k] as u64;
            k as u64 * TICKS_PER_BEAT + (f * s as f64).round() as u64 * (TICKS_PER_BEAT / s)
        };
        let next = |tick: u64| {
            let k = ((tick / TICKS_PER_BEAT) as usize).min(subs.len() - 1);
            tick + TICKS_PER_BEAT / subs[k] as u64
        };
        let grid_end = grid.n_beats() as u64 * TICKS_PER_BEAT;

        let mut groups: Vec<Group> = Vec::new();
        for n in notes {
            let pitch = tuning.fold(n.pitch);
            let mut tick = quant(n.start);
            if tick >= grid_end {
                continue;
            }
            if let Some(g) = groups.last_mut() {
                if g.tick >= tick {
                    // a fast run squeezed onto one slot: the later note takes the next slot when that
                    // is near enough to where it was played
                    let shifted = next(g.tick);
                    let slot = grid.time(shifted) - grid.time(g.tick);
                    if n.start - g.onset > 0.035 && grid.time(shifted) - n.start <= 0.75 * slot && shifted < grid_end {
                        tick = shifted;
                    } else {
                        let end = quant(n.end).max(next(g.tick));
                        g.end = g.end.max(end);
                        match g.pitches.iter_mut().find(|(p, _)| *p == pitch) {
                            Some(p) => p.1 = p.1.max(n.amplitude),
                            None => g.pitches.push((pitch, n.amplitude)),
                        }
                        continue;
                    }
                }
            }
            let end = quant(n.end).max(next(tick)).min(grid_end);
            groups.push(Group { tick, end, onset: n.start, pitches: vec![(pitch, n.amplitude)] });
        }

        let (shapes, dropped) = fret(&groups, grid, &tuning, cost);
        let events = groups
            .iter()
            .enumerate()
            .zip(shapes)
            .map(|((i, g), notes)| {
                let stop = groups.get(i + 1).map_or(g.end, |n| g.end.min(n.tick));
                Event { tick: g.tick, len: stop - g.tick, notes }
            })
            .collect();
        Tab { instrument, tuning, subs, events, dropped }
    }

    pub fn notes(&self, grid: &Grid) -> Vec<TabNote> {
        let mut out = Vec::new();
        for e in &self.events {
            let (start, end) = (grid.time(e.tick), grid.time(e.tick + e.len));
            out.extend(e.notes.iter().map(|f| TabNote { start, end, string: f.string, fret: f.fret }));
        }
        out
    }
}

/// Each beat in sixteenths, unless its onsets sit clearly closer to eighth-note triplets.
fn subdivisions(notes: &[&Note], grid: &Grid) -> Vec<u8> {
    let n = grid.n_beats();
    let mut fracs: Vec<Vec<f64>> = vec![Vec::new(); n];
    let mut last = f64::NEG_INFINITY;
    for note in notes {
        // a chord's notes count once
        if note.start - last < 0.03 {
            continue;
        }
        last = note.start;
        let (k, f) = grid.locate(note.start);
        if (f * 4.0).round() < 4.0 {
            fracs[k].push(f);
        }
    }
    let err = |f: &[f64], s: f64| f.iter().map(|x| (x * s - (x * s).round()).abs() / s).sum::<f64>();
    fracs.iter().map(|f| if f.len() >= 2 && err(f, 3.0) < 0.4 * err(f, 4.0) { 3 } else { 4 }).collect()
}

#[derive(Debug, Clone)]
struct Shape {
    notes: Vec<Fretted>,
    cost: f64,
    /// Mean fretted fret; `None` when all strings are open.
    pos: Option<f64>,
}

const MAX_SPAN: u8 = 4;
const MAX_SHAPES: usize = 64;

/// What the shortest path over shapes weighs. The defaults were tuned on GuitarSet, where the
/// string each note was played on is known (`prisjam tab-eval`, tools/model-lab/guitarset_tabs.py):
/// fret height barely counts, the hand sits in a four-fret box and pays for moving it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FretCost {
    /// Per fret of every fretted note: low positions are preferred.
    pub fret: f64,
    /// Per fret of stretch beyond 2 within a shape.
    pub span: f64,
    /// Per string skipped inside a chord.
    pub skip: f64,
    /// Per open string.
    pub open: f64,
    /// Per fret the hand moves between shapes...
    pub shift: f64,
    /// ...plus this per fret beyond `reach`.
    pub jump: f64,
    pub reach: f64,
    /// Moves after a rest of half a second or more cost this fraction.
    pub rest: f64,
    /// Frets the hand covers above the index finger without moving (0: the hand is wherever
    /// the shape's mean fret is).
    pub width: f64,
}

impl Default for FretCost {
    fn default() -> Self {
        // tuned on GuitarSet players 00-03, checked on 04-05 (69.8% of notes on the guitarist's
        // string there, against 57.7% before tuning and 41.9% for "lowest fret")
        FretCost {
            fret: 0.0013,
            span: 0.7,
            skip: 0.5,
            open: 0.025,
            shift: 0.3,
            jump: 1.0,
            reach: 2.0,
            rest: 0.5,
            width: 3.0,
        }
    }
}

/// Playable shapes of one chord, cheapest first.
fn shapes(pitches: &[u8], tuning: &Tuning, k: &FretCost) -> Vec<Shape> {
    fn go(i: usize, pitches: &[u8], tuning: &Tuning, k: &FretCost, used: &mut Vec<Fretted>, out: &mut Vec<Shape>) {
        if i == pitches.len() {
            let fretted: Vec<u8> = used.iter().map(|f| f.fret).filter(|&f| f > 0).collect();
            let span = fretted.iter().max().unwrap_or(&0) - fretted.iter().min().unwrap_or(&0);
            let lo = used.iter().map(|f| f.string).min().unwrap();
            let hi = used.iter().map(|f| f.string).max().unwrap();
            let skipped = (hi - lo + 1) as usize - used.len();
            let cost = k.fret * fretted.iter().map(|&f| f as f64).sum::<f64>()
                + k.span * span.saturating_sub(2) as f64
                + k.skip * skipped as f64
                + k.open * (used.len() - fretted.len()) as f64;
            let pos =
                (!fretted.is_empty()).then(|| fretted.iter().map(|&f| f as f64).sum::<f64>() / fretted.len() as f64);
            let mut notes = used.clone();
            notes.sort_by_key(|f| f.string);
            out.push(Shape { notes, cost, pos });
            return;
        }
        for (s, &open) in tuning.strings.iter().enumerate() {
            let string = s as u8 + 1;
            if pitches[i] < open || pitches[i] - open > tuning.frets || used.iter().any(|f| f.string == string) {
                continue;
            }
            let fret = pitches[i] - open;
            if fret > 0 {
                let (mut lo, mut hi) = (fret, fret);
                for f in used.iter().filter(|f| f.fret > 0) {
                    lo = lo.min(f.fret);
                    hi = hi.max(f.fret);
                }
                if hi - lo > MAX_SPAN {
                    continue;
                }
            }
            used.push(Fretted { string, fret });
            go(i + 1, pitches, tuning, k, used, out);
            used.pop();
        }
    }
    let mut out = Vec::new();
    go(0, pitches, tuning, k, &mut Vec::new(), &mut out);
    out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    out.truncate(MAX_SHAPES);
    out
}

/// Each shape once per place the index finger can be while the hand covers all its fretted
/// notes (frets `pos..=pos + width`).
fn hand_positions(shapes: Vec<Shape>, width: f64) -> Vec<Shape> {
    let mut out = Vec::new();
    for s in shapes {
        let fretted = s.notes.iter().filter(|f| f.fret > 0).map(|f| f.fret as f64);
        let (lo, hi) = fretted.fold((f64::INFINITY, 0.0f64), |(lo, hi), f| (lo.min(f), hi.max(f)));
        if !lo.is_finite() {
            out.push(s);
            continue;
        }
        let first = (hi - width).max(1.0).min(lo);
        let mut p = first;
        while p <= lo {
            out.push(Shape { pos: Some(p), ..s.clone() });
            p += 1.0;
        }
    }
    out
}

/// Cost of moving the hand between two shapes.
fn shift(from: Option<f64>, to: Option<f64>, k: &FretCost) -> f64 {
    match (from, to) {
        (Some(a), Some(b)) => {
            let d = (a - b).abs();
            k.shift * d + k.jump * (d - k.reach).max(0.0)
        }
        _ => 0.0,
    }
}

/// A shape per group, along the cheapest path; returns the notes and how many were left out.
fn fret(groups: &[Group], grid: &Grid, tuning: &Tuning, k: &FretCost) -> (Vec<Vec<Fretted>>, usize) {
    let mut dropped = 0;
    let options: Vec<Vec<Shape>> = groups
        .iter()
        .map(|g| {
            // loudest first, as many as there are strings; then drop the quietest until a shape fits
            let mut ps = g.pitches.clone();
            ps.sort_by(|a, b| b.1.total_cmp(&a.1));
            dropped += ps.len().saturating_sub(tuning.strings.len());
            ps.truncate(tuning.strings.len());
            loop {
                let pitches: Vec<u8> = ps.iter().map(|p| p.0).collect();
                let s = shapes(&pitches, tuning, k);
                if !s.is_empty() || ps.len() <= 1 {
                    return if k.width > 0.0 { hand_positions(s, k.width) } else { s };
                }
                ps.pop();
                dropped += 1;
            }
        })
        .collect();

    // Viterbi; a shape with only open strings leaves the hand where it was
    let mut cost: Vec<f64> = options[0].iter().map(|s| s.cost).collect();
    let mut hand: Vec<Option<f64>> = options[0].iter().map(|s| s.pos).collect();
    let mut back: Vec<Vec<usize>> = vec![vec![0; options[0].len()]];
    for i in 1..groups.len() {
        let gap = grid.time(groups[i].tick) - grid.time(groups[i - 1].end.min(groups[i].tick));
        let w = if gap >= 0.5 { k.rest } else { 1.0 };
        let (mut c2, mut h2, mut b2) = (Vec::new(), Vec::new(), Vec::new());
        for s in &options[i] {
            let mut best = (f64::INFINITY, 0);
            for (p, (&c, &h)) in cost.iter().zip(&hand).enumerate() {
                let v = c + w * shift(h, s.pos, k);
                if v < best.0 {
                    best = (v, p);
                }
            }
            if cost.is_empty() {
                best = (0.0, 0);
            }
            c2.push(best.0 + s.cost);
            h2.push(s.pos.or(hand.get(best.1).copied().flatten()));
            b2.push(best.1);
        }
        cost = c2;
        hand = h2;
        back.push(b2);
    }
    let mut pick = cost.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(i, _)| i);
    let mut out = vec![Vec::new(); groups.len()];
    for i in (0..groups.len()).rev() {
        if let Some(s) = options[i].get(pick) {
            out[i] = s.notes.clone();
        }
        pick = back[i].get(pick).copied().unwrap_or(0);
    }
    (out, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: f64, end: f64, pitch: u8) -> Note {
        Note { start, end, pitch, amplitude: 0.5, bends: None }
    }

    fn grid(beats: usize) -> Grid {
        let b: Vec<f64> = (0..beats).map(|i| i as f64 * 0.5).collect();
        let d: Vec<f64> = b.iter().step_by(4).copied().collect();
        Grid::new(&b, &d, Some(4), 0.0)
    }

    #[test]
    fn open_c_chord() {
        let s = shapes(&[64, 60, 55, 52, 48], &Tuning::guitar(), &FretCost::default());
        let frets: Vec<(u8, u8)> = s[0].notes.iter().map(|f| (f.string, f.fret)).collect();
        assert_eq!(frets, vec![(1, 0), (2, 1), (3, 0), (4, 2), (5, 3)]);
    }

    #[test]
    fn low_run_stays_in_one_position() {
        let g = grid(16);
        let notes: Vec<Note> = [40, 43, 45, 47, 50, 52]
            .iter()
            .enumerate()
            .map(|(i, &p)| note(i as f64 * 0.25, i as f64 * 0.25 + 0.2, p))
            .collect();
        let tab = Tab::new(&notes, &g, Instrument::Guitar, Tuning::guitar());
        assert_eq!(tab.events.len(), 6);
        // one hand position: the fretted notes within four frets
        let fretted: Vec<u8> = tab.events.iter().map(|e| e.notes[0].fret).filter(|&f| f > 0).collect();
        assert!(fretted.iter().max().unwrap() - fretted.iter().min().unwrap() <= 3, "{:?}", tab.events);
        let ticks: Vec<u64> = tab.events.iter().map(|e| e.tick).collect();
        assert_eq!(ticks, vec![0, 6, 12, 18, 24, 30]);
    }

    #[test]
    fn triplets_and_sixteenths() {
        let g = grid(8);
        let notes = vec![
            note(0.0, 0.1, 60),
            note(0.5 / 3.0, 0.3, 62),
            note(1.0 / 3.0, 0.45, 64),
            note(0.5, 0.6, 65),
            note(0.625, 0.7, 67),
        ];
        let tab = Tab::new(&notes, &g, Instrument::Guitar, Tuning::guitar());
        assert_eq!(&tab.subs[..2], &[3, 4]);
        let ticks: Vec<(u64, u64)> = tab.events.iter().map(|e| (e.tick, e.len)).collect();
        assert_eq!(ticks, vec![(0, 4), (4, 4), (8, 4), (12, 3), (15, 3)]);
    }

    #[test]
    fn grid_pickup_and_tail() {
        // beats from 1.0 s, first downbeat at 2.0 s: two beats counted back to 0, a two-beat pickup
        let b: Vec<f64> = (0..10).map(|i| 1.0 + i as f64 * 0.5).collect();
        let g = Grid::new(&b, &[2.0, 4.0], Some(4), 7.0);
        assert_eq!(g.beats[0], 0.0);
        assert_eq!(g.bars[..3], [0, 4, 8]);
        assert_eq!(g.bar(0), 0..4);
        let last = g.bars.len() - 1;
        assert_eq!(g.bar(last).len(), 4);
        assert!(*g.beats.last().unwrap() >= 7.0);
    }

    #[test]
    fn stray_downbeats() {
        let b: Vec<f64> = (0..21).map(|i| i as f64 * 0.5).collect();
        // bars of 4, then 1 + 3, then 2 + 2, then a real 3
        let d: Vec<f64> = [0, 4, 5, 8, 10, 12, 15].iter().map(|&i| b[i]).collect();
        let g = Grid::new(&b, &d, Some(4), 0.0);
        assert_eq!(g.bars[..5], [0, 4, 8, 12, 15]);
    }

    #[test]
    fn drop_d_when_needed() {
        let notes: Vec<Note> = (0..10).map(|i| note(i as f64, i as f64 + 0.5, 38)).collect();
        assert_eq!(Tuning::choose(&notes, Instrument::Guitar).name, "Drop D");
        assert_eq!(Tuning::choose(&notes[..2], Instrument::Guitar).name, "Standard");
        assert_eq!(Tuning::guitar().fold(30), 42);
    }
}
