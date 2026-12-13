//! Plays a track of a score with a SoundFont (sampled instruments and drum kits), through
//! rustysynth. The fretted tracks play the notes the plucked-string synth would (ties held,
//! hammer-ons not struck again); a drum track strikes each note's percussion key on the drum
//! channel, its kit chosen by preset.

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

/// (time, on, key, velocity) on one channel.
type Ev = (f64, bool, u8, u8);

fn events(score: &Score, part: Part) -> Vec<Ev> {
    let mut out: Vec<Ev> = Vec::new();
    match part {
        Part::Track(ti) => {
            for (start, end, pitch) in crate::synth::plucks(score, ti) {
                let key = pitch.round().clamp(0.0, 127.0) as u8;
                out.push((start, true, key, 96));
                out.push((end.max(start + 0.03), false, key, 0));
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
                        out.push((t, true, n.fret.min(127), vel));
                        out.push((t + 0.25, false, n.fret.min(127), 0));
                    }
                }
            }
        }
    }
    // offs before ons at the same moment, so a note struck again sounds again
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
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
    let drums = matches!(part, Part::Drums(_));
    let ch = if drums { 9 } else { 0 };
    // bank select (MSB), then the program
    if !drums {
        synth.process_midi_message(ch, 0xB0, 0x00, (preset.bank.min(127)) as i32);
    }
    synth.process_midi_message(ch, 0xC0, preset.preset as i32, 0);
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
    for (t, on, key, vel) in events(score, part) {
        let frame = ((t * rate as f64) as usize).min(frames);
        block(&mut synth, frame, &mut at);
        if on {
            synth.note_on(ch, key as i32, vel as i32);
        } else {
            synth.note_off(ch, key as i32);
        }
    }
    block(&mut synth, frames, &mut at);
    Ok([left, right])
}

#[cfg(test)]
mod tests {
    use super::*;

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
