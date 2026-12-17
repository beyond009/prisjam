//! Plays a track of a score with plucked strings (Karplus-Strong): every string of the instrument
//! is one delay line that keeps sounding from note to note, so ties, hammer-ons, slides and bends
//! change the pitch of a string that is already ringing instead of starting a new sound. No samples
//! or sound fonts are needed.
//!
//! A pluck adds a short burst of filtered noise to its string; the string's loss sets how long it
//! rings (palm mutes and dead notes are short, a released note is damped). Overdriven and distorted
//! guitar programs go through a soft clipper and a speaker-like low-pass.

use crate::*;

/// What one string does from `start` on (seconds): `pitch` (MIDI, fractional while bending) is
/// sampled through `pitch_at`.
#[derive(Debug, Clone)]
pub(crate) struct Event {
    pub(crate) start: f64,
    /// When the note is let go (damped) unless the next event on the string comes first.
    pub(crate) end: f64,
    pub(crate) pitch: f32,
    /// How hard it is plucked; 0 for a note sounded by the fretting hand alone (hammer-on, legato slide).
    pub(crate) pluck: f32,
    /// Seconds the string takes to die away by 60 dB while held.
    pub(crate) ring: f32,
    /// Brightness of the pluck, 0..1.
    pub(crate) bright: f32,
    pub(crate) noisy: bool,
    /// Palm muted.
    pub(crate) palm: bool,
    /// Glide into the pitch from this one over `glide` seconds.
    pub(crate) from: Option<f32>,
    pub(crate) glide: f64,
    /// Semitones over the note (0..1 of start..end).
    pub(crate) bend: Option<Bend>,
    pub(crate) vibrato: bool,
    /// Glide away by this many semitones over the end of the note.
    pub(crate) out: f32,
    /// The whammy bar while the note sounds: from, to (seconds) and its curve over that time.
    pub(crate) whammy: Vec<(f64, f64, Bend)>,
}

impl Event {
    pub(crate) fn pitch_at(&self, t: f64) -> f32 {
        let mut p = self.pitch;
        if let Some(f) = self.from {
            let x = ((t - self.start) / self.glide.max(1e-3)).clamp(0.0, 1.0) as f32;
            p = f + (self.pitch - f) * x;
        }
        let len = (self.end - self.start).max(1e-3);
        let phase = ((t - self.start) / len).clamp(0.0, 1.0) as f32;
        if let Some(b) = &self.bend {
            p += b.at(phase);
        }
        for (w0, w1, b) in &self.whammy {
            if (*w0..*w1).contains(&t) {
                p += b.at(((t - w0) / (w1 - w0).max(1e-3)) as f32);
            }
        }
        if self.out != 0.0 && phase > 0.6 {
            p += self.out * (phase - 0.6) / 0.4;
        }
        if self.vibrato && t - self.start > 0.08 {
            p += 0.25 * (std::f64::consts::TAU * 5.5 * (t - self.start)).sin() as f32;
        }
        p
    }
}

fn harmonic_step(fret: u8) -> f32 {
    match fret {
        12 | 0 => 12.0,
        7 | 19 => 19.0,
        5 | 24 => 24.0,
        4 | 9 | 16 => 28.0,
        3 => 31.0,
        _ => 12.0,
    }
}

/// The track's usual velocity: the median of its notes' (unmarked notes forte). Dynamics are taken
/// against it, as some tabs mark a whole track fff.
pub(crate) fn usual_velocity(track: &Track) -> f32 {
    let mut v: Vec<u8> =
        track.bars.iter().flat_map(|b| &b.beats).flat_map(|b| &b.notes).map(|n| n.velocity.unwrap_or(FORTE)).collect();
    if v.is_empty() {
        return FORTE as f32;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable(mid).1 as f32
}

/// How long after the beat each string of it is struck (by string number): all at once, or one
/// after another when strummed, from the lowest string down or the highest up, the whole strum
/// taking the stroke's note value (a little of the beat at most).
fn strum(beat: &Beat, t0: f64, t1: f64) -> impl Fn(u8) -> f64 {
    let mut order: Vec<u8> = beat.notes.iter().filter(|n| !n.tie).map(|n| n.string).collect();
    let mut step = 0.0;
    if let Some(st) = beat.stroke.filter(|_| order.len() > 1) {
        // the lowest string first going down, the highest first going up
        order.sort_unstable_by(|a, b| if st.up { a.cmp(b) } else { b.cmp(a) });
        let tick_secs = (t1 - t0) / beat.dur.ticks().max(1) as f64;
        let whole = (tick_secs * (WHOLE / st.value.max(1) as u32) as f64).min(0.5 * (t1 - t0)).min(0.25);
        step = whole / (order.len() - 1) as f64;
    }
    move |s| order.iter().position(|&o| o == s).map_or(0.0, |i| i as f64 * step)
}

/// The events of each string of a track, in seconds.
pub(crate) fn string_events(score: &Score, ti: usize) -> Vec<Vec<Event>> {
    let track = &score.tracks[ti];
    let bass = track.instrument == Instrument::Bass;
    let usual = usual_velocity(track);
    let mut strings: Vec<Vec<Event>> = vec![Vec::new(); track.strings.len()];
    // the note before on each string, for ties, hammer-ons and slides
    let mut last: Vec<Option<Note>> = vec![None; track.strings.len()];
    for played in score.timeline() {
        let bar = &score.bars[played.bar];
        let Some(tb) = track.bars.get(played.bar) else { continue };
        // both voices, in time order, so each string's events stay in order
        for (at, beat) in tb.timed() {
            let t0 = played.time(bar, at.min(bar.ticks()));
            let t1 = played.time(bar, (at + beat.dur.ticks()).min(bar.ticks()));
            let strum = strum(beat, t0, t1);
            for n in &beat.notes {
                let s = n.string as usize;
                if s == 0 || s > track.strings.len() {
                    continue;
                }
                let events = &mut strings[s - 1];
                let before = last[s - 1].replace(n.clone());
                if n.tie {
                    if let Some(e) = events.last_mut() {
                        e.end = e.end.max(t1);
                        // the bar moves the held note too
                        e.whammy.extend(beat.whammy.iter().map(|w| (t0, t1, w.clone())));
                        continue;
                    }
                }
                let mut pitch = track.pitch(n.string, n.fret) as f32;
                match n.harmonic {
                    Some(Harmonic::Natural) => pitch = track.pitch(n.string, 0) as f32 + harmonic_step(n.fret),
                    Some(_) => pitch += 12.0,
                    None => {}
                }
                // the dynamic marked, against the track's usual one
                let dynamic = (n.velocity.unwrap_or(FORTE) as f32 / usual).clamp(0.4, 1.4);
                let level = dynamic
                    * if n.accent {
                        1.0
                    } else if n.ghost {
                        0.35
                    } else {
                        0.75
                    };
                let (mut ring, mut bright) = if bass { (2.5, 0.35) } else { (3.0, 0.6) };
                // lower notes ring longer
                ring *= (1.0 + (60.0 - pitch) / 48.0).clamp(0.5, 1.6);
                if n.palm_mute {
                    ring = 0.2;
                    bright *= 0.5;
                }
                if n.dead {
                    ring = 0.04;
                }
                if n.harmonic.is_some() {
                    ring *= 1.3;
                    bright = 0.9;
                }
                let mut end = if n.let_ring { t1 + 4.0 } else { t1 };
                if n.staccato {
                    end = t0 + (t1 - t0) * 0.5;
                }
                let mut e = Event {
                    start: t0,
                    end,
                    pitch,
                    pluck: level,
                    ring,
                    bright,
                    noisy: n.dead,
                    palm: n.palm_mute,
                    from: None,
                    glide: 0.06,
                    bend: n.bend.clone(),
                    vibrato: n.vibrato,
                    out: 0.0,
                    whammy: Vec::new(),
                };
                // what the note before on this string leads into
                let prev = events.last().filter(|p| p.end >= t0 - 0.02);
                if let (Some(b), Some(p)) = (&before, prev) {
                    if b.hammer {
                        e.pluck = 0.0;
                    }
                    match b.slide {
                        Some(Slide::Legato) => {
                            e.pluck = 0.0;
                            e.from = Some(p.pitch);
                        }
                        Some(Slide::Shift) => {
                            e.pluck *= 0.5;
                            e.from = Some(p.pitch);
                        }
                        _ => {}
                    }
                }
                match n.slide {
                    Some(Slide::InFromBelow) => e.from = Some(pitch - 3.0),
                    Some(Slide::InFromAbove) => e.from = Some(pitch + 3.0),
                    Some(Slide::OutDown) => e.out = -5.0,
                    Some(Slide::OutUp) => e.out = 5.0,
                    _ => {}
                }
                // strummed: each string a little after the one before
                e.start += strum(n.string);
                e.whammy.extend(beat.whammy.iter().map(|w| (t0, t1, w.clone())));
                // seconds per tick of this beat
                let tick_secs = (t1 - t0) / beat.dur.ticks().max(1) as f64;
                if let Some(g) = n.grace {
                    let len = (tick_secs * (WHOLE / g.value.max(1) as u32) as f64).clamp(0.015, 0.4 * (t1 - t0));
                    let at = if g.on_beat { t0 } else { (t0 - len).max(0.0) };
                    // the note before on the string lets go for it
                    if let Some(p) = events.last_mut().filter(|p| p.end > at) {
                        p.end = at.max(p.start + 0.01);
                    }
                    let gp = track.pitch(n.string, g.fret) as f32;
                    events.push(Event {
                        start: at,
                        end: at + len,
                        pitch: gp,
                        pluck: level,
                        ring: if g.dead { 0.04 } else { ring },
                        bright,
                        noisy: g.dead,
                        palm: n.palm_mute,
                        from: None,
                        glide: 0.06,
                        bend: None,
                        vibrato: false,
                        out: 0.0,
                        whammy: Vec::new(),
                    });
                    e.start = at + len;
                    (e.pluck, e.from) = match g.into {
                        GraceInto::None => (level, None),
                        GraceInto::Hammer => (0.0, None),
                        GraceInto::Slide => (0.0, Some(gp)),
                        GraceInto::Bend => (0.0, Some(gp)),
                    };
                    e.glide = if g.into == GraceInto::Bend { 0.1 } else { 0.04 };
                }
                match n.tremolo {
                    // picked again and again until the beat ends
                    Some(v) => {
                        let step = (tick_secs * (WHOLE / v.max(1) as u32) as f64).max(0.02);
                        let mut at = e.start;
                        let mut k = 0;
                        loop {
                            let mut r = e.clone();
                            r.start = at;
                            r.end = (at + step).min(t1).max(at + 0.01);
                            if k > 0 {
                                r.pluck = level * if k % 2 == 1 { 0.85 } else { 0.95 };
                                r.from = None;
                                r.bend = None;
                            }
                            events.push(r);
                            at += step;
                            k += 1;
                            if at >= t1 - 0.005 {
                                break;
                            }
                        }
                    }
                    None => events.push(e),
                }
            }
        }
    }
    strings
}

/// A repeatable number in 0..1 from a few others.
pub(crate) fn hash01(a: u32, b: u32, c: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_mul(0x85eb_ca6b) ^ c.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0xff_ffff) as f32 / 0x100_0000 as f32
}

/// The longest gap between the strings of a strummed chord, in seconds.
const STRUM_STEP: f64 = 0.007;
/// How far a struck note may come early or late, in seconds, and how much its force varies.
const JITTER: f64 = 0.004;
const FORCE: f32 = 0.15;

/// The string events of a track as a player plays them, `take` telling one pass from another:
/// the notes of a chord one string after the other, down from the low strings on the beat and up
/// from the high ones (a little softer) between beats; every struck note a little early or late,
/// harder or softer.
pub(crate) fn played(score: &Score, ti: usize, take: u32) -> Vec<Vec<Event>> {
    let mut strings = string_events(score, ti);
    let track = &score.tracks[ti];
    // the chords: when, how long to the next beat, and whether struck down
    let mut strums: Vec<(f64, f64, bool)> = Vec::new();
    for played in score.timeline() {
        let bar = &score.bars[played.bar];
        let Some(tb) = track.bars.get(played.bar) else { continue };
        for (at, beat) in tb.timed() {
            let t0 = played.time(bar, at.min(bar.ticks()));
            // down on the eighths (on the sixteenths in sixteenth notes), up between them
            let unit = if beat.dur.ticks() >= QUARTER / 2 { QUARTER / 2 } else { QUARTER / 4 };
            let down = (at / unit) % 2 == 0;
            let t1 = played.time(bar, (at + beat.dur.ticks()).min(bar.ticks()));
            if beat.notes.iter().filter(|n| !n.tie).count() >= 2 {
                strums.push((t0, t1 - t0, down));
            }
        }
    }
    for &(t0, len, down) in &strums {
        // the strings struck at t0, low to high
        let mut hit: Vec<(f32, usize, usize)> = Vec::new();
        for (s, events) in strings.iter().enumerate() {
            let k = events.partition_point(|e| e.start < t0 - 1e-6);
            if let Some(e) = events.get(k).filter(|e| (e.start - t0).abs() < 1e-6 && e.pluck > 0.0) {
                hit.push((e.pitch, s, k));
            }
        }
        hit.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !down {
            hit.reverse();
        }
        let mut step = (len * 0.06).clamp(0.002, STRUM_STEP);
        if hit.iter().any(|&(_, s, k)| strings[s][k].palm) {
            step *= 0.5;
        }
        for (i, &(_, s, k)) in hit.iter().enumerate() {
            let e = &mut strings[s][k];
            e.start += step * i as f64;
            if !down {
                e.pluck *= 0.85;
            }
        }
    }
    for (s, events) in strings.iter_mut().enumerate() {
        for k in 0..events.len() {
            if events[k].pluck == 0.0 {
                continue;
            }
            let (a, b) = (hash01(take, s as u32, 2 * k as u32), hash01(take, s as u32, 2 * k as u32 + 1));
            let next = events.get(k + 1).map_or(f64::INFINITY, |n| n.start);
            let e = &mut events[k];
            e.start = (e.start + JITTER * (2.0 * a as f64 - 1.0)).clamp(0.0, (next - 0.01).max(e.start));
            e.pluck = (e.pluck * (1.0 + FORCE * (2.0 * b - 1.0))).min(1.0);
        }
    }
    strings
}

/// The plucked notes of a track as (start, end, MIDI pitch), in seconds, for checking what the
/// synth plays.
pub fn plucks(score: &Score, ti: usize) -> Vec<(f64, f64, f32)> {
    let mut out: Vec<(f64, f64, f32)> = string_events(score, ti)
        .into_iter()
        .flatten()
        .filter(|e| e.pluck > 0.0)
        .map(|e| (e.start, e.end, e.pitch))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// A cheap, repeatable noise source.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

const MAX_DELAY: usize = 1 << 13;

/// Renders one string's events into `out` (added), at `rate`.
fn render_string(events: &[Event], rate: f64, out: &mut [f32], seed: u32) {
    let mut buf = vec![0f32; MAX_DELAY];
    let mut w = 0usize;
    let mut noise = Noise(seed | 1);
    let read = |buf: &[f32], w: usize, d: f64| {
        let d = d.clamp(2.0, (MAX_DELAY - 2) as f64);
        let i = d.floor() as usize;
        let f = (d - i as f64) as f32;
        let a = buf[(w + MAX_DELAY - i) & (MAX_DELAY - 1)];
        let b = buf[(w + MAX_DELAY - i - 1) & (MAX_DELAY - 1)];
        a + (b - a) * f
    };
    for (k, e) in events.iter().enumerate() {
        let next = events.get(k + 1).map_or(f64::INFINITY, |n| n.start);
        let from = (e.start * rate).round().max(0.0) as usize;
        if from >= out.len() {
            break;
        }
        // until the next event, or until the damped string is quiet
        let damp_at = e.end.min(next);
        let last = ((next.min(damp_at + 0.5)) * rate).round().min(out.len() as f64) as usize;
        if e.pluck > 0.0 {
            // the pick stops what was ringing
            for x in buf.iter_mut() {
                *x *= 0.3;
            }
        }
        // the pluck: filtered noise, one period long, with the pick position's comb
        let f0 = 440.0 * 2f64.powf((e.pitch as f64 - 69.0) / 12.0);
        let period = (rate / f0).max(2.0);
        let burst = period.round() as usize;
        let mut exc: Vec<f32> = Vec::new();
        if e.pluck > 0.0 {
            let a = 0.15 + 0.8 * e.bright;
            let mut lp = 0.0;
            exc = (0..burst)
                .map(|_| {
                    lp += a * (noise.next() - lp);
                    lp
                })
                .collect();
            let pick = ((burst as f32) * 0.13).round() as usize;
            for i in (pick..burst).rev() {
                exc[i] -= exc[i - pick];
            }
            let peak = exc.iter().fold(1e-6f32, |m, x| m.max(x.abs()));
            let gain = e.pluck / peak;
            exc.iter_mut().for_each(|x| *x *= gain);
        }
        let damp_n = (damp_at * rate) as usize;
        let mut lp = 0.0f32;
        for (i, o) in out.iter_mut().enumerate().take(last).skip(from) {
            let t = i as f64 / rate;
            let f = 440.0 * 2f64.powf((e.pitch_at(t) as f64 - 69.0) / 12.0);
            let ring = if i < damp_n { e.ring } else { 0.06 };
            let g = 10f32.powf(-3.0 / (ring * f as f32));
            // two-point average as the loop's low-pass (half a sample of delay)
            let d = rate / f - 0.5;
            let a = read(&buf, w, d);
            let b = read(&buf, w, d + 1.0);
            let mut y = g * 0.5 * (a + b);
            if e.noisy {
                y *= 0.9;
            }
            if let Some(x) = exc.get(i - from) {
                y += *x;
            }
            lp += 0.5 * (y - lp);
            buf[w] = y;
            w = (w + 1) & (MAX_DELAY - 1);
            *o += if e.noisy { lp } else { y };
        }
        if (last as f64) < (next * rate).min(out.len() as f64) {
            buf.iter_mut().for_each(|x| *x = 0.0);
        }
    }
}

/// One-pole low-pass over a buffer.
fn lowpass(x: &mut [f32], hz: f64, rate: f64) {
    let a = (1.0 - (-std::f64::consts::TAU * hz / rate).exp()) as f32;
    let mut s = 0.0;
    for v in x.iter_mut() {
        s += a * (*v - s);
        *v = s;
    }
}

/// One-pole high-pass over a buffer.
fn highpass(x: &mut [f32], hz: f64, rate: f64) {
    let a = (1.0 - (-std::f64::consts::TAU * hz / rate).exp()) as f32;
    let mut s = 0.0;
    for v in x.iter_mut() {
        s += a * (*v - s);
        *v -= s;
    }
}

/// A track of the score as mono audio, `frames` long at `rate`.
pub fn render_track(score: &Score, ti: usize, rate: u32, frames: usize) -> Vec<f32> {
    let rate_f = rate as f64;
    let mut out = vec![0f32; frames];
    for (s, events) in played(score, ti, 0).iter().enumerate() {
        render_string(events, rate_f, &mut out, 0x9e37_79b9 ^ ((ti as u32) << 8) ^ s as u32);
    }
    let program = score.tracks[ti].program;
    match program {
        // overdriven and distorted guitar
        29 | 30 => {
            let drive = if program == 30 { 14.0 } else { 5.0 };
            highpass(&mut out, 90.0, rate_f);
            out.iter_mut().for_each(|v| *v = (*v * drive).tanh() * 0.35);
            lowpass(&mut out, 4500.0, rate_f);
            lowpass(&mut out, 6000.0, rate_f);
        }
        32..=39 => {
            lowpass(&mut out, 2500.0, rate_f);
            out.iter_mut().for_each(|v| *v *= 0.5);
        }
        _ => {
            lowpass(&mut out, 7000.0, rate_f);
            out.iter_mut().for_each(|v| *v *= 0.3);
        }
    }
    out
}

/// How long the score plays, in seconds.
pub fn length(score: &Score) -> f64 {
    score.timeline().last().map_or(0.0, |p| p.end()) + 2.0
}

/// A metronome for the score as it plays (repeats, tempo changes and all): a click on every
/// counted beat, a higher one on the first of the bar, as the count-in sounds. `frames` long.
pub fn metronome(score: &Score, rate: u32, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; frames];
    let r = rate as f32;
    let len = (0.06 * r) as usize;
    for played in score.timeline() {
        let beats = played.times.len().saturating_sub(1);
        for (k, &at) in played.times[..beats].iter().enumerate() {
            let start = (at * rate as f64).round() as usize;
            let freq = if k == 0 { 1568.0 } else { 1046.5 };
            for (i, o) in out.iter_mut().skip(start).take(len).enumerate() {
                let t = i as f32 / r;
                *o += (std::f32::consts::TAU * freq * t).sin() * (-t / 0.012).exp() * 0.5;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_note(n: Note, program: u8) -> Score {
        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            drums: Vec::new(),
            source: None,
            bars: vec![bar],
            tracks: vec![Track {
                name: "g".into(),
                instrument: Instrument::Guitar,
                stem: None,
                strings: vec![64, 59, 55, 50, 45, 40],
                frets: 22,
                capo: 0,
                program,
                bars: vec![Bar {
                    voice2: Vec::new(),
                    beats: vec![Beat {
                        dur: Duration::plain(1),
                        notes: vec![n],
                        text: None,
                        stroke: None,
                        whammy: None,
                        chord: None,
                    }],
                }],
            }],
        }
    }

    /// The strongest period in a stretch, by autocorrelation, in Hz.
    fn pitch(x: &[f32], rate: f64) -> f64 {
        let best = (20..1000)
            .max_by(|&a, &b| {
                let c = |l: usize| x.iter().zip(&x[l..]).map(|(p, q)| p * q).sum::<f32>();
                c(a).total_cmp(&c(b))
            })
            .unwrap();
        rate / best as f64
    }

    #[test]
    fn the_second_voice_is_played_too() {
        // the first voice a whole note on the high E; under it a half rest, then a half on the low E
        let mut s = one_note(Note::new(1, 5), 27);
        s.tracks[0].bars[0].voice2 = vec![
            Beat::rest(Duration::plain(2)),
            Beat { notes: vec![Note::new(6, 3)], ..Beat::rest(Duration::plain(2)) },
        ];
        let ev = string_events(&s, 0);
        assert_eq!(ev[0].len(), 1);
        assert_eq!(ev[5].len(), 1);
        // 120 bpm: the half rest takes a second
        assert!((ev[5][0].start - ev[0][0].start - 1.0).abs() < 1e-6, "{} {}", ev[5][0].start, ev[0][0].start);
        // in time order, the first voice first on the same tick
        let order: Vec<(u32, usize)> = s.tracks[0].bars[0].timed().iter().map(|(t, b)| (*t, b.notes.len())).collect();
        assert_eq!(order, vec![(0, 1), (0, 0), (WHOLE / 2, 1)]);
    }

    #[test]
    fn plays_in_tune() {
        let rate = 44100;
        // A on the 5th fret of the high E string: 440 Hz
        let out = render_track(&one_note(Note::new(1, 5), 27), 0, rate, rate as usize * 3);
        let hz = pitch(&out[4410..8820], rate as f64);
        assert!((hz - 440.0).abs() < 8.0, "{hz}");
        let peak = out.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.05 && peak < 1.0, "{peak}");
        // silent before the note and after it is let go
        assert!(out[(2.6 * rate as f64) as usize..].iter().all(|x| x.abs() < 0.01));
    }

    #[test]
    fn bends_raise_the_pitch() {
        let rate = 44100;
        let mut n = Note::new(1, 5);
        n.bend = Some(Bend::up(2.0));
        let out = render_track(&one_note(n, 27), 0, rate, rate as usize * 3);
        let hz = pitch(&out[(1.2 * rate as f64) as usize..(1.3 * rate as f64) as usize], rate as f64);
        assert!((hz - 493.9).abs() < 10.0, "{hz}");
    }

    #[test]
    fn the_whammy_bar_moves_the_notes_and_those_held_over() {
        let dive = Bend { points: vec![BendPoint { at: 0.0, semitones: 0.0 }, BendPoint { at: 1.0, semitones: -2.0 }] };
        let dip = Bend {
            points: vec![
                BendPoint { at: 0.0, semitones: 0.0 },
                BendPoint { at: 0.5, semitones: -1.0 },
                BendPoint { at: 1.0, semitones: 0.0 },
            ],
        };
        let mut score = one_note(Note::new(1, 5), 27);
        score.tracks[0].bars[0].beats = vec![
            Beat {
                dur: Duration::plain(2),
                notes: vec![Note::new(1, 5)],
                text: None,
                stroke: None,
                whammy: Some(dive),
                chord: None,
            },
            Beat {
                dur: Duration::plain(2),
                notes: vec![Note { tie: true, ..Note::new(1, 5) }],
                text: None,
                stroke: None,
                whammy: Some(dip),
                chord: None,
            },
        ];
        let ev = &string_events(&score, 0)[0];
        assert_eq!(ev.len(), 1);
        let e = &ev[0];
        // down a semitone halfway through the first half note, back up when the bar is let go,
        // then dipped a semitone in the middle of the held note
        assert!((e.pitch_at(0.5) - 68.0).abs() < 0.01, "{}", e.pitch_at(0.5));
        assert!((e.pitch_at(0.999) - 67.0).abs() < 0.02);
        assert!((e.pitch_at(1.5) - 68.0).abs() < 0.01);
        assert!((e.pitch_at(1.99) - 69.0).abs() < 0.05);
    }

    #[test]
    fn grace_notes_lead_into_the_note() {
        let mut n = Note::new(1, 5);
        n.grace = Some(Grace { on_beat: true, into: GraceInto::Hammer, ..Grace::new(3) });
        let ev = &string_events(&one_note(n.clone(), 27), 0)[0];
        // a 32nd of a whole note that lasts 2 s, then the note hammered on
        assert_eq!(ev.len(), 2);
        assert_eq!((ev[0].pitch, ev[0].start), (67.0, 0.0));
        assert!((ev[0].end - 0.0625).abs() < 1e-9 && (ev[1].start - 0.0625).abs() < 1e-9);
        assert_eq!((ev[1].pitch, ev[1].pluck), (69.0, 0.0));
        // before the beat, struck again: the grace takes the end of the note before
        let mut score = one_note(Note::new(1, 0), 27);
        score.tracks[0].bars[0].beats = vec![
            Beat {
                dur: Duration::plain(2),
                notes: vec![Note::new(1, 0)],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            },
            Beat {
                dur: Duration::plain(2),
                notes: vec![Note { grace: Some(Grace::new(7)), ..Note::new(1, 5) }],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            },
        ];
        let ev = &string_events(&score, 0)[0];
        assert_eq!(ev.len(), 3);
        assert!((ev[0].end - 0.9375).abs() < 1e-9 && (ev[1].start - 0.9375).abs() < 1e-9, "{ev:?}");
        assert_eq!((ev[1].pitch, ev[2].start, ev[2].from), (71.0, 1.0, None));
        assert!(ev[2].pluck > 0.0);
    }

    #[test]
    fn tremolo_picking_strikes_again_and_again() {
        let n = Note { tremolo: Some(16), ..Note::new(1, 5) };
        let ev = &string_events(&one_note(n, 27), 0)[0];
        assert_eq!(ev.len(), 16);
        assert!(ev.iter().all(|e| e.pluck > 0.0 && e.pitch == 69.0));
        assert!((ev[15].start - 1.875).abs() < 1e-9 && (ev[15].end - 2.0).abs() < 1e-9);
    }

    #[test]
    fn strums_strike_the_strings_one_after_another() {
        let mut score = one_note(Note::new(1, 0), 27);
        let beat = &mut score.tracks[0].bars[0].beats[0];
        beat.notes = vec![Note::new(1, 0), Note::new(2, 1), Note::new(3, 0)];
        // a sixteenth for the whole strum: 0.125 s of the 2 s bar, from the lowest string
        beat.stroke = Some(Stroke::down());
        let starts = |s: &Score| string_events(s, 0)[..3].iter().map(|e| e[0].start).collect::<Vec<_>>();
        assert_eq!(starts(&score), vec![0.125, 0.0625, 0.0]);
        score.tracks[0].bars[0].beats[0].stroke = Some(Stroke::up());
        assert_eq!(starts(&score), vec![0.0, 0.0625, 0.125]);
        score.tracks[0].bars[0].beats[0].stroke = None;
        assert_eq!(starts(&score), vec![0.0, 0.0, 0.0]);
    }

    #[test]
    fn the_metronome_clicks_on_every_beat() {
        // the bar of `one_note` lasts 2 s: four beats half a second apart
        let out = metronome(&one_note(Note::new(1, 0), 27), 8000, 24000);
        let loud = |ms: usize| out[ms * 8..ms * 8 + 160].iter().any(|x| x.abs() > 0.1);
        assert!([0, 500, 1000, 1500].into_iter().all(loud));
        assert!(![250, 750, 2100, 2500].into_iter().any(loud));
    }

    #[test]
    fn palm_mutes_are_short() {
        let rate = 44100;
        let mut n = Note::new(6, 0);
        n.palm_mute = true;
        let out = render_track(&one_note(n, 30), 0, rate, rate as usize * 3);
        let rms = |a: usize, b: usize| (out[a..b].iter().map(|x| x * x).sum::<f32>() / (b - a) as f32).sqrt();
        assert!(rms(0, 4410) > 10.0 * rms(44100, 48510), "{} {}", rms(0, 4410), rms(44100, 48510));
    }
}
