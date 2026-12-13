//! Plays a track of a score with a SoundFont (sampled instruments and drum kits), through
//! rustysynth. A fretted track plays each string on its own channel, as the plucked-string synth
//! would: ties held, bends, slides and vibrato as pitch bends of that string alone, hammer-ons,
//! pull-offs and legato slides bending the ringing note instead of striking a new one, palm-muted
//! and dead notes cut short, accents and ghost notes louder and softer. A drum track strikes each
//! note's percussion key on the drum channel, its kit chosen by preset.

use crate::*;
use anyhow::{Context, Result};
use rustysynth::{SoundFont, Synthesizer, SynthesizerSettings};
use std::sync::Arc;

pub use rustysynth::SoundFont as Font;

/// A sound of a font: General MIDI bank (128 for drum kits) and preset number, with its name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub bank: u16,
    pub preset: u8,
    pub name: String,
}

pub fn load(bytes: &[u8]) -> Result<Arc<SoundFont>> {
    let mut r = std::io::Cursor::new(bytes);
    Ok(Arc::new(SoundFont::new(&mut r).map_err(|e| anyhow::anyhow!("{e:?}")).context("not a SoundFont")?))
}

/// The font's sounds, drum kits (bank 128) last.
pub fn presets(font: &SoundFont) -> Vec<Preset> {
    let mut v: Vec<Preset> = font
        .get_presets()
        .iter()
        .map(|p| Preset {
            bank: p.get_bank_number() as u16,
            preset: p.get_patch_number() as u8,
            name: p.get_name().trim().to_string(),
        })
        .collect();
    v.sort_by_key(|p| (p.bank, p.preset));
    v.dedup_by_key(|p| (p.bank, p.preset));
    v
}

/// Which track: a fretted one (`Score::tracks`) or a drum one (`Score::drums`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Track(usize),
    Drums(usize),
}

/// A MIDI message for the synthesizer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Msg {
    Off(u8),
    /// Pitch bend, 0..16384 (8192 = none) over ±`BEND_RANGE` semitones.
    Bend(u16),
    On(u8, u8),
}

impl Msg {
    /// At the same moment: a note let go first, then the bend for what comes, then the new note.
    fn order(&self) -> u8 {
        match self {
            Msg::Off(_) => 0,
            Msg::Bend(_) => 1,
            Msg::On(..) => 2,
        }
    }
}

/// (time, channel, message).
type Ev = (f64, u8, Msg);

/// Semitones a full pitch bend reaches (set on every string's channel with RPN 0): enough for
/// bends of two steps and more and for slides along the neck.
const BEND_RANGE: f32 = 24.0;
/// How often a changing pitch (bend, slide, vibrato) is sent, in seconds.
const BEND_STEP: f64 = 0.01;
/// The longest a palm-muted note sounds, and a dead note.
const PALM: f64 = 0.15;
const DEAD: f64 = 0.05;

/// The channels a fretted track's string plays on (`s` 0 = the highest), passing over the drum
/// channel: two each while they last, taken in turn by the notes struck, so a new note's bend
/// leaves the one before dying away at its own pitch.
fn string_channels(s: usize, strings: usize) -> [u8; 2] {
    let ch = |c: usize| {
        let c = c.min(14) as u8;
        if c >= 9 {
            c + 1
        } else {
            c
        }
    };
    if strings * 2 <= 15 {
        [ch(2 * s), ch(2 * s + 1)]
    } else {
        [ch(s); 2]
    }
}

fn bend_value(semitones: f32) -> u16 {
    (8192.0 + semitones / BEND_RANGE * 8192.0).round().clamp(0.0, 16383.0) as u16
}

/// The notes of one string as MIDI on its own channel: a note is struck once and its pitch then
/// follows the string (bends, slides, vibrato; hammer-ons, pull-offs and legato slides bend the
/// ringing note instead of striking a new one).
fn string_midi(events: &[crate::synth::Event], channels: [u8; 2], out: &mut Vec<Ev>) {
    // the key sounding on the string and its channel, and the bend last sent on each channel
    let mut sounding: Option<u8> = None;
    let mut turn = 1;
    let mut ch = channels[0];
    let mut sent = [bend_value(0.0); 2];
    let bend = |out: &mut Vec<Ev>, t: f64, ch: u8, v: u16, sent: &mut u16| {
        if v != *sent {
            out.push((t, ch, Msg::Bend(v)));
            *sent = v;
        }
    };
    for (k, e) in events.iter().enumerate() {
        let next = events.get(k + 1);
        let next_start = next.map_or(f64::INFINITY, |n| n.start);
        let mut end = e.end.min(next_start);
        if e.palm {
            end = end.min(e.start + PALM);
        }
        if e.noisy {
            end = end.min(e.start + DEAD);
        }
        // the next note on the string comes from this one without being struck
        let carries = next.is_some_and(|n| n.pluck == 0.0 && n.start <= end + 0.03);
        let hold = if carries { next_start } else { end };
        let reach = |key: u8| {
            let mut t = e.start;
            let mut ok = true;
            while t <= hold {
                ok &= (e.pitch_at(t) - key as f32).abs() < BEND_RANGE - 0.5;
                t += BEND_STEP * 4.0;
            }
            ok
        };
        let key = match sounding {
            Some(key) if e.pluck == 0.0 && reach(key) => key,
            _ => {
                let key = e.pitch.round().clamp(0.0, 127.0) as u8;
                if let Some(old) = sounding.take() {
                    out.push((e.start, ch, Msg::Off(old)));
                }
                turn = 1 - turn;
                ch = channels[turn];
                bend(out, e.start, ch, bend_value(e.pitch_at(e.start) - key as f32), &mut sent[turn]);
                let level = if e.pluck > 0.0 { e.pluck } else { 0.3 };
                let vel = (30.0 + 90.0 * level).round().clamp(1.0, 127.0) as u8;
                out.push((e.start, ch, Msg::On(key, vel)));
                sounding = Some(key);
                key
            }
        };
        let mut t = e.start;
        while t < hold {
            bend(out, t, ch, bend_value(e.pitch_at(t) - key as f32), &mut sent[turn]);
            t += BEND_STEP;
        }
        if !carries {
            if let Some(old) = sounding.take() {
                out.push((end.max(e.start + 0.03), ch, Msg::Off(old)));
            }
        }
    }
}

fn events(score: &Score, part: Part) -> Vec<Ev> {
    let mut out: Vec<Ev> = Vec::new();
    match part {
        Part::Track(ti) => {
            if ti >= score.tracks.len() {
                return out;
            }
            let strings = score.tracks[ti].strings.len();
            for (s, events) in crate::synth::string_events(score, ti).iter().enumerate() {
                string_midi(events, string_channels(s, strings), &mut out);
            }
        }
        Part::Drums(di) => {
            let Some(track) = score.drums.get(di) else { return out };
            for played in score.timeline() {
                let bar = &score.bars[played.bar];
                let Some(tb) = track.bars.get(played.bar) else { continue };
                let mut tick = 0;
                for beat in &tb.beats {
                    let t = played.time(bar, tick.min(bar.ticks()));
                    tick += beat.dur.ticks();
                    for n in &beat.notes {
                        let vel = if n.accent {
                            120
                        } else if n.ghost {
                            50
                        } else {
                            96
                        };
                        out.push((t, 9, Msg::On(n.fret.min(127), vel)));
                        out.push((t + 0.25, 9, Msg::Off(n.fret.min(127))));
                    }
                }
            }
        }
    }
    // offs before ons at the same moment, so a note struck again sounds again
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.order().cmp(&b.2.order())));
    out
}

/// The part as stereo audio at `rate`, `frames` long, played with `preset` of the font.
pub fn render(
    score: &Score,
    part: Part,
    font: &Arc<SoundFont>,
    preset: &Preset,
    rate: u32,
    frames: usize,
) -> Result<[Vec<f32>; 2]> {
    let settings = SynthesizerSettings::new(rate as i32);
    let mut synth = Synthesizer::new(font, &settings).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    match part {
        Part::Drums(_) => synth.process_midi_message(9, 0xC0, preset.preset as i32, 0),
        Part::Track(ti) => {
            let strings = score.tracks.get(ti).map_or(0, |t| t.strings.len());
            let mut channels: Vec<u8> = (0..strings).flat_map(|s| string_channels(s, strings)).collect();
            channels.dedup();
            for ch in channels {
                let ch = ch as i32;
                // bank select (MSB), the program, and the bend range (RPN 0, in semitones)
                synth.process_midi_message(ch, 0xB0, 0x00, (preset.bank.min(127)) as i32);
                synth.process_midi_message(ch, 0xC0, preset.preset as i32, 0);
                synth.process_midi_message(ch, 0xB0, 0x65, 0);
                synth.process_midi_message(ch, 0xB0, 0x64, 0);
                synth.process_midi_message(ch, 0xB0, 0x06, BEND_RANGE as i32);
                synth.process_midi_message(ch, 0xB0, 0x26, 0);
            }
        }
    }
    let mut left = vec![0f32; frames];
    let mut right = vec![0f32; frames];
    let mut at = 0usize;
    let mut block = |synth: &mut Synthesizer, upto: usize, at: &mut usize| {
        while *at < upto {
            let n = (upto - *at).min(4096);
            synth.render(&mut left[*at..*at + n], &mut right[*at..*at + n]);
            *at += n;
        }
    };
    for (t, ch, msg) in events(score, part) {
        let frame = ((t * rate as f64) as usize).min(frames);
        block(&mut synth, frame, &mut at);
        let ch = ch as i32;
        match msg {
            Msg::On(key, vel) => synth.note_on(ch, key as i32, vel as i32),
            Msg::Off(key) => synth.note_off(ch, key as i32),
            Msg::Bend(v) => synth.process_midi_message(ch, 0xE0, (v & 0x7F) as i32, (v >> 7) as i32),
        }
    }
    block(&mut synth, frames, &mut at);
    Ok([left, right])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One bar of quarter notes at 120 bpm on a standard-tuned guitar track.
    fn guitar(notes: Vec<Vec<Note>>) -> Score {
        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        let beats = notes.into_iter().map(|notes| Beat { dur: Duration::plain(4), notes, text: None }).collect();
        Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            bars: vec![bar],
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
            drums: vec![],
            source: None,
        }
    }

    fn ons(ev: &[Ev]) -> Vec<(f64, u8, u8)> {
        ev.iter()
            .filter_map(|&(t, ch, m)| match m {
                Msg::On(k, _) => Some((t, ch, k)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hammer_ons_bend_the_ringing_note() {
        let mut a = Note::new(3, 5);
        a.hammer = true;
        let b = Note::new(3, 7);
        let ev = events(&guitar(vec![vec![a], vec![b]]), Part::Track(0));
        // struck once, on a G string channel, then bent up two semitones
        assert_eq!(ons(&ev), vec![(0.0, 4, 60)]);
        let up = ev.iter().find(|e| e.0 >= 0.5 && matches!(e.2, Msg::Bend(_))).unwrap();
        assert_eq!(up.2, Msg::Bend(bend_value(2.0)));
        assert!(ev.iter().all(|e| e.1 == 4));
    }

    #[test]
    fn strings_bend_alone_and_palm_mutes_are_short() {
        let mut bent = Note::new(2, 8);
        bent.bend = Some(Bend::up(2.0));
        let mut pm = Note::new(6, 0);
        pm.palm_mute = true;
        let ev = events(&guitar(vec![vec![bent, pm]]), Part::Track(0));
        assert_eq!(ons(&ev), vec![(0.0, 2, 67), (0.0, 11, 40)]);
        // the bend goes on the B string's channel only, up to a whole step
        let bends: Vec<u16> = ev.iter().filter_map(|e| if let Msg::Bend(v) = e.2 { Some(v) } else { None }).collect();
        assert!(ev.iter().filter(|e| matches!(e.2, Msg::Bend(_))).all(|e| e.1 == 2));
        assert_eq!(bends.iter().max(), Some(&bend_value(2.0)));
        let off = ev.iter().find(|e| e.1 == 11 && matches!(e.2, Msg::Off(_))).unwrap();
        assert!(off.0 <= PALM + 1e-9, "{}", off.0);
    }

    #[test]
    fn a_new_note_leaves_the_bent_one_alone() {
        let mut bent = Note::new(2, 8);
        bent.bend = Some(Bend::up(2.0));
        let ev = events(&guitar(vec![vec![bent], vec![Note::new(2, 5)]]), Part::Track(0));
        // the second note on the other B string channel, the first one's bend untouched
        assert_eq!(ons(&ev), vec![(0.0, 2, 67), (0.5, 3, 64)]);
        assert!(!ev.iter().any(|e| e.1 == 2 && e.0 >= 0.5 && matches!(e.2, Msg::Bend(_))));
    }

    #[test]
    fn bends_sound_bent() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/sounds/basic.sf2");
        let Ok(bytes) = std::fs::read(path) else { return };
        let font = load(&bytes).unwrap();
        let clean = Preset { bank: 0, preset: 27, name: String::new() };
        // A (440 Hz) on the high E string, held for the bar, bent a whole step in its second half
        let mut n = Note::new(1, 5);
        let at = |at: f32, semitones: f32| BendPoint { at, semitones };
        n.bend = Some(Bend { points: vec![at(0.0, 0.0), at(0.5, 0.0), at(0.75, 2.0), at(1.0, 2.0)] });
        let mut s = guitar(vec![vec![n]]);
        s.tracks[0].bars[0].beats[0].dur = Duration::plain(1);
        let rate = 44_100;
        let [l, _] = render(&s, Part::Track(0), &font, &clean, rate, rate as usize * 2).unwrap();
        let pitch = |a: f64| {
            let x = &l[(a * rate as f64) as usize..((a + 0.1) * rate as f64) as usize];
            let c = |lag: usize| x.iter().zip(&x[lag..]).map(|(p, q)| p * q).sum::<f32>();
            rate as f64 / (60..200).max_by(|&a, &b| c(a).total_cmp(&c(b))).unwrap() as f64
        };
        assert!((pitch(0.1) - 440.0).abs() < 10.0, "{}", pitch(0.1));
        assert!((pitch(1.6) - 493.9).abs() < 12.0, "{}", pitch(1.6));
    }

    #[test]
    fn plays_the_built_in_sounds() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/sounds/basic.sf2");
        let Ok(bytes) = std::fs::read(path) else { return };
        let font = load(&bytes).unwrap();
        let ps = presets(&font);
        assert!(ps.iter().any(|p| p.bank == 128), "{ps:?}");
        assert!(ps.iter().any(|p| p.bank == 0 && p.preset == 33), "{ps:?}");

        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        let beat = |notes: Vec<Note>| Beat { dur: Duration::plain(4), notes, text: None };
        let kick = Note::new(1, 36);
        let snare = Note::new(1, 38);
        let mut s = Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            bars: vec![bar],
            tracks: vec![],
            drums: vec![Track {
                name: "Drums".into(),
                instrument: Instrument::Drums,
                stem: None,
                strings: vec![],
                frets: 0,
                capo: 0,
                program: 0,
                bars: vec![Bar {
                    beats: vec![
                        beat(vec![kick.clone()]),
                        beat(vec![snare.clone()]),
                        beat(vec![kick]),
                        beat(vec![snare]),
                    ],
                }],
            }],
            source: None,
        };
        let kit = ps.iter().find(|p| p.bank == 128).unwrap();
        let [l, _] = render(&s, Part::Drums(0), &font, kit, 22_050, 22_050 * 3).unwrap();
        let loud = |a: usize, b: usize| l[a..b].iter().fold(0f32, |m, x| m.max(x.abs()));
        // a hit on every beat, quiet before the first
        assert!(loud(0, 10) < 1e-3);
        for k in 0..4 {
            let at = k * 11_025;
            assert!(loud(at, at + 2000) > 0.02, "beat {k}: {}", loud(at, at + 2000));
        }
        s.drums.clear();
        assert!(render(&s, Part::Drums(0), &font, kit, 22_050, 100).is_ok());
    }
}
