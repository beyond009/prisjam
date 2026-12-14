//! Tablature from transcribed notes. The notes are placed on a grid of the song's own beats (each
//! beat in sixteenths, or in eighth-note triplets where those fit its onsets better), notes that
//! start together become chords, and every chord gets a string and fret per note from a shortest
//! path over its playable shapes: low frets, small stretches and small hand moves cost least.
//! `gp5` writes the result as a Guitar Pro 5 file.

use crate::notes::Note;

/// Grid ticks per beat: sixteenths (3 ticks) and eighth-note triplets (4 ticks) both land on whole ticks.
pub const TICKS_PER_BEAT: u64 = 12;

pub use score::Instrument;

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
        Tuning::tuned(Instrument::Guitar, Tuned::STANDARD)
    }
    pub fn bass() -> Tuning {
        Tuning::tuned(Instrument::Bass, Tuned::STANDARD)
    }

    /// Standard tuning (guitar EADGBE, bass EADG) moved as the band tuned.
    pub fn tuned(instrument: Instrument, t: Tuned) -> Tuning {
        let mut strings = match instrument {
            // drums have no tuning; never asked for
            Instrument::Guitar | Instrument::Drums => vec![64, 59, 55, 50, 45, 40],
            Instrument::Bass => vec![43, 38, 33, 28],
        };
        for s in &mut strings {
            *s -= t.down;
        }
        if t.drop {
            *strings.last_mut().unwrap() -= 2;
        }
        Tuning { name: t.name(), strings, frets: 22 }
    }

    /// A stem's tuning in the song's tuning `t`: a bass gets a low B string (moved likewise) when
    /// enough of its notes are below its lowest string.
    pub fn for_stem(notes: &[Note], instrument: Instrument, t: Tuned) -> Tuning {
        let mut tuning = Tuning::tuned(instrument, t);
        if instrument == Instrument::Bass {
            let low = tuning.lowest() - 5;
            let need = notes.iter().filter(|n| n.pitch < tuning.lowest() && n.pitch >= low).count();
            if need >= 4 && need * 100 >= notes.len() {
                tuning.strings.push(low);
            }
        }
        tuning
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

/// How a band tuned: semitones down from standard, and the lowest string a whole step lower still
/// (drop tunings). Guitars and bass are taken to be tuned alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tuned {
    pub down: u8,
    pub drop: bool,
}

impl Tuned {
    pub const STANDARD: Tuned = Tuned { down: 0, drop: false };

    pub fn name(self) -> &'static str {
        match (self.down, self.drop) {
            (0, false) => "Standard",
            (1, false) => "Eb Standard",
            (2, false) => "D Standard",
            (3, false) => "C# Standard",
            (4, false) => "C Standard",
            (0, true) => "Drop D",
            (1, true) => "Drop C#",
            (2, true) => "Drop C",
            (3, true) => "Drop B",
            _ => "Custom",
        }
    }

    /// The tuning a song was played in, from the notes of its guitars and of its bass (either may
    /// be empty). Notes below standard tuning's low strings are the evidence:
    ///  - the bass's lowest common note under its low E (28), E-flat (27) giving Eb Standard and
    ///    D (26) down to B (23) the drop tunings, unless the guitars' own lowest common note is
    ///    well above the string that would make (a five-string bass in standard tuning); without
    ///    low guitar notes at all, only E-flat and D count;
    ///  - otherwise a guitar note under its low E (40) that is common (1% of the notes) and more
    ///    common than the E itself (the bass bleeding into the guitar stem gives a few).
    ///
    /// On 21 recordings with published tabs (tools/score-eval tuning set: 10 standard, 6 Eb,
    /// 3 Drop D, 2 D Standard, 1 Drop C#) the lowest string came out right for 19 and no standard
    /// song moved. D Standard and Drop D have the same low string and the notes can't tell them
    /// apart; Drop D, the commoner, is given.
    pub fn detect(guitar: &[Note], bass: &[Note]) -> Tuned {
        fn lowest_common(notes: &[Note], lo: u8, hi: u8, share: f64) -> Option<u8> {
            (lo..=hi).find(|&p| {
                let n = notes.iter().filter(|x| x.pitch == p).count();
                n >= 3 && n as f64 >= share * notes.len() as f64
            })
        }
        let share =
            |notes: &[Note], p: u8| notes.iter().filter(|x| x.pitch == p).count() as f64 / notes.len().max(1) as f64;
        let from_low = |low: u8| match low {
            39 => Tuned { down: 1, drop: false },
            l => Tuned { down: 38 - l, drop: true },
        };
        let gl = lowest_common(guitar, 35, 40, 0.004);
        if let Some(bl) = lowest_common(bass, 23, 27, 0.005) {
            if gl.map_or(bl >= 26, |g| g <= bl + 13) {
                return from_low(bl + 12);
            }
        }
        match gl {
            Some(g) if g < 40 && share(guitar, g) >= 0.01 && share(guitar, g) > share(guitar, 40) => from_low(g),
            _ => Tuned::STANDARD,
        }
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
        Grid::with_bar_cost(beats, downbeats, beats_per_bar, until, &BarCost::default())
    }

    pub fn with_bar_cost(
        beats: &[f64],
        downbeats: &[f64],
        beats_per_bar: Option<u32>,
        until: f64,
        bar_cost: &BarCost,
    ) -> Grid {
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
        let tracked = b.len();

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
        let mut down = vec![false; b.len()];
        found.iter().for_each(|&d| down[d + pre] = true);
        let mut bars = if found.is_empty() {
            // no downbeats at all: bars from the first beat the tracker found
            let mut v: Vec<usize> = (0..=pre).rev().step_by(per_bar).collect();
            v.reverse();
            if v[0] > 0 {
                v.insert(0, 0);
            }
            let mut k = pre + per_bar;
            while k < b.len() {
                v.push(k);
                k += per_bar;
            }
            v
        } else {
            bar_starts(&down, pre..pre + tracked, per_bar, bar_cost)
        };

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

    /// Seconds from beat `k` to the next.
    pub fn beat_len(&self, k: usize) -> f64 {
        self.beats[k + 1] - self.beats[k]
    }

    /// The tick nearest `t`, on the finest grid (twelfths of a beat).
    pub fn tick_at(&self, t: f64) -> u64 {
        let (k, f) = self.locate(t);
        k as u64 * TICKS_PER_BEAT + (f * TICKS_PER_BEAT as f64).round() as u64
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

/// What bar lines cost, for `bar_starts`.
#[derive(Debug, Clone)]
pub struct BarCost {
    /// A bar of another length than the meter's, plus `per_beat` for each beat it is off (so a
    /// phase moved by a beat reads as one bar of 5 rather than one of 1).
    pub odd: f64,
    pub per_beat: f64,
    /// A downbeat the tracker found that is not made a bar line, and a bar line where it found
    /// none.
    pub miss: f64,
    pub extra: f64,
}

impl Default for BarCost {
    fn default() -> Self {
        BarCost { odd: 3.0, per_beat: 0.25, miss: 1.0, extra: 1.0 }
    }
}

/// Bar lines as beat indices: the cheapest sequence of bars, each `per_bar` beats long unless
/// the downbeats found (`down`, per beat) show over a few bars that the phase has moved. The
/// tracker's downbeats only count over `tracked` beats; before and after them bars just run on.
/// (Taking every downbeat found at its word gives a bar of one or two beats wherever it finds a
/// stray one, and shifts all the bars after it.)
pub fn bar_starts(down: &[bool], tracked: std::ops::Range<usize>, per_bar: usize, k: &BarCost) -> Vec<usize> {
    let n = down.len();
    // state: beats into the bar, up to two beats past the meter's length
    let states = per_bar + 2;
    let emit = |i: usize, s: usize| -> f64 {
        if !tracked.contains(&i) {
            return 0.0;
        }
        match (s == 0, down[i]) {
            (true, false) => k.extra,
            (false, true) => k.miss,
            _ => 0.0,
        }
    };
    let mut cost: Vec<f64> = (0..states).map(|s| emit(0, s)).collect();
    let mut from = vec![vec![0usize; states]; n];
    for (i, back) in from.iter_mut().enumerate().skip(1) {
        let mut next = vec![f64::INFINITY; states];
        for (s, &c) in cost.iter().enumerate() {
            if !c.is_finite() {
                continue;
            }
            // on in the bar
            if s + 1 < states {
                let c2 = c + if s + 1 == per_bar {
                    k.odd + k.per_beat
                } else if s + 1 > per_bar {
                    k.per_beat
                } else {
                    0.0
                };
                if c2 < next[s + 1] {
                    next[s + 1] = c2;
                    back[s + 1] = s;
                }
            }
            // a new bar (a long one paid on the way)
            let c2 = c + if s + 1 < per_bar { k.odd + k.per_beat * (per_bar - s - 1) as f64 } else { 0.0 };
            if c2 < next[0] {
                next[0] = c2;
                back[0] = s;
            }
        }
        for (s, c) in next.iter_mut().enumerate() {
            *c += emit(i, s);
        }
        cost = next;
    }
    // the last bar may be cut short by the song's end: no cost for where it stops
    let mut s = (0..states).min_by(|&a, &b| cost[a].total_cmp(&cost[b])).unwrap();
    let mut starts = Vec::new();
    for i in (0..n).rev() {
        if s == 0 {
            starts.push(i);
        }
        if i > 0 {
            s = from[i][s];
        }
    }
    starts.reverse();
    if starts.first() != Some(&0) {
        // the beats before the first bar line: a pickup
        starts.insert(0, 0);
    }
    starts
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
        Tab::with_costs(notes, grid, instrument, tuning, cost, &RhythmCost::default())
    }

    pub fn with_costs(
        notes: &[Note],
        grid: &Grid,
        instrument: Instrument,
        tuning: Tuning,
        cost: &FretCost,
        rhythm: &RhythmCost,
    ) -> Tab {
        let mut notes: Vec<&Note> = notes.iter().collect();
        notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        let subs = subdivisions(&notes, grid, rhythm);
        let quant = |t: f64| {
            let (k, f) = grid.locate(t);
            k as u64 * TICKS_PER_BEAT + place(f, grid.beat_len(k), subs[k] == 3, rhythm).0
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
                // held on to the next note unless there's a real pause before it: tab is read
                // for where notes start, and a note let go a little early shouldn't add a rest
                let stop =
                    groups.get(i + 1).map_or(g.end, |n| if n.tick <= g.end + rhythm.legato { n.tick } else { g.end });
                Event { tick: g.tick, len: stop - g.tick, notes }
            })
            .collect();
        Tab { instrument, tuning, subs, events, dropped }
    }

    /// A drum part on the grid: hits placed as onsets are (same `RhythmCost`), those that land
    /// on one slot struck together, each note's `fret` its General MIDI key. Drums aren't held:
    /// a hit lasts until the next unless a pause longer than `legato` follows.
    pub fn drums(hits: &[crate::drums::Hit], grid: &Grid, rhythm: &RhythmCost) -> Tab {
        let notes: Vec<Note> = hits
            .iter()
            .map(|h| Note { start: h.time, end: h.time + 0.05, pitch: h.key, amplitude: h.strength, bends: None })
            .collect();
        let mut sorted: Vec<&Note> = notes.iter().collect();
        sorted.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        let subs = subdivisions(&sorted, grid, rhythm);
        let grid_end = grid.n_beats() as u64 * TICKS_PER_BEAT;
        let mut slots: Vec<(u64, Vec<u8>)> = Vec::new();
        for n in sorted {
            let (k, f) = grid.locate(n.start);
            let tick = k as u64 * TICKS_PER_BEAT + place(f, grid.beat_len(k), subs[k] == 3, rhythm).0;
            if tick >= grid_end {
                continue;
            }
            match slots.last_mut() {
                // a flam or a double hit on one slot is written once
                Some((t, keys)) if *t == tick => {
                    if !keys.contains(&n.pitch) {
                        keys.push(n.pitch);
                    }
                }
                _ => slots.push((tick, vec![n.pitch])),
            }
        }
        let events = slots
            .iter()
            .enumerate()
            .map(|(i, (tick, keys))| {
                let k = ((tick / TICKS_PER_BEAT) as usize).min(subs.len() - 1);
                let own = TICKS_PER_BEAT / subs[k] as u64;
                let stop =
                    slots
                        .get(i + 1)
                        .map_or(tick + own, |(n, _)| if *n <= tick + own + rhythm.legato { *n } else { tick + own });
                let mut keys = keys.clone();
                keys.sort_unstable();
                let notes =
                    keys.iter().enumerate().map(|(s, &key)| Fretted { string: s as u8 + 1, fret: key }).collect();
                Event { tick: *tick, len: stop.min(grid_end) - tick, notes }
            })
            .collect();
        Tab {
            instrument: Instrument::Drums,
            tuning: Tuning { name: "Drums", strings: Vec::new(), frets: 0 },
            subs,
            events,
            dropped: 0,
        }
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

/// How onsets are put on the beat grid. Each goes to the position that best trades how far it is
/// from it, in seconds, against how fine the position is: on the beat costs nothing, the off-beat
/// eighth a little, sixteenths and triplets more. So an onset takes a fine position only when it
/// is clearly nearer to it than timing wobble explains, and fast songs, where a sixteenth is a
/// few tens of milliseconds, read in eighths.
#[derive(Debug, Clone)]
pub struct RhythmCost {
    /// Timing wobble, seconds: an onset this far from a position costs 1 (the cost grows with
    /// the square).
    pub sigma: f64,
    /// Cost of an onset on the off-beat eighth...
    pub eighth: f64,
    /// ...on the second or fourth sixteenth...
    pub sixteenth: f64,
    /// ...on a triplet eighth.
    pub triplet: f64,
    /// A beat is in triplets when they are cheaper for it, and cheaper by this much over the
    /// beats around it, `feel_beats` either side.
    pub triplet_beat: f64,
    pub feel_beats: usize,
    /// A note is written held until the next one when that starts at most this many ticks after
    /// it ends; only longer gaps become rests.
    pub legato: u64,
}

impl Default for RhythmCost {
    fn default() -> Self {
        // tuned on GuitarSet players 00-03 with `prisjam rhythm-eval`, checked on 04-05
        RhythmCost {
            sigma: 0.02,
            eighth: 0.5,
            sixteenth: 2.0,
            triplet: 2.0,
            triplet_beat: 0.0,
            feel_beats: 4,
            legato: TICKS_PER_BEAT,
        }
    }
}

/// Where in its beat an onset `f` (0..1 of the beat, `len` seconds long) goes: ticks from the
/// beat's start (12 = the next beat), and what that costs.
fn place(f: f64, len: f64, triplet: bool, k: &RhythmCost) -> (u64, f64) {
    let straight = [(0, 0.0), (3, k.sixteenth), (6, k.eighth), (9, k.sixteenth), (12, 0.0)];
    let triplets = [(0, 0.0), (4, k.triplet), (8, k.triplet), (12, 0.0)];
    let options: &[(u64, f64)] = if triplet { &triplets } else { &straight };
    options
        .iter()
        .map(|&(tick, prior)| {
            let off = (f - tick as f64 / TICKS_PER_BEAT as f64) * len / k.sigma;
            (tick, off * off + prior)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
}

/// Each beat in sixteenths (4), or in eighth-note triplets (3) where its onsets cost less so and
/// so do the beats around it: triplets are a feel that lasts (swing, a shuffle, a fill), and one
/// note a little late among straight eighths is not one.
fn subdivisions(notes: &[&Note], grid: &Grid, k: &RhythmCost) -> Vec<u8> {
    let n = grid.n_beats();
    let mut fracs: Vec<Vec<f64>> = vec![Vec::new(); n];
    let mut last = f64::NEG_INFINITY;
    for note in notes {
        // a chord's notes count once
        if note.start - last < 0.03 {
            continue;
        }
        last = note.start;
        let (b, f) = grid.locate(note.start);
        fracs[b].push(f);
    }
    // how much cheaper triplets are than straight, per beat
    let gain: Vec<f64> = fracs
        .iter()
        .enumerate()
        .map(|(b, fs)| {
            let len = grid.beat_len(b);
            let cost = |triplet| fs.iter().map(|&f| place(f, len, triplet, k).1).sum::<f64>();
            cost(false) - cost(true)
        })
        .collect();
    (0..n)
        .map(|b| {
            let around: f64 = gain[b.saturating_sub(k.feel_beats)..(b + k.feel_beats + 1).min(n)].iter().sum();
            if gain[b] > 0.0 && around > k.triplet_beat {
                3
            } else {
                4
            }
        })
        .collect()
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
    if groups.is_empty() {
        return (Vec::new(), 0); // a stem with no notes: an empty tab
    }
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
    fn drum_groove_on_the_grid() {
        use crate::drums::Hit;
        let g = grid(8);
        let hit = |time: f64, key: u8| Hit { time, class: 0, key, strength: 0.8 };
        // eighth-note hi-hats a little off the grid, kick on 1 and 3, snare on 2 and 4, a flam
        let mut hits = Vec::new();
        for i in 0..8 {
            hits.push(hit(i as f64 * 0.25 + 0.012, 42));
        }
        hits.extend([hit(0.0, 36), hit(0.5, 38), hit(0.515, 38), hit(1.0, 36), hit(1.49, 38)]);
        hits.sort_by(|a, b| a.time.total_cmp(&b.time));
        let tab = Tab::drums(&hits, &g, &RhythmCost::default());
        let at: Vec<(u64, Vec<u8>)> =
            tab.events.iter().map(|e| (e.tick, e.notes.iter().map(|n| n.fret).collect())).collect();
        let half = TICKS_PER_BEAT / 2;
        assert_eq!(
            at,
            vec![
                (0, vec![36, 42]),
                (half, vec![42]),
                (2 * half, vec![38, 42]),
                (3 * half, vec![42]),
                (4 * half, vec![36, 42]),
                (5 * half, vec![42]),
                (6 * half, vec![38, 42]),
                (7 * half, vec![42]),
            ]
        );
        // each hit lasts to the next; the last only its own slot
        assert!(tab.events.windows(2).all(|w| w[0].tick + w[0].len == w[1].tick));
        assert_eq!(tab.events.last().unwrap().len, TICKS_PER_BEAT / 4);
        let score = crate::gp5::to_score(&crate::gp5::Song {
            title: "",
            artist: "",
            grid: &g,
            tracks: vec![crate::gp5::Track { name: "Drums", tab: &tab, program: 0 }],
            sections: Vec::new(),
            chords: Vec::new(),
        });
        assert!(score.tracks.is_empty());
        assert_eq!(score.drums.len(), 1);
        assert!(score.drums[0].bars[0].beats.iter().all(|b| b.notes.iter().all(|n| !n.tie)));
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
        // bars of 4 with stray downbeats at 5 and 10, then a 3 that the next bar confirms
        let d: Vec<f64> = [0, 4, 5, 8, 10, 12, 15, 19].iter().map(|&i| b[i]).collect();
        let g = Grid::new(&b, &d, Some(4), 0.0);
        assert_eq!(g.bars[..6], [0, 4, 8, 12, 15, 19]);
        // one stray downbeat alone moves nothing
        let d: Vec<f64> = [0, 4, 8, 11, 16].iter().map(|&i| b[i]).collect();
        let g = Grid::new(&b, &d, Some(4), 0.0);
        assert_eq!(g.bars[..5], [0, 4, 8, 12, 16]);
    }

    #[test]
    fn no_notes_is_an_empty_tab() {
        let g = grid(8);
        let tab = Tab::new(&[], &g, Instrument::Bass, Tuning::bass());
        assert!(tab.events.is_empty() && tab.notes(&g).is_empty());
        assert_eq!(tab.subs.len(), g.n_beats());
    }

    #[test]
    fn tuning_from_the_lowest_notes() {
        // `count` notes at each pitch
        let notes = |spec: &[(u8, usize)]| -> Vec<Note> {
            spec.iter().flat_map(|&(p, count)| (0..count).map(move |i| note(i as f64, i as f64 + 0.5, p))).collect()
        };
        let riff = notes(&[(45, 300), (52, 300), (57, 200)]);
        let with = |extra: &[(u8, usize)]| [riff.clone(), notes(extra)].concat();
        let detect = |g: &[Note], b: &[Note]| Tuned::detect(g, b).name();

        assert_eq!(detect(&with(&[(40, 50)]), &notes(&[(28, 40), (33, 60)])), "Standard");
        // the bass under its low E: half a step down; D, and the guitar there too: drop D
        assert_eq!(detect(&with(&[(39, 20)]), &notes(&[(27, 10), (32, 90)])), "Eb Standard");
        assert_eq!(detect(&with(&[(38, 30)]), &notes(&[(26, 20), (33, 80)])), "Drop D");
        // a five-string bass under a guitar in standard tuning
        assert_eq!(detect(&with(&[(40, 50)]), &notes(&[(23, 20), (28, 80)])), "Standard");
        // no bass: a guitar note under E that is common and more common than E; a few are bleed
        assert_eq!(detect(&with(&[(39, 20)]), &[]), "Eb Standard");
        assert_eq!(detect(&with(&[(38, 20), (40, 60)]), &[]), "Standard");
        assert_eq!(detect(&with(&[(39, 5)]), &[]), "Standard");

        let t = Tuning::tuned(Instrument::Guitar, Tuned { down: 1, drop: true });
        assert_eq!((t.name, t.strings), ("Drop C#", vec![63, 58, 54, 49, 44, 37]));
        let low: Vec<Note> = notes(&[(26, 10), (33, 90)]);
        assert_eq!(Tuning::for_stem(&low, Instrument::Bass, Tuned::STANDARD).strings, [43, 38, 33, 28, 23]);
        assert_eq!(Tuning::guitar().fold(30), 42);
    }
}
