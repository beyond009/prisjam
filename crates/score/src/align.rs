//! Lays a score written elsewhere (a downloaded Guitar Pro file) onto a recording: repeats are
//! written out, then the score's pulses are matched to the recording's beats by the pitch
//! classes sounding in each (dynamic time warping, the score found anywhere inside the
//! recording), and every bar gets the times of the beats it fell on.

use crate::{Bar, MasterBar, Score};
use anyhow::{ensure, Result};

/// A note heard in the recording (transcribed): start and end in seconds, MIDI pitch.
#[derive(Debug, Clone, Copy)]
pub struct Heard {
    pub start: f64,
    pub end: f64,
    pub pitch: u8,
}

/// How a score was laid onto a recording.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fit {
    /// Mean cost along the match, 0 (the same pitch classes everywhere) to 1 (nothing alike).
    pub cost: f64,
    /// Score ticks matched to one recording beat.
    pub pulse: u32,
    /// Where the score starts and ends in the recording, seconds.
    pub start: f64,
    pub end: f64,
}

/// The score with its repeats and alternate endings written out, so it plays straight through.
pub fn unroll(score: &Score) -> Score {
    let order = score.play_order();
    let mut out = score.clone();
    out.bars = order
        .iter()
        .map(|&i| MasterBar {
            repeat_open: false,
            repeat_close: 0,
            alternate: 0,
            times: Vec::new(),
            ..score.bars[i].clone()
        })
        .collect();
    let pairs = out.tracks.iter_mut().zip(&score.tracks).chain(out.drums.iter_mut().zip(&score.drums));
    for (t, src) in pairs {
        t.bars = order.iter().map(|&i| src.bars.get(i).cloned().unwrap_or_else(Bar::default)).collect();
    }
    out
}

const PULSES: [u32; 5] = [960, 480, 1920, 1440, 720];
/// Extra cost of a score pulse without a beat of its own, or a beat without a pulse.
const SKIP: f64 = 0.35;

/// The score (repeats written out) with every bar's beat times in the recording, given the
/// recording's beat times (`beats[k]..beats[k + 1]` is beat `k`) and its transcribed notes.
pub fn align(score: &Score, beats: &[f64], heard: &[Heard]) -> Result<(Score, Fit)> {
    ensure!(beats.len() >= 3, "the recording's beats haven't been found");
    let mut out = unroll(score);
    ensure!(!out.bars.is_empty(), "the score has no bars");
    let starts = bar_starts(&out);
    let total = *starts.last().unwrap();
    ensure!(total > 0, "the score is empty");

    let rec = recording_chroma(beats, heard);
    let mut best: Option<(f64, u32, Path)> = None;
    for &pulse in &PULSES {
        let n = total.div_ceil(pulse) as usize;
        if n < 2 || n > 6 * rec.len() + 8 {
            continue;
        }
        let sc = score_chroma(&out, &starts, pulse, n);
        let (cost, path) = dtw(&sc, &rec);
        if best.as_ref().is_none_or(|b| cost < b.0) {
            best = Some((cost, pulse, path));
        }
    }
    let (cost, pulse, path) = best.ok_or_else(|| anyhow::anyhow!("the score doesn't fit the recording"))?;

    // Anchors (score tick, time) where the match steps on both: a pulse starting on a beat.
    let mut anchors: Vec<(f64, f64)> = Vec::new();
    let mut prev: Option<(usize, usize)> = None;
    for &(i, j) in &path {
        let diag = prev.is_none_or(|(pi, pj)| i == pi + 1 && j == pj + 1);
        if diag {
            let x = (i as u32 * pulse) as f64;
            let t = beats[j];
            if anchors.last().is_none_or(|&(ax, at)| x > ax && t > at) {
                anchors.push((x, t));
            }
        }
        prev = Some((i, j));
    }
    // The end of the last pulse at the end of its beat.
    if let Some(&(i, j)) = path.last() {
        if j + 1 < beats.len() {
            let x = ((i as u32 + 1) * pulse) as f64;
            if anchors.last().is_none_or(|&(ax, at)| x > ax && beats[j + 1] > at) {
                anchors.push((x, beats[j + 1]));
            }
        }
    }
    if anchors.len() < 2 {
        // Too little to go on: the score at the recording's pace from its first beat.
        let step = (beats[beats.len() - 1] - beats[0]) / (beats.len() - 1) as f64;
        anchors = vec![(0.0, beats[0]), (pulse as f64, beats[0] + step)];
    }
    let warp = |x: f64| interpolate(&anchors, x);
    for (b, &s) in out.bars.iter_mut().zip(&starts) {
        let bt = b.beat_ticks();
        b.times = (0..=b.num as u32).map(|k| warp((s + k * bt) as f64)).collect();
        b.tempo = None;
    }
    let mut onsets: Vec<f64> = heard.iter().map(|h| h.start).collect();
    onsets.sort_by(f64::total_cmp);
    refine(&mut out, &onsets, 0.12);
    refine(&mut out, &onsets, 0.05);
    let fit = Fit { cost, pulse, start: out.bars[0].times[0], end: *out.bars.last().unwrap().times.last().unwrap() };
    Ok((out, fit))
}

/// For each track of an anchored score, the stem it plays: each stem (its instrument and its
/// transcribed notes) gets the track whose notes agree with it best (same pitch class starting
/// within 60 ms, both ways), a track at most one stem. Tracks that match nothing get `None`.
pub fn match_stems(score: &Score, stems: &[(String, crate::Instrument, Vec<Heard>)]) -> Vec<Option<String>> {
    let tl = score.timeline();
    let starts: Vec<Vec<(f64, u8)>> = score
        .tracks
        .iter()
        .map(|t| {
            let mut v = Vec::new();
            for p in &tl {
                let mut tick = 0;
                for beat in &t.bars[p.bar].beats {
                    for n in &beat.notes {
                        if !n.tie && !n.dead && n.string >= 1 && (n.string as usize) <= t.strings.len() {
                            v.push((p.time(&score.bars[p.bar], tick), t.pitch(n.string, n.fret) % 12));
                        }
                    }
                    tick += beat.dur.ticks();
                }
            }
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v
        })
        .collect();
    // Share of `a` with a note of the same pitch class in `b` within 60 ms (b sorted by time).
    let share = |a: &[(f64, u8)], b: &[(f64, u8)]| -> f64 {
        if a.is_empty() {
            return 0.0;
        }
        let hit = a
            .iter()
            .filter(|&&(t, pc)| {
                let k = b.partition_point(|x| x.0 < t - 0.06);
                b[k..].iter().take_while(|x| x.0 <= t + 0.06).any(|x| x.1 == pc)
            })
            .count();
        hit as f64 / a.len() as f64
    };
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (si, (_, inst, heard)) in stems.iter().enumerate() {
        let mut h: Vec<(f64, u8)> = heard.iter().map(|n| (n.start, n.pitch % 12)).collect();
        h.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (ti, t) in score.tracks.iter().enumerate() {
            if t.instrument != *inst || starts[ti].is_empty() {
                continue;
            }
            let (p, r) = (share(&starts[ti], &h), share(&h, &starts[ti]));
            let f = if p + r > 0.0 { 2.0 * p * r / (p + r) } else { 0.0 };
            if f > 0.05 {
                pairs.push((f, si, ti));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out = vec![None; score.tracks.len()];
    let mut taken = vec![false; stems.len()];
    for (_, si, ti) in pairs {
        if !taken[si] && out[ti].is_none() {
            taken[si] = true;
            out[ti] = Some(stems[si].0.clone());
        }
    }
    out
}

/// Moves every bar (within `reach` seconds) so its notes start where the recording's do, each
/// bar judged with its neighbours so one bar doesn't wander off on its own.
fn refine(score: &mut Score, onsets: &[f64], reach: f64) {
    if onsets.is_empty() {
        return;
    }
    let tl = score.timeline();
    // Note starts of every bar, as (bar, tick) turned into times on the fly.
    let starts: Vec<Vec<u32>> = (0..score.bars.len())
        .map(|i| {
            let mut v: Vec<u32> = Vec::new();
            for t in &score.tracks {
                let mut tick = 0;
                for beat in &t.bars[i].beats {
                    if beat.notes.iter().any(|n| !n.tie) {
                        v.push(tick);
                    }
                    tick += beat.dur.ticks();
                }
            }
            v.sort();
            v.dedup();
            v
        })
        .collect();
    let near = |t: f64| -> f64 {
        let k = onsets.partition_point(|&o| o < t);
        let d = [k.wrapping_sub(1), k]
            .iter()
            .filter_map(|&i| onsets.get(i))
            .map(|o| (o - t).abs())
            .fold(f64::MAX, f64::min);
        (-(d / 0.025).powi(2)).exp()
    };
    let steps = (reach / 0.005).round() as i32;
    let score_of =
        |i: usize, shift: f64| -> f64 { starts[i].iter().map(|&x| near(tl[i].time(&score.bars[i], x) + shift)).sum() };
    let n = score.bars.len();
    let gain: Vec<Vec<f64>> =
        (0..n).map(|i| (-steps..=steps).map(|k| score_of(i, k as f64 * 0.005)).collect()).collect();
    let shifts: Vec<f64> = (0..n)
        .map(|i| {
            let lo = i.saturating_sub(1);
            let hi = (i + 1).min(n - 1);
            let best = (0..gain[i].len())
                .max_by(|&a, &b| {
                    let f = |k: usize| (lo..=hi).map(|j| gain[j][k] * if j == i { 2.0 } else { 1.0 }).sum::<f64>();
                    f(a).total_cmp(&f(b)).then((b as i32 - steps).abs().cmp(&(a as i32 - steps).abs()))
                })
                .unwrap_or(steps as usize);
            (best as i32 - steps) as f64 * 0.005
        })
        .collect();
    for i in 0..n {
        let s = shifts[i];
        let end = shifts.get(i + 1).copied().unwrap_or(s);
        let b = &mut score.bars[i];
        let last = b.times.len() - 1;
        for (k, t) in b.times.iter_mut().enumerate() {
            *t += if k == last { end } else { s };
        }
    }
    // Keep the times rising.
    let mut prev = f64::MIN;
    for b in &mut score.bars {
        for t in &mut b.times {
            if *t <= prev {
                *t = prev + 1e-3;
            }
            prev = *t;
        }
        prev = b.times[b.times.len() - 1] - 1e-3;
    }
}

/// Tick where each bar starts, then the end of the last.
fn bar_starts(score: &Score) -> Vec<u32> {
    let mut v = Vec::with_capacity(score.bars.len() + 1);
    let mut t = 0;
    for b in &score.bars {
        v.push(t);
        t += b.ticks();
    }
    v.push(t);
    v
}

/// Straight between anchors, carried on past the ends at the nearest slope.
fn interpolate(a: &[(f64, f64)], x: f64) -> f64 {
    let k = match a.iter().position(|&(ax, _)| ax > x) {
        Some(0) => 1,
        Some(k) => k,
        None => a.len() - 1,
    };
    let (x0, t0) = a[k - 1];
    let (x1, t1) = a[k];
    t0 + (x - x0) * (t1 - t0) / (x1 - x0)
}

type Chroma = [f32; 12];
/// (score pulse, recording beat) steps of a match.
type Path = Vec<(usize, usize)>;

fn normalize(v: &mut Chroma) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

/// Pitch classes sounding in each beat, weighted by how long they sound, onsets counted extra.
fn recording_chroma(beats: &[f64], heard: &[Heard]) -> Vec<Chroma> {
    let n = beats.len() - 1;
    let mut out = vec![[0f32; 12]; n];
    for h in heard {
        let pc = (h.pitch % 12) as usize;
        let first = beats.partition_point(|&b| b <= h.start).saturating_sub(1);
        for (k, c) in out.iter_mut().enumerate().skip(first) {
            let (a, b) = (beats[k], beats[k + 1]);
            if a >= h.end {
                break;
            }
            let overlap = (h.end.min(b) - h.start.max(a)).max(0.0) / (b - a).max(1e-6);
            c[pc] += overlap as f32;
            if h.start >= a && h.start < b {
                c[pc] += 0.5;
            }
        }
    }
    out.iter_mut().for_each(normalize);
    out
}

/// The same for every `pulse` ticks of the score, from all its tracks.
fn score_chroma(score: &Score, starts: &[u32], pulse: u32, n: usize) -> Vec<Chroma> {
    let mut out = vec![[0f32; 12]; n];
    for t in &score.tracks {
        // Notes still sounding on each string: (pitch class, start tick).
        for (bar, &s) in t.bars.iter().zip(starts) {
            let mut tick = s;
            for beat in &bar.beats {
                let d = beat.dur.ticks();
                for note in &beat.notes {
                    if note.dead || note.string as usize > t.strings.len() || note.string == 0 {
                        continue;
                    }
                    let pc = (t.pitch(note.string, note.fret) % 12) as usize;
                    let (a, b) = (tick, tick + d);
                    let mut p = (a / pulse) as usize;
                    while p < n && (p as u32 * pulse) < b {
                        let (pa, pb) = (p as u32 * pulse, (p as u32 + 1) * pulse);
                        let overlap = (b.min(pb) - a.max(pa)) as f32 / pulse as f32;
                        out[p][pc] += overlap;
                        if !note.tie && a >= pa && a < pb {
                            out[p][pc] += 0.5;
                        }
                        p += 1;
                    }
                }
                tick += d;
            }
        }
    }
    out.iter_mut().for_each(normalize);
    out
}

fn cost(a: &Chroma, b: &Chroma) -> f64 {
    let ea = a.iter().all(|&x| x == 0.0);
    let eb = b.iter().all(|&x| x == 0.0);
    match (ea, eb) {
        (true, true) => 0.3,
        (true, false) | (false, true) => 0.6,
        _ => 1.0 - a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() as f64,
    }
}

/// The score (rows) matched inside the recording (columns): free start and end in the recording,
/// every score pulse used. Returns the mean cost per step and the path of (pulse, beat).
fn dtw(score: &[Chroma], rec: &[Chroma]) -> (f64, Path) {
    let (n, m) = (score.len(), rec.len());
    let inf = f64::INFINITY;
    // d: total cost, len: steps, from: 0 diagonal, 1 up (pulse without a beat), 2 left.
    let mut d = vec![inf; n * m];
    let mut len = vec![0u32; n * m];
    let mut from = vec![0u8; n * m];
    for (i, sc) in score.iter().enumerate() {
        for (j, rc) in rec.iter().enumerate() {
            let c = cost(sc, rc);
            let at = i * m + j;
            if i == 0 {
                // The score may start anywhere in the recording.
                d[at] = c;
                len[at] = 1;
                continue;
            }
            let mut best = (inf, 0u32, 0u8);
            if j > 0 {
                let p = at - m - 1;
                best = (d[p] + c, len[p] + 1, 0);
                let p = at - 1;
                let v = d[p] + c + SKIP;
                if v < best.0 {
                    best = (v, len[p] + 1, 2);
                }
            }
            let p = at - m;
            let v = d[p] + c + SKIP;
            if v < best.0 {
                best = (v, len[p] + 1, 1);
            }
            d[at] = best.0;
            len[at] = best.1;
            from[at] = best.2;
        }
    }
    let last = (n - 1) * m;
    let j_end = (0..m).min_by(|&a, &b| (d[last + a]).total_cmp(&d[last + b])).unwrap();
    let total = d[last + j_end];
    let steps = len[last + j_end].max(1);
    let (mut i, mut j) = (n - 1, j_end);
    let mut path = vec![(i, j)];
    while i > 0 {
        match from[i * m + j] {
            0 => {
                i -= 1;
                j -= 1;
            }
            1 => i -= 1,
            _ => j -= 1,
        }
        path.push((i, j));
    }
    path.reverse();
    (total / steps as f64, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Beat, Duration, Instrument, Note, Track};

    /// A riff of quarter notes, `bars` bars of 4/4, with the passage repeated.
    fn riff(pitches: &[u8]) -> Score {
        let nb = pitches.len() / 4;
        let mut bars: Vec<MasterBar> = (0..nb).map(|_| MasterBar::new(4, 4)).collect();
        bars[0].repeat_open = true;
        bars[nb - 1].repeat_close = 2;
        let track = Track {
            name: "g".into(),
            instrument: Instrument::Guitar,
            stem: None,
            strings: vec![64, 59, 55, 50, 45, 40],
            frets: 24,
            capo: 0,
            program: 27,
            bars: pitches
                .chunks(4)
                .map(|c| Bar {
                    voice2: Vec::new(),
                    beats: c
                        .iter()
                        .map(|&p| Beat { notes: vec![Note::new(6, p - 40)], ..Beat::rest(Duration::plain(4)) })
                        .collect(),
                })
                .collect(),
        };
        Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            bars,
            tracks: vec![track],
            drums: Vec::new(),
            source: None,
        }
    }

    #[test]
    fn repeats_are_written_out() {
        let s = riff(&[40, 42, 43, 45, 47, 48, 50, 52]);
        let u = unroll(&s);
        assert_eq!(u.bars.len(), 4);
        assert!(u.bars.iter().all(|b| b.repeat_close == 0 && !b.repeat_open));
        assert_eq!(u.tracks[0].bars[2], s.tracks[0].bars[0]);
    }

    #[test]
    fn finds_the_score_inside_the_recording() {
        let pitches = [40, 42, 43, 45, 47, 48, 50, 52, 40, 44, 47, 52];
        let s = riff(&pitches);
        // The recording: 6 beats of something else, then the riff twice (the repeat), each beat
        // a little longer than the last (the band slows down).
        let mut beats = vec![0.0];
        let mut heard = Vec::new();
        let noise = [61u8, 66, 63, 70, 61, 66];
        let played: Vec<u8> =
            noise.iter().copied().chain(pitches.iter().copied()).chain(pitches.iter().copied()).collect();
        let mut t = 0.0;
        for (k, &p) in played.iter().enumerate() {
            let len = 0.5 + 0.004 * k as f64;
            heard.push(Heard { start: t + 0.01, end: t + len * 0.9, pitch: p });
            t += len;
            beats.push(t);
        }
        for _ in 0..4 {
            t += 0.5;
            beats.push(t);
        }
        let (a, fit) = align(&s, &beats, &heard).unwrap();
        assert_eq!(fit.pulse, 960);
        assert!(a.anchored());
        assert_eq!(a.bars.len(), 6);
        assert!((a.bars[0].times[0] - beats[6]).abs() < 0.02, "{:?}", a.bars[0].times);
        assert!((a.bars[3].times[2] - beats[6 + 14]).abs() < 0.02);
        assert!((fit.end - beats[30]).abs() < 0.02, "{fit:?}");
        assert!(fit.cost < 0.1, "{fit:?}");
    }

    #[test]
    fn a_score_written_at_half_the_pace() {
        // Eighth notes in the tab where the recording's beat tracker counts every eighth.
        let pitches = [40u8, 43, 45, 47, 50, 52, 55, 57];
        let mut s = riff(&pitches);
        for b in &mut s.tracks[0].bars {
            for beat in &mut b.beats {
                beat.dur = Duration::plain(8);
            }
            let more = b.beats.clone();
            b.beats.extend(more);
        }
        s.bars.iter_mut().for_each(|b| {
            b.repeat_open = false;
            b.repeat_close = 0
        });
        let mut beats = vec![1.0];
        let mut heard = Vec::new();
        let mut t = 1.0;
        for b in &s.tracks[0].bars {
            for beat in &b.beats {
                heard.push(Heard { start: t, end: t + 0.4, pitch: s.tracks[0].pitch(6, beat.notes[0].fret) });
                t += 0.45;
                beats.push(t);
            }
        }
        let (a, fit) = align(&s, &beats, &heard).unwrap();
        assert_eq!(fit.pulse, 480);
        assert!((a.bars[1].times[0] - beats[8]).abs() < 0.02);
    }
}
