//! Sounds for playing tabs: the plucked-string synth, the small SoundFont built into the app (a
//! drum kit and a few guitars and basses from GeneralUser GS), and single sounds downloaded on
//! demand from the whole GeneralUser GS. Only the font's preset table (a few hundred kilobytes)
//! is fetched to list what there is; a sound then comes by HTTP range requests for just its
//! samples (crates/score sf2.rs) and is kept as a small font of its own. A part of a tab is
//! played with a `Voice`.

use crate::models::{self, Source};
use crate::{err, AppState, CmdResult};
use anyhow::{bail, ensure, Context, Result};
use score::sf2;
use score::sound::{self, Font, Part, Preset};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{Emitter, Manager};

/// The built-in set, cut from GeneralUser GS by tools/soundfont/subset.py.
const BASIC: &[u8] = include_bytes!("../sounds/basic.sf2");
pub const BASIC_ID: &str = "basic";

/// The font single sounds come from: GeneralUser GS 2.0.3 at a fixed revision of a public copy
/// (its licence asks for copies, not links to the author's own downloads).
const REMOTE_ID: &str = "gugs";
const REMOTE_URL: &str =
    "https://huggingface.co/Audante/GeneralUser-GS-2.0.3/resolve/b9156e8d5220f7e8e56c4b157d9fbe35821a9efb/GeneralUser-GS.sf2";
const REMOTE_SIZE: u64 = 32_319_396;

/// How a part is played.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Voice {
    /// The plucked-string synth (guitars and basses only).
    Pluck,
    Font {
        pack: String,
        bank: u16,
        preset: u8,
    },
    /// A modelled instrument: strings, pickups, amp and cabinet worked out, no samples. `preset`
    /// names one of `score::model::Model::presets`; `tone`, when set, is that preset with its
    /// knobs moved.
    Model {
        preset: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<score::model::Model>,
    },
    /// A modelled instrument through a rig of pedals, amp, cabinet and room. `preset` names one
    /// of `score::rig::Rig::presets`; `rig`, when set, is the rig as the player changed it.
    Rig {
        preset: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rig: Option<score::rig::Rig>,
    },
}

/// A font that can play now, with its sounds.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pack {
    pub id: String,
    pub builtin: bool,
    pub presets: Vec<Preset>,
}

/// What a sound is for, as the manager groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Group {
    Drums,
    Guitar,
    Bass,
}

fn group(bank: u16, preset: u8) -> Option<Group> {
    match (bank, preset) {
        (128, _) => Some(Group::Drums),
        (0, 24..=31) => Some(Group::Guitar),
        (0, 32..=39) => Some(Group::Bass),
        _ => None,
    }
}

/// A sound in the manager.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub group: Group,
    pub bank: u16,
    pub preset: u8,
    pub name: String,
    /// Download size; 0 when built in.
    pub bytes: u64,
    pub builtin: bool,
    pub installed: bool,
    /// The pack to play it from, once it can be played.
    pub pack: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub sounds: Vec<Entry>,
    /// False when the list of sounds to download couldn't be fetched (only what's here is shown).
    pub online: bool,
}

/// The remote font's layout and preset table, kept after the first look.
#[derive(Serialize, Deserialize)]
struct Remote {
    layout: sf2::Layout,
    pdta: Vec<u8>,
}

type RemoteTable = Arc<(sf2::Layout, sf2::Table)>;

pub struct Sounds {
    dir: PathBuf,
    fonts: Mutex<HashMap<String, Arc<Font>>>,
    remote: Mutex<Option<RemoteTable>>,
    /// The amps and cabinets rigs borrow.
    pub tones: crate::tones::Tones,
}

fn pack_id(bank: u16, preset: u8) -> String {
    format!("{REMOTE_ID}/{bank}-{preset}")
}

fn parse_pack(id: &str) -> Option<(u16, u8)> {
    let (b, p) = id.strip_prefix(REMOTE_ID)?.strip_prefix('/')?.split_once('-')?;
    Some((b.parse().ok()?, p.parse().ok()?))
}

impl Sounds {
    pub fn new(dir: PathBuf) -> Sounds {
        let tones = crate::tones::Tones::new(crate::tones::tones_dir(&dir));
        Sounds { dir, fonts: Mutex::default(), remote: Mutex::default(), tones }
    }

    fn remote_dir(&self) -> PathBuf {
        self.dir.join(REMOTE_ID)
    }

    fn sound_path(&self, bank: u16, preset: u8) -> PathBuf {
        self.remote_dir().join(format!("{bank}-{preset}.sf2"))
    }

    /// The font of a pack, loaded once.
    pub fn font(&self, id: &str) -> Result<Arc<Font>> {
        if let Some(f) = self.fonts.lock().unwrap().get(id) {
            return Ok(f.clone());
        }
        let f = if id == BASIC_ID {
            sound::load(BASIC)?
        } else {
            let (bank, preset) = parse_pack(id).with_context(|| format!("no sound set {id}"))?;
            let path = self.sound_path(bank, preset);
            ensure!(path.is_file(), "this sound isn't downloaded; get it in Settings → Sounds");
            sound::load(&std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?)?
        };
        self.fonts.lock().unwrap().insert(id.to_string(), f.clone());
        Ok(f)
    }

    /// The downloaded sounds, (bank, preset), from the files.
    fn installed(&self) -> Vec<(u16, u8)> {
        let Ok(rd) = std::fs::read_dir(self.remote_dir()) else { return Vec::new() };
        let mut v: Vec<(u16, u8)> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let (b, p) = name.strip_suffix(".sf2")?.split_once('-')?;
                Some((b.parse().ok()?, p.parse().ok()?))
            })
            .collect();
        v.sort();
        v
    }

    fn builtin_presets(&self) -> Vec<Preset> {
        self.font(BASIC_ID).map(|f| sound::presets(&f)).unwrap_or_default()
    }

    /// The packs that can be played now: the built-in one, then each downloaded sound.
    pub fn packs(&self) -> Vec<Pack> {
        let mut out = vec![Pack { id: BASIC_ID.into(), builtin: true, presets: self.builtin_presets() }];
        for (bank, preset) in self.installed() {
            let id = pack_id(bank, preset);
            if let Ok(f) = self.font(&id) {
                out.push(Pack { id, builtin: false, presets: sound::presets(&f) });
            }
        }
        out
    }

    /// The remote font's preset table: from disk, else fetched (the file's first kilobytes for
    /// its layout, then the table at its end) and kept.
    fn remote(&self, source: &Source) -> Result<RemoteTable> {
        if let Some(r) = self.remote.lock().unwrap().clone() {
            return Ok(r);
        }
        let cache = self.remote_dir().join("catalog.json");
        let r: Remote = match std::fs::read(&cache).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            Some(r) => r,
            None => {
                let agent = models::agent();
                let urls = models::hf_urls(REMOTE_URL, source);
                let none = AtomicBool::new(false);
                let head = range(&agent, &urls, 0, 8192, &none, |_| {})?;
                let mut layout = sf2::Layout::read(&head)?;
                let start = layout.pdta.0;
                ensure!(start < REMOTE_SIZE, "the sound list is not where it should be");
                let pdta = range(&agent, &urls, start, REMOTE_SIZE, &none, |_| {})?;
                layout.pdta.1 = pdta.len() as u64;
                let r = Remote { layout, pdta };
                std::fs::create_dir_all(self.remote_dir())?;
                std::fs::write(&cache, serde_json::to_vec(&r)?)?;
                r
            }
        };
        let table = sf2::Table::read(&r.pdta)?;
        let r = Arc::new((r.layout, table));
        *self.remote.lock().unwrap() = Some(r.clone());
        Ok(r)
    }

    /// Every drum kit, guitar and bass: built in, downloaded or to download.
    pub fn catalog(&self, source: &Source) -> Catalog {
        let installed = self.installed();
        let (remote, online) = match self.remote(source) {
            Ok(r) => (r.1.sounds(), true),
            Err(e) => {
                eprintln!("sound list: {e:#}");
                (Vec::new(), false)
            }
        };
        let mut sounds: Vec<Entry> = Vec::new();
        for p in self.builtin_presets() {
            if let Some(g) = group(p.bank, p.preset) {
                sounds.push(Entry {
                    group: g,
                    bank: p.bank,
                    preset: p.preset,
                    name: p.name,
                    bytes: 0,
                    builtin: true,
                    installed: true,
                    pack: Some(BASIC_ID.into()),
                });
            }
        }
        let mut add = |bank: u16, preset: u8, name: String, bytes: u64| {
            if sounds.iter().any(|s| s.bank == bank && s.preset == preset) {
                return;
            }
            let Some(g) = group(bank, preset) else { return };
            let have = installed.contains(&(bank, preset));
            sounds.push(Entry {
                group: g,
                bank,
                preset,
                name,
                bytes,
                builtin: false,
                installed: have,
                pack: have.then(|| pack_id(bank, preset)),
            });
        };
        for s in remote {
            add(s.bank, s.preset, s.name, s.bytes);
        }
        // downloaded earlier but not listed (offline): still there to play and remove
        for &(bank, preset) in &installed {
            if let Some(p) = self.font(&pack_id(bank, preset)).ok().and_then(|f| sound::presets(&f).into_iter().next())
            {
                add(bank, preset, p.name, 0);
            }
        }
        sounds.sort_by_key(|s| (s.group as u8, s.bank, s.preset));
        Catalog { sounds, online }
    }

    /// Downloads one sound: just its samples, out of the remote font.
    pub fn download(
        &self,
        bank: u16,
        preset: u8,
        source: &Source,
        mut progress: impl FnMut(u64, u64),
        cancel: &AtomicBool,
    ) -> Result<()> {
        let r = self.remote(source)?;
        let (layout, table) = (&r.0, &r.1);
        let ranges = table.ranges(&[(bank, preset)])?;
        let total: u64 = ranges.iter().map(|(a, b)| b - a).sum();
        let agent = models::agent();
        let urls = models::hf_urls(REMOTE_URL, source);
        let mut got = 0u64;
        progress(0, total);
        let mut fetched: Vec<((u64, u64), Vec<u8>)> = Vec::new();
        for &(a, b) in &ranges {
            let base = got;
            let bytes =
                range(&agent, &urls, layout.smpl.0 + a, layout.smpl.0 + b, cancel, |n| progress(base + n, total))?;
            got += bytes.len() as u64;
            fetched.push(((a, b), bytes));
        }
        let font = table.subset(&layout.info, &[(bank, preset)], |a, b| {
            let ((ra, _), bytes) =
                fetched.iter().find(|((x, y), _)| *x <= a && b <= *y).context("a sample wasn't fetched")?;
            Ok(bytes[(a - ra) as usize..(b - ra) as usize].to_vec())
        })?;
        // it must play before it's kept
        let f = sound::load(&font)?;
        ensure!(sound::presets(&f).len() == 1, "the downloaded sound is damaged");
        std::fs::create_dir_all(self.remote_dir())?;
        let path = self.sound_path(bank, preset);
        let part = path.with_extension("part");
        std::fs::write(&part, &font)?;
        std::fs::rename(&part, &path)?;
        Ok(())
    }

    pub fn remove(&self, bank: u16, preset: u8) -> Result<()> {
        let path = self.sound_path(bank, preset);
        if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("could not delete {}", path.display()))?;
        }
        self.fonts.lock().unwrap().remove(&pack_id(bank, preset));
        Ok(())
    }
}

/// Bytes `start..end` of the file, from the first address that answers with them.
fn range(
    agent: &ureq::Agent,
    urls: &[String],
    start: u64,
    end: u64,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> Result<Vec<u8>> {
    let mut tried = Vec::new();
    for url in urls {
        let resp = match agent.get(url).header("Range", &format!("bytes={start}-{}", end - 1)).call() {
            Ok(r) => r,
            Err(e) => {
                tried.push(format!("{url}: {e}"));
                continue;
            }
        };
        if resp.status() != 206 {
            tried.push(format!("{url}: no partial downloads (HTTP {})", resp.status()));
            continue;
        }
        let mut body = resp.into_body().into_with_config().limit(u64::MAX).reader();
        let mut out = Vec::with_capacity((end - start) as usize);
        let mut buf = vec![0u8; 1 << 16];
        loop {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            let n = body.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n]);
            progress(out.len() as u64);
        }
        ensure!(
            out.len() as u64 == end - start,
            "the download arrived incomplete ({} of {} bytes)",
            out.len(),
            end - start
        );
        return Ok(out);
    }
    bail!("could not reach the sound library: {}. Try another download source in Settings → Models", tried.join("; "))
}

/// The voice a part gets unless chosen: the built-in kit for drums; for electric guitars and
/// basses, the rig preset nearest the track's General MIDI program (clean, crunch, lead; finger or
/// pick bass); acoustic guitars, which the rig doesn't model, keep the built-in sampled ones.
pub fn default_voice(score: &score::Score, part: Part) -> Voice {
    match part {
        Part::Drums(_) => Voice::Font { pack: BASIC_ID.into(), bank: 128, preset: 0 },
        Part::Track(ti) => {
            let t = &score.tracks[ti];
            match (t.instrument, t.program) {
                (score::Instrument::Bass, _) => {
                    Voice::Rig { preset: score::model::Model::preset_for(t).into(), rig: None }
                }
                (_, 24..=25) => font_voice(score, part),
                _ => Voice::Rig { preset: score::model::Model::preset_for(t).into(), rig: None },
            }
        }
    }
}

/// The built-in sampled sound nearest a part: the kit, or the guitar or bass nearest the track's
/// own General MIDI program.
pub fn font_voice(score: &score::Score, part: Part) -> Voice {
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
        (Voice::Pluck, Part::Drums(_)) => render(sounds, score, part, &default_voice(score, part), rate, frames),
        (Voice::Rig { .. }, Part::Drums(_)) => render(sounds, score, part, &default_voice(score, part), rate, frames),
        (Voice::Rig { preset, rig }, Part::Track(ti)) => {
            let rig = match rig {
                Some(r) => r.clone(),
                None => rig_preset(preset).unwrap_or_else(|| score::rig::Rig::for_track(&score.tracks[ti])),
            };
            Ok(louder(render_rig(sounds, score, part, &rig, rate, frames)?))
        }
        (Voice::Model { .. }, Part::Drums(_)) => render(sounds, score, part, &default_voice(score, part), rate, frames),
        (Voice::Model { preset, tone }, Part::Track(ti)) => {
            let model = match tone {
                Some(m) => m.clone(),
                None => score::model::Model::preset(preset)
                    .unwrap_or_else(|| score::model::Model::for_track(&score.tracks[ti])),
            };
            Ok(louder(score::model::render_model(score, part, &model, None, rate, frames)))
        }
        (Voice::Font { pack, bank, preset }, _) => {
            let font = sounds.font(pack)?;
            let p = Preset { bank: *bank, preset: *preset, name: String::new() };
            Ok(louder(sound::render(score, part, &font, &p, rate, frames)?))
        }
    }
}

/// A rig, with the capture and the impulse response it borrows from the tones.
fn render_rig(
    sounds: &Sounds,
    score: &score::Score,
    part: Part,
    rig: &score::rig::Rig,
    rate: u32,
    frames: usize,
) -> Result<[Vec<f32>; 2]> {
    use score::rig::{Amp, Cab, Hooks};
    let (model, slim) = match &rig.amp {
        Amp::External { id, .. } => (Some(sounds.tones.model(id)?), sounds.tones.slim(id)),
        _ => (None, 1.0),
    };
    let ir = match &rig.cab {
        Cab::Ir { id } => Some(sounds.tones.ir(id, rate)?),
        _ => None,
    };
    let failed: Mutex<Option<anyhow::Error>> = Mutex::default();
    let amp = |x: &mut [f32]| {
        if let Some(m) = &model {
            let t = std::time::Instant::now();
            let r = crate::tones::play(m, x, rate, slim);
            if std::env::var("PRISJAM_TIMING").is_ok() {
                eprintln!("  capture: {:.2} s", t.elapsed().as_secs_f32());
            }
            if let Err(e) = r {
                failed.lock().unwrap().get_or_insert(e);
            }
        }
    };
    let hooks =
        Hooks { amp: model.is_some().then_some(&amp as &score::rig::AmpHook), ir: ir.as_deref().map(|v| &v[..]) };
    let t = std::time::Instant::now();
    let out = score::rig::render_rig(score, part, rig, &hooks, rate, frames);
    if std::env::var("PRISJAM_TIMING").is_ok() {
        eprintln!("rig {part:?}: {:.2} s", t.elapsed().as_secs_f32());
    }
    match failed.into_inner().unwrap() {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

/// The fonts and the models play quieter than the stems; bring them up to sit beside them.
fn louder([mut l, mut r]: [Vec<f32>; 2]) -> [Vec<f32>; 2] {
    for x in l.iter_mut().chain(r.iter_mut()) {
        *x *= 1.6;
    }
    [l, r]
}

#[cfg(test)]
pub fn demo_for_tests() -> (score::Score, Part) {
    demo(Group::Guitar)
}

/// A few seconds to hear a sound by: a rock beat and a fill for a kit, chords and a riff for a
/// guitar, a line for a bass.
fn demo(group: Group) -> (score::Score, Part) {
    use score::{Bar, Beat, Duration, Instrument, MasterBar, Note, Score, Track};
    let beat = |value: u8, notes: Vec<Note>| Beat { dur: Duration::plain(value), notes, text: None };
    let notes = |v: &[(u8, u8)]| v.iter().map(|&(s, f)| Note::new(s, f)).collect::<Vec<_>>();
    let track = |instrument, strings: Vec<u8>, bars| Track {
        name: String::new(),
        instrument,
        stem: None,
        strings,
        frets: 24,
        capo: 0,
        program: 0,
        bars,
    };
    let mut score = Score {
        title: String::new(),
        artist: String::new(),
        tempo: 100.0,
        bars: vec![MasterBar::new(4, 4), MasterBar::new(4, 4)],
        tracks: vec![],
        drums: vec![],
        source: None,
    };
    match group {
        Group::Drums => {
            let k = |keys: &[u8]| keys.iter().enumerate().map(|(i, &k)| Note::new(i as u8 + 1, k)).collect::<Vec<_>>();
            let groove = Bar {
                beats: vec![
                    beat(8, k(&[36, 49])),
                    beat(8, k(&[42])),
                    beat(8, k(&[38, 42])),
                    beat(8, k(&[42])),
                    beat(8, k(&[36, 42])),
                    beat(8, k(&[36, 42])),
                    beat(8, k(&[38, 42])),
                    beat(8, k(&[46])),
                ],
            };
            let fill = Bar {
                beats: vec![
                    beat(8, k(&[36, 42])),
                    beat(8, k(&[42])),
                    beat(8, k(&[38, 42])),
                    beat(8, k(&[42])),
                    beat(16, k(&[50])),
                    beat(16, k(&[50])),
                    beat(16, k(&[47])),
                    beat(16, k(&[47])),
                    beat(16, k(&[43])),
                    beat(16, k(&[43])),
                    beat(8, k(&[36, 49])),
                ],
            };
            score.drums.push(track(Instrument::Drums, vec![], vec![groove, fill]));
            (score, Part::Drums(0))
        }
        Group::Guitar => {
            let g = notes(&[(6, 3), (5, 2), (4, 0), (3, 0), (2, 0), (1, 3)]);
            let c = notes(&[(5, 3), (4, 2), (3, 0), (2, 1), (1, 0)]);
            let chords =
                Bar { beats: vec![beat(4, g.clone()), beat(8, g), beat(8, c.clone()), beat(4, c.clone()), beat(4, c)] };
            let riff = Bar {
                beats: [(5, 0), (5, 2), (4, 0), (4, 2), (3, 0), (3, 2), (4, 2), (4, 0)]
                    .iter()
                    .map(|&n| beat(8, notes(&[n])))
                    .collect(),
            };
            score.tracks.push(track(Instrument::Guitar, vec![64, 59, 55, 50, 45, 40], vec![chords, riff]));
            (score, Part::Track(0))
        }
        Group::Bass => {
            let line = |frets: &[(u8, u8)]| Bar { beats: frets.iter().map(|&n| beat(8, notes(&[n]))).collect() };
            let a = line(&[(3, 0), (3, 0), (3, 7), (3, 0), (4, 3), (4, 3), (4, 5), (4, 7)]);
            let b = line(&[(3, 3), (3, 3), (3, 5), (3, 3), (2, 0), (2, 2), (3, 5), (3, 2)]);
            score.tracks.push(track(Instrument::Bass, vec![43, 38, 33, 28], vec![a, b]));
            (score, Part::Track(0))
        }
    }
}

/// 16-bit stereo WAV.
fn wav(ch: &[Vec<f32>; 2], rate: u32) -> Vec<u8> {
    let n = ch[0].len();
    let data = (n * 4) as u32;
    let mut out = Vec::with_capacity(44 + n * 4);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&2u16.to_le_bytes()); // stereo
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for i in 0..n {
        for c in ch {
            out.extend_from_slice(&((c[i].clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    out
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SoundProgress {
    bank: u16,
    preset: u8,
    done: u64,
    total: u64,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(err)
}

/// The fonts that can play tabs now, with their sounds.
#[tauri::command]
pub async fn sounds_list(app: tauri::AppHandle) -> CmdResult<Vec<Pack>> {
    blocking(move || Ok(app.state::<Sounds>().packs())).await
}

/// A modelled instrument's preset, with its settings (the start of the tone panel).
#[derive(Debug, Clone, Serialize)]
pub struct ModelPreset {
    id: &'static str,
    model: score::model::Model,
}

/// A rig preset, with its pedals, amp and cabinet (the start of the rig drawer).
#[derive(Debug, Clone, Serialize)]
pub struct RigPreset {
    id: &'static str,
    rig: score::rig::Rig,
}

/// The rig presets: the score crate's, the guitars' played through the amp captures and cabinets
/// that come with Prisjam (`tones::BUILTIN`); the basses keep the modelled bass amp (no bass
/// capture comes with Prisjam yet).
pub fn rig_presets() -> Vec<(&'static str, score::rig::Rig)> {
    use score::rig::{Amp, Cab, Effect};
    let mut out: Vec<_> = score::rig::Rig::presets()
        .into_iter()
        .map(|(id, mut rig)| {
            let (amp, input, cab) = match id {
                // measured on a guitar-level sine (tones.rs `builtin_drive`): the solid-state amp
                // is the one that stays clean; the Deluxe capture is a cranked one, crunch; the
                // overdrive capture cleans up when played softly; the 5153 is saturated throughout
                "electric-clean" | "clean-chorus" | "ambient" => ("jc", 0.5, "celestion"),
                "electric-crunch" => ("deluxe", 0.5, "celestion"),
                "blues-drive" => ("dumble", 0.55, "celestion"),
                "electric-lead" => ("jcm", 0.7, "celestion"),
                "fuzz-lead" => ("jcm", 0.45, "celestion"),
                "metal" => ("5153", 0.5, "mesa"),
                _ => return (id, rig),
            };
            rig.amp = Amp::External { id: format!("builtin/{amp}"), input };
            rig.cab = Cab::Ir { id: format!("builtin/{cab}") };
            // the overdrive capture and the boosted high-gain one have their drive already
            if matches!(id, "blues-drive" | "metal") {
                rig.before.retain(|p| !matches!(p.effect, Effect::Overdrive { .. }));
            }
            (id, rig)
        })
        .collect();
    out.extend(styles());
    out
}

/// Rigs after a style's records. Southern rock, the early-1970s sound of a single-coil guitar
/// into a valve amp turned up only part way: bright, clear, a crunch that cleans up as the hand
/// eases off, a little studio compression and plate reverb; leads pushed harder into a British
/// amp, with a short echo. The rhythm plays the overdrive capture, the one that cleans up when
/// played softly (the British one is crunchy however softly it is played: `builtin_drive`).
fn styles() -> Vec<(&'static str, score::rig::Rig)> {
    use score::model::{ModelInstrument, Pickup};
    use score::rig::{Amp, Cab, Double, Effect, Guitar, Pedal, Rig};
    let p = |effect| Pedal { on: true, effect };
    let electric = |pickup, attack| Guitar { instrument: ModelInstrument::Electric, pickup, attack };
    let british = |input| Amp::External { id: "builtin/jcm".into(), input };
    let cab = || Cab::Ir { id: "builtin/celestion".into() };
    vec![
        (
            "southern-rhythm",
            Rig {
                guitar: electric(Pickup::Bridge, 0.6),
                before: vec![p(Effect::Compressor { sustain: 0.35, level: 0.5 })],
                amp: Amp::External { id: "builtin/dumble".into(), input: 0.45 },
                cab: cab(),
                after: vec![p(Effect::Reverb { size: 0.45, decay: 0.35, mix: 0.14 })],
                room: 0.4,
                double: Double::Off,
            },
        ),
        (
            "southern-lead",
            Rig {
                guitar: electric(Pickup::Bridge, 0.7),
                before: vec![p(Effect::Compressor { sustain: 0.4, level: 0.5 })],
                amp: british(0.62),
                cab: cab(),
                after: vec![
                    p(Effect::Delay { time_ms: 290.0, sync: None, feedback: 0.18, mix: 0.12 }),
                    p(Effect::Reverb { size: 0.5, decay: 0.4, mix: 0.16 }),
                ],
                room: 0.45,
                double: Double::Off,
            },
        ),
    ]
}

pub fn rig_preset(id: &str) -> Option<score::rig::Rig> {
    rig_presets().into_iter().find(|(k, _)| *k == id).map(|(_, r)| r)
}

/// The rig presets.
#[tauri::command]
pub fn sounds_rigs() -> Vec<RigPreset> {
    rig_presets().into_iter().map(|(id, rig)| RigPreset { id, rig }).collect()
}

/// The modelled instruments' presets.
#[tauri::command]
pub fn sounds_models() -> Vec<ModelPreset> {
    score::model::Model::presets().iter().map(|(id, m)| ModelPreset { id, model: m.clone() }).collect()
}

/// Every sound for the manager: built in, downloaded, or to download (the list is fetched once).
#[tauri::command]
pub async fn sounds_catalog(app: tauri::AppHandle, source: Option<Source>) -> CmdResult<Catalog> {
    blocking(move || Ok(app.state::<Sounds>().catalog(&source.unwrap_or_default()))).await
}

/// Downloads one sound, sending `sound-progress` as it comes; `sounds_cancel` stops it.
#[tauri::command]
pub async fn sounds_download(app: tauri::AppHandle, bank: u16, preset: u8, source: Option<Source>) -> CmdResult<()> {
    let key = format!("sound:{bank}-{preset}");
    let cancel = Arc::new(AtomicBool::new(false));
    app.state::<AppState>().cancels.lock().unwrap().insert(key.clone(), cancel.clone());
    let app2 = app.clone();
    let res = blocking(move || {
        let mut last = u64::MAX;
        app2.state::<Sounds>().download(
            bank,
            preset,
            &source.unwrap_or_default(),
            |done, total| {
                let pct = done * 100 / total.max(1);
                if pct != last {
                    last = pct;
                    let _ = app2.emit("sound-progress", SoundProgress { bank, preset, done, total });
                }
            },
            &cancel,
        )
    })
    .await;
    app.state::<AppState>().cancels.lock().unwrap().remove(&key);
    res
}

#[tauri::command]
pub fn sounds_cancel(state: tauri::State<'_, AppState>, bank: u16, preset: u8) {
    if let Some(c) = state.cancels.lock().unwrap().get(&format!("sound:{bank}-{preset}")) {
        c.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub async fn sounds_remove(app: tauri::AppHandle, bank: u16, preset: u8) -> CmdResult<()> {
    blocking(move || app.state::<Sounds>().remove(bank, preset)).await
}

/// A few seconds of a sound, as a WAV file.
#[tauri::command]
pub async fn sounds_preview(
    app: tauri::AppHandle,
    pack: String,
    bank: u16,
    preset: u8,
) -> CmdResult<tauri::ipc::Response> {
    blocking(move || {
        let g = group(bank, preset).context("no demo for this sound")?;
        let (score, part) = demo(g);
        let rate = 44_100;
        let frames = ((score::synth::length(&score) + 1.0) * rate as f64) as usize;
        let ch = render(&app.state::<Sounds>(), &score, part, &Voice::Font { pack, bank, preset }, rate, frames)?;
        Ok(tauri::ipc::Response::new(wav(&ch, rate)))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a part's time goes: `PRISJAM_TAB=… PRISJAM_PART=2 cargo test … --ignored rig_stages --nocapture`
    #[test]
    #[ignore]
    fn rig_stages() {
        let Ok(path) = std::env::var("PRISJAM_TAB") else { return };
        let ti: usize = std::env::var("PRISJAM_PART").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        let (score, _) = score::read(&std::fs::read(&path).unwrap()).unwrap();
        let sounds = Sounds::new(PathBuf::from("/nonexistent"));
        let rate = 44_100;
        let frames = (score::synth::length(&score) * rate as f64) as usize;
        let v = default_voice(&score, Part::Track(ti));
        let Voice::Rig { preset, .. } = &v else { return eprintln!("{v:?}") };
        let rig = rig_preset(preset).unwrap();
        eprintln!("track {ti} {:?} program {}: {preset}", score.tracks[ti].instrument, score.tracks[ti].program);
        let t = std::time::Instant::now();
        let mut x = score::rig::di(&score, ti, &rig, 0, 0.0, rate, frames);
        eprintln!("di {:.2}", t.elapsed().as_secs_f32());
        let t = std::time::Instant::now();
        score::rig::amp_and_cab(&mut x, &rig, &score::rig::Hooks::default(), rate);
        eprintln!("amp+cab (no hooks) {:.2}", t.elapsed().as_secs_f32());
        let t = std::time::Instant::now();
        let _ = score::rig::finish(vec![x.clone(), x], &score, &rig, rate);
        eprintln!("finish {:.2}", t.elapsed().as_secs_f32());
        let _ = sounds;
    }

    /// How long a whole tab takes to play out with the default voices, beside the sampled ones:
    /// `PRISJAM_TAB=song.gp4 cargo test -p prisjam-app --release --lib -- --ignored default_voices_speed --nocapture`
    #[test]
    #[ignore]
    fn default_voices_speed() {
        let Ok(path) = std::env::var("PRISJAM_TAB") else { return };
        let (score, _) = score::read(&std::fs::read(&path).unwrap()).unwrap();
        let sounds = Sounds::new(PathBuf::from("/nonexistent"));
        let rate = 44_100;
        let frames = (score::synth::length(&score) * rate as f64) as usize;
        let parts: Vec<Part> = (0..score.tracks.len()).map(Part::Track).collect();
        for (i, t) in score.tracks.iter().enumerate() {
            eprintln!(
                "{i}: {:?} {:?} program {} -> {:?}",
                t.name,
                t.instrument,
                t.program,
                default_voice(&score, Part::Track(i))
            );
        }
        for (name, pick) in [("sampled", font_voice as fn(&score::Score, Part) -> Voice), ("default", default_voice)] {
            let t = std::time::Instant::now();
            std::thread::scope(|sc| {
                let jobs: Vec<_> = parts
                    .iter()
                    .map(|&p| {
                        let (sounds, score) = (&sounds, &score);
                        sc.spawn(move || render(sounds, score, p, &pick(score, p), rate, frames).unwrap())
                    })
                    .collect();
                jobs.into_iter().for_each(|j| {
                    j.join().unwrap();
                });
            });
            eprintln!(
                "{name}: {} parts, {:.0} s of music in {:.2} s",
                parts.len(),
                frames as f64 / rate as f64,
                t.elapsed().as_secs_f64()
            );
        }
    }

    /// A rig through a real capture and an impulse response, beside the built-in amp:
    /// `PRISJAM_NAM=capture.nam cargo test -p prisjam-app --release --lib -- --ignored rig_through_a_capture --nocapture`
    /// (writes both to target/nam-test to listen to).
    #[test]
    #[ignore]
    fn rig_through_a_capture() {
        let Ok(nam) = std::env::var("PRISJAM_NAM") else { return };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/nam-test");
        std::fs::create_dir_all(&out).unwrap();
        let dir = std::env::temp_dir().join(format!("prisjam-rig-nam-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sounds = Sounds::new(dir.clone());
        let amp = sounds.tones.import(std::path::Path::new(&nam)).unwrap();
        // a cabinet's rough response as an impulse response: a short, dark decay
        let ir_path = dir.join("cab.wav");
        let ir: Vec<f32> = (0..2400).map(|i| (-(i as f32) / 120.0).exp() * (i as f32 * 0.35).cos()).collect();
        audio_io::write_wav(&ir_path, &[ir], 48_000).unwrap();
        let cab = sounds.tones.import(&ir_path).unwrap();

        let (score, part) = demo(Group::Guitar);
        let rate = 44_100;
        let frames = ((score::synth::length(&score) + 1.0) * rate as f64) as usize;
        let builtin = score::rig::Rig::preset("metal").unwrap();
        let mut borrowed = builtin.clone();
        borrowed.amp = score::rig::Amp::External { id: amp.id.clone(), input: 0.5 };
        borrowed.cab = score::rig::Cab::Ir { id: cab.id.clone() };
        let rms = |c: &[Vec<f32>; 2]| (c[0].iter().map(|x| x * x).sum::<f32>() / c[0].len() as f32).sqrt();
        let peak = |c: &[Vec<f32>; 2]| c[0].iter().chain(&c[1]).fold(0f32, |m, x| m.max(x.abs()));
        let t = std::time::Instant::now();
        let a = render(&sounds, &score, part, &Voice::Rig { preset: "metal".into(), rig: Some(builtin) }, rate, frames)
            .unwrap();
        let ta = t.elapsed();
        let t = std::time::Instant::now();
        let b = render(
            &sounds,
            &score,
            part,
            &Voice::Rig { preset: "metal".into(), rig: Some(borrowed.clone()) },
            rate,
            frames,
        )
        .unwrap();
        let tb = t.elapsed();
        for input in [0.0, 1.0] {
            let mut r = borrowed.clone();
            r.amp = score::rig::Amp::External { id: amp.id.clone(), input };
            let c = render(&sounds, &score, part, &Voice::Rig { preset: "metal".into(), rig: Some(r) }, rate, frames)
                .unwrap();
            eprintln!("input {input}: rms {:.3} peak {:.3}", rms(&c), peak(&c));
            assert!(c[0].iter().all(|x| x.is_finite()));
        }
        eprintln!("built-in: rms {:.3} peak {:.3} in {ta:?}", rms(&a), peak(&a));
        eprintln!("capture + IR: rms {:.3} peak {:.3} in {tb:?}", rms(&b), peak(&b));
        assert!(b[0].iter().all(|x| x.is_finite()));
        audio_io::write_wav(&out.join("builtin-metal.wav"), &a, rate).unwrap();
        audio_io::write_wav(&out.join("capture-ir.wav"), &b, rate).unwrap();
        // a missing tone is said, not played silently
        let mut gone = borrowed;
        gone.amp = score::rig::Amp::External { id: "file/nothere".into(), input: 0.5 };
        assert!(render(&sounds, &score, part, &Voice::Rig { preset: "metal".into(), rig: Some(gone) }, rate, frames)
            .is_err());
    }

    #[test]
    fn the_built_in_set_has_a_kit_guitars_and_basses() {
        let s = Sounds::new(PathBuf::from("/nonexistent"));
        let packs = s.packs();
        assert_eq!(packs.len(), 1);
        let p = &packs[0].presets;
        assert!(p.iter().any(|x| x.bank == 128 && x.preset == 0));
        for g in [25, 27, 30, 33, 34] {
            assert!(p.iter().any(|x| x.bank == 0 && x.preset == g), "{g}: {p:?}");
        }
    }

    #[test]
    fn every_demo_sounds() {
        let s = Sounds::new(PathBuf::from("/nonexistent"));
        for (g, (bank, preset)) in [(Group::Drums, (128, 0)), (Group::Guitar, (0, 27)), (Group::Bass, (0, 33))] {
            let (score, part) = demo(g);
            let frames = (score::synth::length(&score) * 22_050.0) as usize;
            let v = Voice::Font { pack: BASIC_ID.into(), bank, preset };
            let [l, r] = render(&s, &score, part, &v, 22_050, frames).unwrap();
            let peak = l.iter().fold(0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.05, "{g:?}: {peak}");
            assert_eq!(wav(&[l, r], 22_050).len(), 44 + frames * 4);
        }
    }

    #[test]
    fn modelled_voices_play_and_round_trip() {
        let s = Sounds::new(PathBuf::from("/nonexistent"));
        for (g, id) in [(Group::Guitar, "electric-crunch"), (Group::Bass, "bass-finger")] {
            let (score, part) = demo(g);
            let frames = (score::synth::length(&score) * 22_050.0) as usize;
            let v = Voice::Model { preset: id.into(), tone: None };
            let [l, _] = render(&s, &score, part, &v, 22_050, frames).unwrap();
            let peak = l.iter().fold(0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.05, "{id}: {peak}");
        }
        for (g, id) in [(Group::Guitar, "metal"), (Group::Bass, "bass-drive")] {
            let (score, part) = demo(g);
            let frames = (score::synth::length(&score) * 22_050.0) as usize;
            let v = Voice::Rig { preset: id.into(), rig: rig_preset(id) };
            let [l, _] = render(&s, &score, part, &v, 22_050, frames).unwrap();
            let peak = l.iter().fold(0f32, |m, x| m.max(x.abs()));
            assert!(peak > 0.05, "{id}: {peak}");
            let back: Voice = serde_json::from_str(&serde_json::to_string(&v).unwrap()).unwrap();
            assert_eq!(back, v);
        }
        let json = r#"{"kind":"model","preset":"electric-lead"}"#;
        let v: Voice = serde_json::from_str(json).unwrap();
        assert_eq!(v, Voice::Model { preset: "electric-lead".into(), tone: None });
        assert_eq!(serde_json::to_string(&v).unwrap(), json);
    }

    /// Every rig preset plays the demo through its amp (capture or modelled) and cabinet, and the
    /// guitars' sit within a few decibels of each other.
    #[test]
    fn every_rig_preset_plays() {
        let s = Sounds::new(PathBuf::from("/nonexistent"));
        let mut levels = vec![];
        for (id, rig) in rig_presets() {
            let bass = rig.guitar.instrument == score::model::ModelInstrument::Bass;
            let (score, part) = demo(if bass { Group::Bass } else { Group::Guitar });
            let frames = (score::synth::length(&score) * 22_050.0) as usize;
            let [l, r] =
                render(&s, &score, part, &Voice::Rig { preset: id.into(), rig: None }, 22_050, frames).unwrap();
            assert!(l.iter().chain(&r).all(|x| x.is_finite()), "{id}");
            let rms = (l.iter().map(|x| x * x).sum::<f32>() / l.len() as f32).sqrt();
            let peak = l.iter().chain(&r).fold(0f32, |m, x| m.max(x.abs()));
            eprintln!("{id}: rms {rms:.3} peak {peak:.3}");
            assert!(peak > 0.05 && peak < 1.5, "{id}: peak {peak}");
            if !bass {
                levels.push((id, 20.0 * rms.log10()));
            }
        }
        let lo = levels.iter().map(|l| l.1).fold(f32::MAX, f32::min);
        let hi = levels.iter().map(|l| l.1).fold(f32::MIN, f32::max);
        assert!(hi - lo < 9.0, "guitar presets span {:.1} dB: {levels:?}", hi - lo);
    }

    /// Lists the real library and downloads one kit from it (network).
    #[test]
    #[ignore = "network"]
    fn downloads_one_sound() {
        let dir = std::env::temp_dir().join(format!("prisjam-sounds-{}", std::process::id()));
        let s = Sounds::new(dir.clone());
        let src = Source::Mirror;
        let c = s.catalog(&src);
        assert!(c.online);
        let jazz = c.sounds.iter().find(|x| x.bank == 128 && x.name.contains("Jazz")).expect("a jazz kit");
        let mut last = (0, 0);
        s.download(jazz.bank, jazz.preset, &src, |d, t| last = (d, t), &AtomicBool::new(false)).unwrap();
        assert!(last.1 > 0 && last.0 == last.1, "{last:?}");
        assert!(s.packs().iter().any(|p| p.id == pack_id(jazz.bank, jazz.preset)));
        // a second look needs no network: the list was kept
        assert!(Sounds::new(dir.clone()).catalog(&Source::Custom { url: "http://127.0.0.1:1".into() }).online);
        s.remove(jazz.bank, jazz.preset).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}
