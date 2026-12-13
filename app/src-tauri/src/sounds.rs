//! Sounds for playing tabs: the plucked-string synth, the small SoundFont built into the app (a
//! drum kit and a few guitars and basses from GeneralUser GS), and fonts downloaded on demand
//! (Settings → Models), each with its own presets. A part of a tab is played with a `Voice`.

use crate::models;
use anyhow::{Context, Result};
use score::sound::{self, Font, Part, Preset};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The built-in set, cut from GeneralUser GS by tools/soundfont/subset.py.
const BASIC: &[u8] = include_bytes!("../sounds/basic.sf2");
pub const BASIC_ID: &str = "basic";

/// Downloadable fonts: the model id and its file.
const DOWNLOADS: &[(&str, &str)] = &[("sounds_gugs", "GeneralUser-GS.sf2")];

/// How a part is played.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Voice {
    /// The plucked-string synth (guitars and basses only).
    Pluck,
    Font {
        pack: String,
        bank: u16,
        preset: u8,
    },
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pack {
    pub id: String,
    pub builtin: bool,
    pub presets: Vec<Preset>,
}

#[derive(Default)]
pub struct Sounds {
    fonts: Mutex<HashMap<String, Arc<Font>>>,
}

impl Sounds {
    /// The font of a pack, loaded once.
    pub fn font(&self, models_dir: &Path, id: &str) -> Result<Arc<Font>> {
        if let Some(f) = self.fonts.lock().unwrap().get(id) {
            return Ok(f.clone());
        }
        let f = if id == BASIC_ID {
            sound::load(BASIC)?
        } else {
            let (_, file) = DOWNLOADS.iter().find(|(m, _)| *m == id).with_context(|| format!("no sound set {id}"))?;
            ensure_installed(models_dir, id)?;
            let bytes = std::fs::read(models_dir.join(file)).with_context(|| format!("reading {file}"))?;
            sound::load(&bytes)?
        };
        self.fonts.lock().unwrap().insert(id.to_string(), f.clone());
        Ok(f)
    }

    /// The packs that can be played now: the built-in one, then those downloaded.
    pub fn packs(&self, models_dir: &Path) -> Vec<Pack> {
        let mut ids = vec![BASIC_ID.to_string()];
        ids.extend(DOWNLOADS.iter().filter(|(m, _)| models::installed(models_dir, m)).map(|(m, _)| m.to_string()));
        ids.into_iter()
            .filter_map(|id| {
                let f = self.font(models_dir, &id).ok()?;
                Some(Pack { builtin: id == BASIC_ID, presets: sound::presets(&f), id })
            })
            .collect()
    }

    /// Forgets a pack's font (after it was removed).
    pub fn forget(&self, id: &str) {
        self.fonts.lock().unwrap().remove(id);
    }
}

fn ensure_installed(dir: &Path, id: &str) -> Result<()> {
    anyhow::ensure!(models::installed(dir, id), "this sound set isn't downloaded; get it in Settings → Models");
    Ok(())
}

/// The voice a part gets unless chosen: the built-in kit, or the built-in guitar or bass nearest
/// the track's own General MIDI program.
pub fn default_voice(score: &score::Score, part: Part) -> Voice {
    let (bank, preset) = match part {
        Part::Drums(_) => (128, 0),
        Part::Track(ti) => {
            let t = &score.tracks[ti];
            match (t.instrument, t.program) {
                (score::Instrument::Bass, 34) => (0, 34),
                (score::Instrument::Bass, _) => (0, 33),
                (_, 24..=25) => (0, 25),
                (_, 29..=30) => (0, 30),
                _ => (0, 27),
            }
        }
    };
    Voice::Font { pack: BASIC_ID.into(), bank, preset }
}

/// A part as stereo audio, `frames` long at `rate`.
pub fn render(
    sounds: &Sounds,
    models_dir: &Path,
    score: &score::Score,
    part: Part,
    voice: &Voice,
    rate: u32,
    frames: usize,
) -> Result<[Vec<f32>; 2]> {
    match (voice, part) {
        (Voice::Pluck, Part::Track(ti)) => {
            let mono = score::synth::render_track(score, ti, rate, frames);
            Ok([mono.clone(), mono])
        }
        (Voice::Pluck, Part::Drums(_)) => {
            render(sounds, models_dir, score, part, &default_voice(score, part), rate, frames)
        }
        (Voice::Font { pack, bank, preset }, _) => {
            let font = sounds.font(models_dir, pack)?;
            let p = Preset { bank: *bank, preset: *preset, name: String::new() };
            let [mut l, mut r] = sound::render(score, part, &font, &p, rate, frames)?;
            // the fonts play quieter than the stems; bring them up to sit beside them
            for x in l.iter_mut().chain(r.iter_mut()) {
                *x *= 1.6;
            }
            Ok([l, r])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_set_has_a_kit_guitars_and_basses() {
        let s = Sounds::default();
        let packs = s.packs(Path::new("/nonexistent"));
        assert_eq!(packs.len(), 1);
        let p = &packs[0].presets;
        assert!(p.iter().any(|x| x.bank == 128 && x.preset == 0));
        for g in [25, 27, 30, 33, 34] {
            assert!(p.iter().any(|x| x.bank == 0 && x.preset == g), "{g}: {p:?}");
        }
    }
}
