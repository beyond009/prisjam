//! The amps and cabinets a rig can borrow: neural amp captures (`.nam`, run by `nam-rs`) and
//! speaker impulse responses (`.wav`), brought in from a file or picked on TONE3000
//! (`tone3000`). A rig names one by id (`Amp::External`, `Cab::Ir`); `hooks` plays it.
//!
//! Kept in `<sounds>/tones`: the files, and `index.json` listing them. A tone picked on TONE3000
//! is listed with where it came from (its creator and licence go with it, as TONE3000 asks)
//! and downloaded when it is first played.

use crate::{err, CmdResult};
use anyhow::{bail, ensure, Context, Result};
use nam_rs::NamModel;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// An amp, a pedal or a whole rig captured as a `.nam`.
    Amp,
    /// A cabinet as an impulse response.
    Ir,
}

/// Where a tone from TONE3000 came from: shown beside it, and what it is fetched from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub tone_id: u64,
    pub model_id: u64,
    /// The tone's title (a tone holds one or more models: channels, settings).
    pub title: String,
    pub creator: String,
    pub creator_url: Option<String>,
    pub license: Option<String>,
    /// The tone's page.
    pub url: Option<String>,
    pub model_url: String,
    /// standard, lite, feather, nano.
    pub size: Option<String>,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tone {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// The file in the tones folder; none until a TONE3000 tone is downloaded.
    pub file: Option<String>,
    /// amp, amp-cab, pedal, ... as the capture says.
    pub gear: Option<String>,
    /// Whether the capture has a cabinet in it already (then no IR after it).
    pub includes_cab: Option<bool>,
    pub from: Option<Origin>,
    /// Seconds since 1970.
    pub added: u64,
    /// Comes with Prisjam (`BUILTIN`): always there, can't be removed.
    #[serde(default)]
    pub builtin: bool,
}

/// A tone that comes with Prisjam: the files in `tones/` (see its README for where they come
/// from and their licence).
struct Builtin {
    id: &'static str,
    kind: Kind,
    name: &'static str,
    bytes: &'static [u8],
    /// Which size of an A2 capture plays (0 the smallest, 1 the full one): the small one where
    /// it is within about 2% of the full one (`slim_error`), 2.4 times as fast.
    slim: f32,
}

const BUILTIN: &[Builtin] = &[
    Builtin {
        id: "builtin/deluxe",
        kind: Kind::Amp,
        name: "American Clean",
        bytes: include_bytes!("../tones/deluxe.nam"),
        slim: 0.0,
    },
    Builtin {
        id: "builtin/jc",
        kind: Kind::Amp,
        name: "Solid-State Clean",
        bytes: include_bytes!("../tones/jc.nam"),
        slim: 0.0,
    },
    Builtin {
        id: "builtin/jcm",
        kind: Kind::Amp,
        name: "British Crunch",
        bytes: include_bytes!("../tones/jcm.nam"),
        slim: 0.0,
    },
    Builtin {
        id: "builtin/dumble",
        kind: Kind::Amp,
        name: "Boutique Overdrive",
        bytes: include_bytes!("../tones/dumble.nam"),
        slim: 0.0,
    },
    Builtin {
        id: "builtin/5153",
        kind: Kind::Amp,
        name: "Modern High Gain",
        bytes: include_bytes!("../tones/5153.nam"),
        slim: 1.0,
    },
    Builtin {
        id: "builtin/celestion",
        kind: Kind::Ir,
        name: "4×12 British",
        bytes: include_bytes!("../tones/celestion.wav"),
        slim: 0.0,
    },
    Builtin {
        id: "builtin/mesa",
        kind: Kind::Ir,
        name: "4×12 Modern",
        bytes: include_bytes!("../tones/mesa.wav"),
        slim: 0.0,
    },
];

fn builtin(id: &str) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.id == id)
}

fn builtin_tone(b: &Builtin) -> Tone {
    Tone {
        id: b.id.into(),
        kind: b.kind,
        name: b.name.into(),
        // never read from the tones folder; set, so it counts as there
        file: Some(b.id.into()),
        gear: Some(if b.kind == Kind::Amp { "amp" } else { "cab" }.into()),
        includes_cab: Some(b.kind == Kind::Ir),
        from: None,
        added: 0,
        builtin: true,
    }
}

type IrKey = (String, u32);

pub struct Tones {
    dir: PathBuf,
    list: Mutex<Option<Vec<Tone>>>,
    models: Mutex<HashMap<String, Arc<NamModel>>>,
    /// By tone and rate.
    irs: Mutex<HashMap<IrKey, Arc<Vec<f32>>>>,
}

/// The longest impulse response kept: a cabinet's is a few hundred milliseconds; more is a room.
const IR_SECONDS: f32 = 1.0;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn short_hash(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// A name from a file name: no extension, no underscores.
fn name_of(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Tone");
    stem.replace('_', " ").trim().to_string()
}

impl Tones {
    pub fn new(dir: PathBuf) -> Tones {
        Tones { dir, list: Mutex::default(), models: Mutex::default(), irs: Mutex::default() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("index.json")
    }

    fn with_list<T>(&self, f: impl FnOnce(&mut Vec<Tone>) -> T) -> T {
        let mut g = self.list.lock().unwrap();
        let list = g.get_or_insert_with(|| {
            std::fs::read(self.index_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
        });
        f(list)
    }

    fn save(&self, list: &[Tone]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("index.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(list)?)?;
        std::fs::rename(&tmp, self.index_path())?;
        Ok(())
    }

    /// Prisjam's own, then the person's, newest first.
    pub fn list(&self) -> Vec<Tone> {
        let mut v: Vec<Tone> = self.with_list(|l| l.clone());
        v.sort_by_key(|t| std::cmp::Reverse(t.added));
        BUILTIN.iter().map(builtin_tone).chain(v).collect()
    }

    pub fn get(&self, id: &str) -> Option<Tone> {
        if let Some(b) = builtin(id) {
            return Some(builtin_tone(b));
        }
        self.with_list(|l| l.iter().find(|t| t.id == id).cloned())
    }

    /// Lists a tone (or updates the one with its id).
    pub fn put(&self, tone: Tone) -> Result<Tone> {
        self.with_list(|l| {
            match l.iter_mut().find(|t| t.id == tone.id) {
                Some(t) => *t = tone.clone(),
                None => l.push(tone.clone()),
            }
            self.save(l)
        })?;
        Ok(tone)
    }

    /// Brings in a `.nam` or a `.wav` from disk: checked (a capture that won't run, or a sound
    /// that isn't an impulse response, is refused) and copied into the tones folder.
    pub fn import(&self, path: &Path) -> Result<Tone> {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let (kind, gear, includes_cab, name) = match ext.as_str() {
            "nam" => {
                let m = check_nam(&bytes)?;
                let md = m.metadata_typed();
                let name = md.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| name_of(path));
                (Kind::Amp, md.gear_type.clone(), md.includes_cab(), name)
            }
            "wav" | "aif" | "aiff" | "flac" => {
                check_ir(path)?;
                (Kind::Ir, Some("cab".into()), Some(true), name_of(path))
            }
            _ => bail!("not an amp capture (.nam) or an impulse response (.wav)"),
        };
        let id = format!("file/{}", short_hash(&bytes));
        if let Some(t) = self.get(&id) {
            return Ok(t);
        }
        std::fs::create_dir_all(&self.dir)?;
        let file = format!("{}.{ext}", id.replace('/', "-"));
        std::fs::write(self.dir.join(&file), &bytes)?;
        self.put(Tone {
            id,
            kind,
            name,
            file: Some(file),
            gear,
            includes_cab,
            from: None,
            added: now(),
            builtin: false,
        })
    }

    /// Takes a tone off the list and deletes its file.
    pub fn remove(&self, id: &str) -> Result<()> {
        ensure!(builtin(id).is_none(), "the tones that come with Prisjam can't be removed");
        let gone = self.with_list(|l| {
            let at = l.iter().position(|t| t.id == id)?;
            let t = l.remove(at);
            Some((t, self.save(l)))
        });
        let Some((t, saved)) = gone else { return Ok(()) };
        saved?;
        if let Some(f) = t.file {
            let _ = std::fs::remove_file(self.dir.join(f));
        }
        self.models.lock().unwrap().remove(id);
        self.irs.lock().unwrap().retain(|(k, _), _| k != id);
        Ok(())
    }

    /// Stores the downloaded file of a listed tone.
    pub fn store(&self, id: &str, bytes: &[u8]) -> Result<Tone> {
        let mut t = self.get(id).context("tone not listed")?;
        let ext = match t.kind {
            Kind::Amp => {
                let m = check_nam(bytes)?;
                let md = m.metadata_typed();
                if t.gear.is_none() {
                    t.gear = md.gear_type.clone();
                }
                if t.includes_cab.is_none() {
                    t.includes_cab = md.includes_cab();
                }
                "nam"
            }
            Kind::Ir => "wav",
        };
        std::fs::create_dir_all(&self.dir)?;
        let file = format!("{}.{ext}", id.replace('/', "-"));
        let path = self.dir.join(&file);
        std::fs::write(&path, bytes)?;
        if t.kind == Kind::Ir {
            if let Err(e) = check_ir(&path) {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        }
        t.file = Some(file);
        self.put(t)
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        let t = self.get(id).with_context(|| format!("the tone {id} is no longer in your tones"))?;
        let f = t.file.with_context(|| format!("{} isn't downloaded yet", t.name))?;
        Ok(self.dir.join(f))
    }

    /// The capture, parsed once.
    pub fn model(&self, id: &str) -> Result<Arc<NamModel>> {
        if let Some(m) = self.models.lock().unwrap().get(id) {
            return Ok(m.clone());
        }
        let bytes = match builtin(id) {
            Some(b) => b.bytes.to_vec(),
            None => std::fs::read(self.path(id)?)?,
        };
        let m = Arc::new(check_nam(&bytes)?);
        self.models.lock().unwrap().insert(id.to_string(), m.clone());
        Ok(m)
    }

    /// Which size of an A2 capture plays: a built-in one's own; the full one otherwise.
    pub fn slim(&self, id: &str) -> f32 {
        builtin(id).map_or(1.0, |b| b.slim)
    }

    /// The impulse response at `rate`, mono.
    pub fn ir(&self, id: &str, rate: u32) -> Result<Arc<Vec<f32>>> {
        let key = (id.to_string(), rate);
        if let Some(v) = self.irs.lock().unwrap().get(&key) {
            return Ok(v.clone());
        }
        let audio = match builtin(id) {
            Some(b) => wav_bytes(b.bytes)?,
            None => audio_io::decode(&self.path(id)?)?,
        };
        let v = Arc::new(load_ir(audio, rate)?);
        self.irs.lock().unwrap().insert(key, v.clone());
        Ok(v)
    }
}

/// Parses a capture and builds it once, so one that won't run is refused when it comes in.
fn check_nam(bytes: &[u8]) -> Result<NamModel> {
    let m = NamModel::from_slice(bytes).map_err(|e| anyhow::anyhow!("this capture can't be played: {e}"))?;
    nam_rs::Model::from_nam(&m).map_err(|e| anyhow::anyhow!("this capture can't be played: {e}"))?;
    Ok(m)
}

fn check_ir(path: &Path) -> Result<()> {
    let a = audio_io::decode(path).context("this impulse response can't be read")?;
    ensure!(a.frames() > 0, "this impulse response is empty");
    ensure!(a.duration_secs() <= 20.0, "this sound is too long for an impulse response ({:.0} s)", a.duration_secs());
    Ok(())
}

/// An impulse response, mixed to mono, at `rate`, its silent tail cut and at most `IR_SECONDS`
/// long. Its loudness doesn't matter: the rig keeps the level the cabinet is given.
fn load_ir(a: audio_io::Audio, rate: u32) -> Result<Vec<f32>> {
    let n = a.channels.len().max(1) as f32;
    let mono: Vec<f32> = (0..a.frames()).map(|i| a.channels.iter().map(|c| c[i]).sum::<f32>() / n).collect();
    let a = audio_io::resample(&audio_io::Audio { sample_rate: a.sample_rate, channels: vec![mono] }, rate)?;
    let mut v = a.channels.into_iter().next().unwrap_or_default();
    v.truncate((IR_SECONDS * rate as f32) as usize);
    let peak = v.iter().fold(0f32, |m, x| m.max(x.abs()));
    ensure!(peak > 0.0, "this impulse response is silent");
    let end = v.iter().rposition(|x| x.abs() > peak * 1e-4).map_or(0, |i| i + 1);
    v.truncate(end.max(1));
    // fade the last few milliseconds so a cut tail doesn't click
    let fade = (rate as usize / 200).min(v.len() / 2);
    let len = v.len();
    for (k, x) in v[len - fade..].iter_mut().enumerate() {
        *x *= 1.0 - (k as f32 + 1.0) / (fade as f32 + 1.0);
    }
    Ok(v)
}

/// A WAV file in memory (a built-in impulse response), 16/24/32-bit integer or 32-bit float.
fn wav_bytes(bytes: &[u8]) -> Result<audio_io::Audio> {
    let r = hound::WavReader::new(std::io::Cursor::new(bytes))?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.into_samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.into_samples::<i32>().map(|v| v.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    let channels = (0..ch).map(|c| samples.iter().skip(c).step_by(ch).copied().collect()).collect();
    Ok(audio_io::Audio { sample_rate: spec.sample_rate, channels })
}

/// Plays a capture over a take, in place, at `rate`. A capture runs at its own rate, so the take
/// is resampled to it and back. Only the stretches that sound are played (a part rests for much
/// of a song): silence through a capture comes out as the capture's silence, so the rest is that.
/// The stretches, cut into pieces, are played on every core; each piece starts by playing what
/// came before it (a capture remembers a short time back, half a second at most), so the pieces
/// join without a seam.
pub fn play(model: &NamModel, x: &mut [f32], rate: u32, slim: f32) -> Result<()> {
    let built = || -> Result<nam_rs::Model> {
        let mut m = nam_rs::Model::from_nam(model).map_err(|e| anyhow::anyhow!("{e}"))?;
        if let Some(sl) = m.as_slimmable_mut() {
            sl.set_slim_size_and_reset(slim);
        }
        Ok(m)
    };
    let mut probe = built()?;
    let own = probe.expected_sample_rate().round() as u32;
    let memory = (probe.receptive_field().max(1)).min(own as usize / 2) + own as usize / 100;
    // what the capture puts out for silence, once settled
    let rest = {
        let mut z = vec![0f32; memory];
        z.chunks_mut(4096).for_each(|b| probe.process_buffer(b));
        z.last().copied().unwrap_or(0.0)
    };
    drop(probe);
    let len = x.len();
    let src = if own == rate {
        x.to_vec()
    } else {
        let a = audio_io::Audio { sample_rate: rate, channels: vec![x.to_vec()] };
        audio_io::resample(&a, own)?.channels.into_iter().next().unwrap_or_default()
    };
    let n = src.len();

    // the stretches that sound (a gap shorter than twice the capture's memory is played
    // through), each with the memory after it, where the capture still answers what came before
    const QUIET: f32 = 1e-4; // -80 dB below full scale; a guitar comes in at about -10 dB
    let mut spans: Vec<(usize, usize)> = vec![];
    let mut i = 0;
    while i < n {
        if src[i].abs() <= QUIET {
            i += 1;
            continue;
        }
        let start = i;
        let mut last = i;
        while i < n && i - last < 2 * memory {
            if src[i].abs() > QUIET {
                last = i;
            }
            i += 1;
        }
        let end = (last + 1 + memory).min(n);
        match spans.last_mut() {
            Some(p) if start <= p.1 => p.1 = p.1.max(end),
            _ => spans.push((start, end)),
        }
        i = end.max(i);
    }

    // the pieces, about one per core and at least two seconds long
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).max(1);
    let sounding: usize = spans.iter().map(|(a, b)| b - a).sum();
    let piece = sounding.div_ceil(cores).max(own as usize * 2);
    let jobs: Vec<(usize, usize)> =
        spans.iter().flat_map(|&(a, b)| (a..b).step_by(piece).map(move |p| (p, (p + piece).min(b)))).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let played: Vec<Vec<(usize, Vec<f32>)>> = std::thread::scope(|s| -> Result<_> {
        let workers: Vec<_> = (0..cores.min(jobs.len()))
            .map(|_| {
                let (src, jobs, next) = (&src, &jobs, &next);
                s.spawn(move || -> Result<Vec<(usize, Vec<f32>)>> {
                    let mut m = built()?;
                    let mut out = vec![];
                    loop {
                        let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(&(a, b)) = jobs.get(k) else { break };
                        m.reset();
                        let lead = memory.min(a);
                        let mut buf = src[a - lead..b].to_vec();
                        buf.chunks_mut(4096).for_each(|block| m.process_buffer(block));
                        buf.drain(..lead);
                        out.push((a, buf));
                    }
                    Ok(out)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().map_err(|_| anyhow::anyhow!("the capture stopped"))?).collect()
    })?;
    let mut at_own = vec![rest; n];
    for (a, buf) in played.into_iter().flatten() {
        at_own[a..a + buf.len()].copy_from_slice(&buf);
    }

    if own != rate {
        let a = audio_io::Audio { sample_rate: own, channels: vec![at_own] };
        at_own = audio_io::resample(&a, rate)?.channels.into_iter().next().unwrap_or_default();
    }
    at_own.resize(len, 0.0);
    // a capture can carry a little DC; take it off as the NAM plugin does
    let mut prev_x = 0f32;
    let mut prev_y = 0f32;
    let r = 1.0 - 2.0 * std::f32::consts::PI * 10.0 / rate as f32;
    for (o, v) in x.iter_mut().zip(at_own) {
        let y = v - prev_x + r * prev_y;
        prev_x = v;
        prev_y = y;
        *o = y;
    }
    Ok(())
}

pub fn tones_dir(sounds_dir: &Path) -> PathBuf {
    sounds_dir.join("tones")
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub fn tones_list(sounds: tauri::State<'_, crate::sounds::Sounds>) -> Vec<Tone> {
    sounds.tones.list()
}

/// Brings in files the person picked (or dropped).
#[tauri::command]
pub async fn tones_import(app: tauri::AppHandle, paths: Vec<String>) -> CmdResult<Vec<Tone>> {
    use tauri::Manager;
    blocking(move || {
        let sounds = app.state::<crate::sounds::Sounds>();
        paths.iter().map(|p| sounds.tones.import(Path::new(p))).collect()
    })
    .await
}

#[tauri::command]
pub fn tones_remove(sounds: tauri::State<'_, crate::sounds::Sounds>, id: String) -> CmdResult<()> {
    sounds.tones.remove(&id).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("prisjam-tones-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A tiny WaveNet (one layer array, two layers, 2 channels), as a `.nam`.
    fn tiny_nam() -> String {
        // weights: rechannel 2x1, per layer conv 2x2x2 + bias 2, mixin 2x1, 1x1 2x2 + bias 2,
        // head rechannel 1x2 (+ bias), head scale
        let layer = |d: u32| {
            serde_json::json!({
                "input_size": 1, "condition_size": 1, "head_size": 1, "channels": 2,
                "kernel_size": 2, "dilations": [d], "activation": "Tanh", "gated": false, "head_bias": true
            })
        };
        let mut w: Vec<f32> = vec![];
        w.extend([0.5, -0.3]); // rechannel
        for _ in 0..1 {
            w.extend([0.2, 0.1, -0.1, 0.3, 0.05, -0.2, 0.4, 0.1]); // conv
            w.extend([0.0, 0.01]); // bias
            w.extend([0.7, -0.4]); // mixin
            w.extend([0.3, 0.1, -0.2, 0.25]); // 1x1
            w.extend([0.0, 0.0]); // 1x1 bias
        }
        w.extend([0.6, -0.5, 0.0]); // head rechannel + bias
        w.push(1.5); // head scale
        serde_json::json!({
            "version": "0.5.4", "architecture": "WaveNet", "sample_rate": 48000,
            "metadata": {"name": "Tiny Amp", "gear_type": "amp"},
            "config": {"layers": [layer(1)], "head": null, "head_scale": 1.5},
            "weights": w
        })
        .to_string()
    }

    #[test]
    fn a_capture_comes_in_plays_and_goes() {
        let d = temp("nam");
        let f = d.join("my_amp.nam");
        std::fs::write(&f, tiny_nam()).unwrap();
        let tones = Tones::new(d.join("tones"));
        let t = tones.import(&f).unwrap();
        assert_eq!(t.kind, Kind::Amp);
        assert_eq!(t.name, "Tiny Amp");
        assert_eq!(t.includes_cab, Some(false));
        // the same file again is the same tone
        assert_eq!(tones.import(&f).unwrap().id, t.id);
        assert_eq!(Tones::new(d.join("tones")).list().len(), BUILTIN.len() + 1);

        let m = tones.model(&t.id).unwrap();
        let rate = 44_100;
        let mut x: Vec<f32> =
            (0..rate * 3).map(|i| 0.3 * (i as f32 * 2.0 * std::f32::consts::PI * 110.0 / rate as f32).sin()).collect();
        let dry = x.clone();
        play(&m, &mut x, rate as u32, 1.0).unwrap();
        assert_eq!(x.len(), dry.len());
        assert!(x.iter().all(|v| v.is_finite()));
        assert!(x.iter().map(|v| v * v).sum::<f32>() > 0.0);

        // played in pieces on several cores, the same as played in one go
        let mut whole = dry.clone();
        {
            let a = audio_io::Audio { sample_rate: rate as u32, channels: vec![whole.clone()] };
            let mut at = audio_io::resample(&a, 48_000).unwrap().channels.remove(0);
            let mut mm = nam_rs::Model::from_nam(&m).unwrap();
            mm.process_buffer(&mut at);
            let b = audio_io::resample(&audio_io::Audio { sample_rate: 48_000, channels: vec![at] }, rate as u32)
                .unwrap()
                .channels
                .remove(0);
            let n = whole.len();
            whole.copy_from_slice(&b[..n]);
        }
        // compare before the DC filter: run it the same way over the reference
        let mut px = 0f32;
        let mut py = 0f32;
        let r = 1.0 - 2.0 * std::f32::consts::PI * 10.0 / rate as f32;
        for v in whole.iter_mut() {
            let y = *v - px + r * py;
            px = *v;
            py = y;
            *v = y;
        }
        let diff = x.iter().zip(&whole).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(diff < 1e-4, "pieces differ from one go by {diff}");

        tones.remove(&t.id).unwrap();
        assert_eq!(tones.list().len(), BUILTIN.len());
        assert!(tones.model(&t.id).is_err());
    }

    /// A take with long rests, played only where it sounds, comes out as played in one go.
    #[test]
    fn rests_are_skipped_without_a_trace() {
        let tones = Tones::new(temp("rests").join("tones"));
        let m = tones.model("builtin/jcm").unwrap();
        let rate = 48_000usize;
        let mut x = vec![0f32; rate * 12];
        for (k, start) in [rate / 2, rate * 4, rate * 4 + rate / 3, rate * 9].into_iter().enumerate() {
            for i in 0..rate {
                let t = i as f32 / rate as f32;
                x[start + i] +=
                    0.3 * (-t * 3.0).exp() * (t * 2.0 * std::f32::consts::PI * (110.0 + 40.0 * k as f32)).sin();
            }
        }
        let mut whole = x.clone();
        let mut mm = nam_rs::Model::from_nam(&m).unwrap();
        whole.chunks_mut(4096).for_each(|b| mm.process_buffer(b));
        let (mut px, mut py) = (0f32, 0f32);
        let r = 1.0 - 2.0 * std::f32::consts::PI * 10.0 / rate as f32;
        for v in whole.iter_mut() {
            let y = *v - px + r * py;
            px = *v;
            py = y;
            *v = y;
        }
        play(&m, &mut x, rate as u32, 1.0).unwrap();
        let peak = whole.iter().fold(0f32, |a, v| a.max(v.abs()));
        let diff = x.iter().zip(&whole).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(diff < peak * 1e-3, "differs by {diff} (peak {peak})");
    }

    #[test]
    fn an_impulse_response_comes_in_at_the_render_rate() {
        let d = temp("ir");
        let f = d.join("4x12 SM57.wav");
        let mut ir = vec![0f32; 48_000 * 2];
        for (i, v) in ir.iter_mut().enumerate().take(4800) {
            *v = (-(i as f32) / 300.0).exp() * if i % 2 == 0 { 1.0 } else { -0.5 };
        }
        audio_io::write_wav(&f, &[ir], 48_000).unwrap();
        let tones = Tones::new(d.join("tones"));
        let t = tones.import(&f).unwrap();
        assert_eq!(t.kind, Kind::Ir);
        assert_eq!(t.name, "4x12 SM57");
        let v = tones.ir(&t.id, 44_100).unwrap();
        // the silent second of the file is cut
        assert!(v.len() < 44_100 / 2, "{}", v.len());
        assert!(v.iter().all(|x| x.is_finite()));
    }

    #[test]
    fn the_built_in_tones_load_and_stay() {
        let tones = Tones::new(temp("builtin").join("tones"));
        for b in BUILTIN {
            match b.kind {
                Kind::Amp => {
                    let m = tones.model(b.id).unwrap();
                    let mut x: Vec<f32> = (0..44_100).map(|i| 0.3 * (i as f32 * 0.0157).sin()).collect();
                    play(&m, &mut x, 44_100, 1.0).unwrap();
                    assert!(x.iter().all(|v| v.is_finite()) && x.iter().any(|v| v.abs() > 1e-3), "{}", b.id);
                }
                Kind::Ir => {
                    let v = tones.ir(b.id, 44_100).unwrap();
                    assert!(v.len() > 1000 && v.len() <= 44_100, "{} {}", b.id, v.len());
                }
            }
            assert!(tones.remove(b.id).is_err());
        }
        assert_eq!(tones.list().iter().filter(|t| t.builtin).count(), BUILTIN.len());
    }

    #[test]
    fn other_files_are_refused() {
        let d = temp("bad");
        let f = d.join("notes.txt");
        std::fs::write(&f, "hello").unwrap();
        assert!(Tones::new(d.join("tones")).import(&f).is_err());
        let f = d.join("broken.nam");
        std::fs::write(&f, "{\"version\":\"0.5.4\"}").unwrap();
        assert!(Tones::new(d.join("tones")).import(&f).is_err());
    }
}

#[cfg(test)]
mod timing {
    /// `PRISJAM_NAM=path/to/capture.nam cargo test -p prisjam-app --release -- --ignored nam_speed --nocapture`
    #[test]
    #[ignore]
    fn nam_speed() {
        let Ok(path) = std::env::var("PRISJAM_NAM") else { return };
        let m = nam_rs::NamModel::from_file(&path).unwrap();
        let rate = 44_100u32;
        let secs = 60usize;
        let mut x: Vec<f32> = (0..rate as usize * secs)
            .map(|i| 0.3 * (i as f32 * 2.0 * std::f32::consts::PI * 110.0 / rate as f32).sin())
            .collect();
        let t = std::time::Instant::now();
        super::play(&m, &mut x, rate, 1.0).unwrap();
        let peak = x.iter().fold(0f32, |a, v| a.max(v.abs()));
        eprintln!("{secs} s of guitar through {path}: {:.2} s, peak {peak:.3}", t.elapsed().as_secs_f32());
    }
}

#[cfg(test)]
mod character {
    /// How far each built-in capture's small size is from its full size, on a guitar take:
    /// `cargo test -p prisjam-app --release --lib -- --ignored slim_error --nocapture`
    #[test]
    #[ignore]
    fn slim_error() {
        let tones = super::Tones::new(std::env::temp_dir().join("prisjam-slim"));
        let (score, part) = crate::sounds::demo_for_tests();
        let rate = 48_000u32;
        let frames = (score::synth::length(&score) * rate as f64) as usize;
        let rig = crate::sounds::rig_preset("electric-crunch").unwrap();
        let score::sound::Part::Track(ti) = part else { return };
        for b in super::BUILTIN.iter().filter(|b| b.kind == super::Kind::Amp) {
            let m = tones.model(b.id).unwrap();
            let x = score::rig::di(&score, ti, &rig, 0, 0.0, rate, frames);
            let run = |size: f32| {
                let mut mm = nam_rs::Model::from_nam(&m).unwrap();
                if let Some(sl) = mm.as_slimmable_mut() {
                    sl.set_slim_size_and_reset(size);
                }
                let mut y = x.clone();
                y.chunks_mut(4096).for_each(|c| mm.process_buffer(c));
                y
            };
            let (big, small) = (run(1.0), run(0.0));
            let e: f32 = big.iter().zip(&small).map(|(a, b)| (a - b).powi(2)).sum();
            let p: f32 = big.iter().map(|a| a * a).sum();
            eprintln!("{:>18}: small vs full ESR {:.2}% ({:.1} dB)", b.name, 100.0 * e / p, 10.0 * (e / p).log10());
        }
    }

    /// How much each built-in capture distorts a guitar-level sine (110 Hz, DI peaks -10 dBFS):
    /// `cargo test -p prisjam-app --release --lib -- --ignored builtin_drive --nocapture`
    #[test]
    #[ignore]
    fn builtin_drive() {
        let tones = super::Tones::new(std::env::temp_dir().join("prisjam-drive"));
        let rate = 48_000u32;
        let f = 110.0f32;
        for b in super::BUILTIN.iter().filter(|b| b.kind == super::Kind::Amp) {
            let m = tones.model(b.id).unwrap();
            let mut prev = 0f32;
            for amp in [0.01f32, 0.1, 0.316] {
                let mut x: Vec<f32> =
                    (0..rate).map(|i| amp * (i as f32 * 2.0 * std::f32::consts::PI * f / rate as f32).sin()).collect();
                super::play(&m, &mut x, rate, 1.0).unwrap();
                let tail = &x[rate as usize / 2..];
                let mag = |h: f32| {
                    let w = 2.0 * std::f32::consts::PI * f * h / rate as f32;
                    let (re, im) = tail.iter().enumerate().fold((0f32, 0f32), |(re, im), (i, v)| {
                        (re + v * (w * i as f32).cos(), im - v * (w * i as f32).sin())
                    });
                    (re * re + im * im).sqrt()
                };
                let fund = mag(1.0);
                let harm = (2..=9).map(|h| mag(h as f32).powi(2)).sum::<f32>().sqrt();
                let rms = (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt();
                let grew = if prev > 0.0 { 20.0 * (rms / prev).log10() } else { 0.0 };
                prev = rms;
                eprintln!("{:>18} in {:.2}: THD {:>5.1}%, out +{grew:.1} dB", b.name, amp, 100.0 * harm / fund);
            }
        }
    }
}
