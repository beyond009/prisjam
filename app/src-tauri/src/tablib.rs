//! The user's own tabs: Guitar Pro files downloaded from a tab site or added from disk, kept in
//! `<app data>/tabs/` with an index (`index.json`) of what each is and where it came from. A tab
//! here can be looked at as a page, or laid onto a song of the library.

use crate::{err, tabs, tabsite, AppState, CmdResult};
use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{Manager, State};

pub struct TabLib {
    dir: PathBuf,
    /// Held while the index is read and written.
    lock: Mutex<()>,
    /// The tab whose parts the player holds, so a part that hasn't changed isn't played again.
    held: Mutex<Option<Held>>,
}

/// A tab in the player: what each part was played from (`part_key`).
#[derive(Clone)]
struct Held {
    id: String,
    rate: u32,
    frames: usize,
    keys: Vec<u64>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTab {
    pub id: String,
    /// File name in the tabs folder.
    pub file: String,
    pub title: String,
    pub artist: String,
    /// gp3, gp4, gp5, gpx, gp
    pub kind: String,
    /// Names of the pitched tracks.
    pub tracks: Vec<String>,
    pub bars: usize,
    pub added_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<score::Source>,
    /// The tab's page on the site, from its root (for "already downloaded").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_path: Option<String>,
    /// Changed by the user since it came (`tabedit`): filled in by `list`.
    #[serde(default)]
    pub edited: bool,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Lower-case letters, digits and single dashes.
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').chars().take(60).collect::<String>();
    if out.is_empty() {
        "tab".into()
    } else {
        out
    }
}

fn kind_of(bytes: &[u8], name: &str) -> String {
    if bytes.starts_with(b"PK") {
        return "gp".into();
    }
    if bytes.starts_with(b"BCF") {
        return "gpx".into();
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ["gp3", "gp4", "gp5"].contains(&ext.as_str()) {
        ext
    } else {
        // the version string at the start of GP3-5 files
        let head = String::from_utf8_lossy(&bytes[1.min(bytes.len())..bytes.len().min(31)]).to_string();
        if head.contains("v3.") {
            "gp3"
        } else if head.contains("v4.") {
            "gp4"
        } else {
            "gp5"
        }
        .into()
    }
}

impl TabLib {
    pub fn open(dir: PathBuf) -> TabLib {
        TabLib { dir, lock: Mutex::new(()), held: Mutex::new(None) }
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("index.json")
    }

    fn read_index(&self) -> Vec<LocalTab> {
        std::fs::read_to_string(self.index_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn write_index(&self, tabs: &[LocalTab]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join("index.json.part");
        std::fs::write(&tmp, serde_json::to_vec_pretty(tabs)?)?;
        std::fs::rename(tmp, self.index_path())?;
        Ok(())
    }

    /// Newest first; entries whose file has gone are left out.
    pub fn list(&self) -> Vec<LocalTab> {
        let _g = self.lock.lock().unwrap();
        let mut v: Vec<LocalTab> = self.read_index().into_iter().filter(|t| self.dir.join(&t.file).is_file()).collect();
        for t in v.iter_mut() {
            t.edited = crate::tabedit::edited_path(self, &t.id).is_ok_and(|p| p.is_file());
        }
        v.sort_by_key(|t| std::cmp::Reverse(t.added_at));
        v
    }

    fn get(&self, id: &str) -> Result<LocalTab> {
        self.read_index().into_iter().find(|t| t.id == id).with_context(|| format!("tab {id} not found"))
    }

    /// Adds a file's bytes; `title` and `artist` fall back to what the file says, then its name.
    /// A tab already downloaded from the same page is returned as it is.
    pub fn add(
        &self,
        bytes: &[u8],
        name: &str,
        title: Option<&str>,
        artist: Option<&str>,
        source: Option<score::Source>,
        site_path: Option<&str>,
    ) -> Result<LocalTab> {
        let (score, _) =
            score::read(bytes).with_context(|| format!("{name} isn't a Guitar Pro file that can be read"))?;
        let _g = self.lock.lock().unwrap();
        let mut index = self.read_index();
        if let Some(p) = site_path {
            if let Some(t) =
                index.iter().find(|t| t.site_path.as_deref() == Some(p) && self.dir.join(&t.file).is_file())
            {
                return Ok(t.clone());
            }
        }
        let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("tab").to_string();
        let title = title
            .map(str::to_string)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some(score.title.clone()).filter(|s| !s.trim().is_empty()))
            .unwrap_or(stem);
        let artist =
            artist.map(str::to_string).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| score.artist.clone());
        let kind = kind_of(bytes, name);
        let base = slug(&if artist.is_empty() { title.clone() } else { format!("{artist}--{title}") });
        let mut id = base.clone();
        let mut k = 2;
        while index.iter().any(|t| t.id == id) || self.dir.join(format!("{id}.{kind}")).exists() {
            id = format!("{base}-{k}");
            k += 1;
        }
        std::fs::create_dir_all(&self.dir)?;
        let file = format!("{id}.{kind}");
        std::fs::write(self.dir.join(&file), bytes)?;
        let tab = LocalTab {
            id,
            file,
            title: title.trim().to_string(),
            artist: artist.trim().to_string(),
            kind,
            tracks: score.tracks.iter().map(|t| t.name.clone()).collect(),
            bars: score.bars.len(),
            added_at: now(),
            source,
            site_path: site_path.map(str::to_string),
            edited: false,
        };
        index.push(tab.clone());
        self.write_index(&index)?;
        Ok(tab)
    }

    /// A tab exported from a song, put in the library: in place of the one exported from it
    /// before, under the same id (so the sounds chosen for its parts stay), else added.
    pub fn put_from_song(&self, bytes: &[u8], name: &str, title: &str, song: &str) -> Result<LocalTab> {
        let key = format!("song:{song}");
        let old = self.read_index().into_iter().find(|t| t.site_path.as_deref() == Some(key.as_str()));
        if let Some(t) = old {
            self.remove(&t.id)?;
        }
        self.add(bytes, name, Some(title), None, None, Some(&key))
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let _g = self.lock.lock().unwrap();
        let mut index = self.read_index();
        if let Some(i) = index.iter().position(|t| t.id == id) {
            let t = index.remove(i);
            if let Ok(p) = crate::tabedit::edited_path(self, &t.id) {
                let _ = std::fs::remove_file(p);
            }
            let _ = std::fs::remove_file(self.dir.join(&t.file));
            self.write_index(&index)?;
        }
        Ok(())
    }

    pub fn path(&self, id: &str) -> Result<PathBuf> {
        Ok(self.dir.join(self.get(id)?.file))
    }

    /// The tab's score, with its source: as the user changed it (`tabedit`), else as its file has it.
    pub fn score(&self, id: &str) -> Result<score::Score> {
        match crate::tabedit::load_edited(self, id)? {
            Some(s) => Ok(s),
            None => self.original(id),
        }
    }

    /// The tab's score as its file has it, with its source.
    pub fn original(&self, id: &str) -> Result<score::Score> {
        let t = self.get(id)?;
        let bytes = std::fs::read(self.dir.join(&t.file)).with_context(|| format!("reading {}", t.file))?;
        let (mut s, _) = score::read(&bytes)?;
        s.source = t.source.clone();
        if s.title.trim().is_empty() {
            s.title = t.title.clone();
        }
        if s.artist.trim().is_empty() {
            s.artist = t.artist.clone();
        }
        Ok(s)
    }
}

/// Downloads a tab from the site into the user's tabs (or finds it there).
pub fn download(lib: &TabLib, hit: &tabsite::Hit) -> Result<LocalTab> {
    if let Some(t) = lib.list().into_iter().find(|t| t.site_path.as_deref() == Some(hit.path.as_str())) {
        return Ok(t);
    }
    let (bytes, name) = tabsite::download(&hit.path)?;
    let source = score::Source {
        site: tabsite::SITE.into(),
        url: tabsite::page_url(&hit.path),
        artist: hit.artist.clone(),
        title: hit.song.clone(),
    };
    lib.add(&bytes, &name, Some(&hit.song), Some(&hit.artist), Some(source), Some(&hit.path))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub fn tablib_list(lib: State<'_, TabLib>) -> Vec<LocalTab> {
    lib.list()
}

#[tauri::command]
pub async fn tablib_download(app: tauri::AppHandle, hit: tabsite::Hit) -> CmdResult<LocalTab> {
    blocking(move || download(&app.state::<TabLib>(), &hit)).await
}

/// What adding files from disk did: the tabs added, and a message for each file that wasn't.
#[derive(serde::Serialize)]
pub struct Added {
    added: Vec<LocalTab>,
    failed: Vec<String>,
}

#[tauri::command]
pub async fn tablib_add_files(app: tauri::AppHandle, paths: Vec<String>) -> CmdResult<Added> {
    blocking(move || {
        let lib = app.state::<TabLib>();
        let mut out = Added { added: Vec::new(), failed: Vec::new() };
        for p in paths {
            let path = PathBuf::from(&p);
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("tab").to_string();
            match std::fs::read(&path)
                .map_err(anyhow::Error::from)
                .and_then(|b| lib.add(&b, &name, None, None, None, None))
            {
                Ok(t) => out.added.push(t),
                Err(e) => out.failed.push(format!("{name}: {e:#}")),
            }
        }
        Ok(out)
    })
    .await
}

#[tauri::command]
pub fn tablib_remove(lib: State<'_, TabLib>, id: String) -> CmdResult<()> {
    lib.remove(&id).map_err(err)
}

#[tauri::command]
pub async fn tablib_score(app: tauri::AppHandle, id: String) -> CmdResult<score::Score> {
    blocking(move || app.state::<TabLib>().score(&id)).await
}

/// Shows the tab's file in Finder (Explorer, the file manager).
#[tauri::command]
pub fn tablib_reveal(lib: State<'_, TabLib>, id: String) -> CmdResult<()> {
    let p = lib.path(&id).map_err(err)?;
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg("-R").arg(&p).status();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(&p)).status();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Makes one of the user's tabs the score of a song, laid onto its recording.
#[tauri::command]
pub async fn tablib_use(app: tauri::AppHandle, id: String, song: String) -> CmdResult<tabsite::Imported> {
    blocking(move || {
        let state = app.state::<AppState>();
        let scores = app.state::<tabs::ScoreState>();
        let score = app.state::<TabLib>().score(&id)?;
        ensure!(!score.tracks.is_empty(), "this tab has no guitar or bass parts");
        tabsite::bring_in(&state, &scores, &song, score)
    })
    .await
}

/// A bar as it plays: which bar, and its beat times (seconds), repeats written out.
#[derive(serde::Serialize)]
pub struct PlayedBar {
    bar: usize,
    times: Vec<f64>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabLoaded {
    /// One player stem per part: the fretted tracks, then the drum tracks. After them, one more
    /// stem: the metronome, muted until it is turned on.
    tracks: Vec<String>,
    /// The voice each part is played with.
    voices: Vec<crate::sounds::Voice>,
    duration: f64,
    timeline: Vec<PlayedBar>,
}

/// The rate the tab is rendered at: the output device's, so the player needn't resample it
/// (resampling a whole part costs as much as rendering it).
fn rate(state: &AppState) -> u32 {
    crate::with_player(state, |p| Ok(p.device().1)).unwrap_or(44_100)
}

fn parts(score: &score::Score) -> Vec<score::sound::Part> {
    (0..score.tracks.len())
        .map(score::sound::Part::Track)
        .chain((0..score.drums.len()).map(score::sound::Part::Drums))
        .collect()
}

/// The voices given for a tab's parts, put on its parts as they are now: by name when the
/// names the voices were chosen for are known (a part added or taken out since moves the rest),
/// else by place. Parts no voice is left for get none.
fn matched<V>(voices: Vec<V>, names: Option<&[String]>, now: &[&str]) -> Vec<Option<V>> {
    let mut voices: Vec<Option<V>> = voices.into_iter().map(Some).collect();
    match names.filter(|n| n.len() == voices.len()) {
        None => (0..now.len()).map(|i| voices.get_mut(i).and_then(Option::take)).collect(),
        Some(names) => {
            let mut out: Vec<Option<V>> = now
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    // the same place first, then the first unused one of that name
                    let j = if names.get(i).is_some_and(|n| n == name) && voices[i].is_some() {
                        Some(i)
                    } else {
                        (0..names.len()).find(|&j| names[j] == *name && voices[j].is_some())
                    };
                    j.and_then(|j| voices[j].take())
                })
                .collect();
            // as many parts as before: one renamed keeps the voice of its place
            if names.len() == now.len() {
                for (o, v) in out.iter_mut().zip(voices.iter_mut()) {
                    if o.is_none() {
                        *o = v.take();
                    }
                }
            }
            out
        }
    }
}

/// Whether a voice can play a part: a drum kit plays only drums.
fn fits(v: &crate::sounds::Voice, p: score::sound::Part) -> bool {
    let kit = matches!(v, crate::sounds::Voice::Font { bank: 128, .. });
    kit == matches!(p, score::sound::Part::Drums(_))
}

/// What a part is played from: the bars and their times, the part, its voice, the rate and the
/// length. Two parts with the same key sound the same.
fn part_key(
    score: &score::Score,
    part: score::sound::Part,
    voice: &crate::sounds::Voice,
    rate: u32,
    frames: usize,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    fn json<T: serde::Serialize>(x: &T) -> String {
        serde_json::to_string(x).unwrap_or_default()
    }
    json(&score.bars).hash(&mut h);
    score.tempo.to_bits().hash(&mut h);
    match part {
        score::sound::Part::Track(i) => (0u8, i, score.tracks.get(i).map(json)).hash(&mut h),
        score::sound::Part::Drums(i) => (1u8, i, score.drums.get(i).map(json)).hash(&mut h),
    }
    json(voice).hash(&mut h);
    (rate, frames).hash(&mut h);
    h.finish()
}

/// A part played with `voice`, or, if that can't play (its tone or sound was deleted since), with
/// its preset as it comes, else the part's default voice: the sound and the voice it has.
fn play_part(
    sounds: &crate::sounds::Sounds,
    score: &score::Score,
    p: score::sound::Part,
    v: &crate::sounds::Voice,
    rate: u32,
    frames: usize,
) -> Result<([Vec<f32>; 2], crate::sounds::Voice)> {
    match crate::sounds::render(sounds, score, p, v, rate, frames) {
        Ok(r) => Ok((r, v.clone())),
        Err(e) => {
            eprintln!("{p:?} can't play its sound ({e:#}): back to its preset, or the default");
            let preset = match v {
                crate::sounds::Voice::Rig { preset, rig: Some(_) } => {
                    Some(crate::sounds::Voice::Rig { preset: preset.clone(), rig: None })
                }
                _ => None,
            };
            let mut last = e;
            for d in preset.into_iter().chain([crate::sounds::default_voice(score, p)]) {
                if &d == v {
                    continue;
                }
                match crate::sounds::render(sounds, score, p, &d, rate, frames) {
                    Ok(r) => return Ok((r, d)),
                    Err(e) => last = e,
                }
            }
            Err(last)
        }
    }
}

/// Parts played with their voices and packed for the player, a few at a time (each part is
/// itself played on every core; more at once would hold more of them at full size for little
/// gain): for each, its place, its sound and the voice it has.
fn play_parts(
    sounds: &crate::sounds::Sounds,
    score: &score::Score,
    todo: Vec<(usize, score::sound::Part, crate::sounds::Voice)>,
    rate: u32,
    frames: usize,
) -> Result<Vec<(usize, playback::Packed, crate::sounds::Voice)>> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let lanes = if cores > 8 { 3 } else { 2 }.min(todo.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Mutex<Vec<Result<(usize, playback::Packed, crate::sounds::Voice)>>> = Mutex::default();
    std::thread::scope(|sc| {
        for _ in 0..lanes {
            sc.spawn(|| {
                while let Some((i, p, v)) = todo.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) {
                    let r = play_part(sounds, score, *p, v, rate, frames).and_then(|(channels, got)| {
                        let k = playback::pack(
                            playback::StemInput { name: String::new(), channels, sample_rate: rate },
                            rate,
                        )?;
                        Ok((*i, k, got))
                    });
                    let failed = r.is_err();
                    done.lock().unwrap().push(r);
                    if failed {
                        break;
                    }
                }
            });
        }
    });
    let mut out = done.into_inner().unwrap().into_iter().collect::<Result<Vec<_>>>()?;
    out.sort_by_key(|x| x.0);
    Ok(out)
}

/// Puts one of the user's tabs into the player, every part (drums too) played with its voice:
/// those given, else each part's default. The song that was in the player has to be loaded
/// again afterwards.
///
/// The parts are played a few at a time (`play_parts`) and packed for the player as each is
/// done. When the player already holds this
/// tab (after an edit, a change of voice, or opened again), only the parts that changed are
/// played again, and put in without stopping.
#[tauri::command]
pub async fn tablib_load(
    app: tauri::AppHandle,
    id: String,
    voices: Option<Vec<Option<crate::sounds::Voice>>>,
    names: Option<Vec<String>>,
) -> CmdResult<TabLoaded> {
    blocking(move || {
        let t = std::time::Instant::now();
        let state = app.state::<AppState>();
        let sounds = app.state::<crate::sounds::Sounds>();
        let lib = app.state::<TabLib>();
        let score = lib.score(&id)?;
        let parts = parts(&score);
        ensure!(!parts.is_empty(), "this tab has nothing to play");
        let rate = rate(&state);
        let frames = (score::synth::length(&score) * rate as f64) as usize;
        let names_now: Vec<&str> = score.tracks.iter().chain(&score.drums).map(|t| t.name.as_str()).collect();
        let given = matched(voices.unwrap_or_default(), names.as_deref(), &names_now);
        let voices: Vec<crate::sounds::Voice> = parts
            .iter()
            .zip(given)
            .map(|(&p, v)| {
                v.flatten().filter(|v| fits(v, p)).unwrap_or_else(|| crate::sounds::default_voice(&score, p))
            })
            .collect();
        let keys: Vec<u64> = parts.iter().zip(&voices).map(|(&p, v)| part_key(&score, p, v, rate, frames)).collect();
        // what the player holds of this tab, part by part, if it holds it (a song loaded since
        // has replaced it)
        let held = lib.held.lock().unwrap().clone().filter(|h| {
            h.id == id
                && (h.rate, h.frames, h.keys.len()) == (rate, frames, parts.len())
                && state.loaded.lock().unwrap().is_none()
                && crate::with_player(&state, |p| {
                    Ok(p.stem_index("tab0") == Some(0) && p.stem_index("metronome") == Some(parts.len()))
                })
                .unwrap_or(false)
        });
        let timeline = score.timeline().into_iter().map(|p| PlayedBar { bar: p.bar, times: p.times }).collect();
        let tracks = score.tracks.iter().chain(&score.drums).map(|t| t.name.clone()).collect();
        if let Some(h) = held {
            let mut out = voices.clone();
            let mut now = h.keys.clone();
            let todo: Vec<_> =
                (0..parts.len()).filter(|&i| h.keys[i] != keys[i]).map(|i| (i, parts[i], voices[i].clone())).collect();
            let played = todo.len();
            for (i, packed, got) in play_parts(&sounds, &score, todo, rate, frames)? {
                crate::with_player(&state, |pl| pl.put_packed(format!("tab{i}"), packed))
                    .map_err(anyhow::Error::msg)?;
                now[i] = part_key(&score, parts[i], &got, rate, frames);
                out[i] = got;
            }
            *lib.held.lock().unwrap() = Some(Held { keys: now, ..h });
            // as a fresh load leaves it, which is what the page expects
            let duration = crate::with_player(&state, |p| {
                reset(p, parts.len())?;
                Ok(p.duration_secs())
            })
            .map_err(anyhow::Error::msg)?;
            eprintln!("tablib_load: {played} of {} parts played again in {:.2?}", parts.len(), t.elapsed());
            return Ok(TabLoaded { tracks, voices: out, duration, timeline });
        }
        let todo: Vec<_> = parts.iter().zip(&voices).enumerate().map(|(i, (&p, v))| (i, p, v.clone())).collect();
        let mut names = Vec::new();
        let mut packed = Vec::new();
        let mut out = Vec::new();
        let mut now = Vec::new();
        for (i, k, got) in play_parts(&sounds, &score, todo, rate, frames)? {
            packed.push(k);
            names.push(format!("tab{i}"));
            now.push(part_key(&score, parts[i], &got, rate, frames));
            out.push(got);
        }
        let click = score::synth::metronome(&score, rate, frames);
        let metronome = packed.len();
        packed.push(playback::pack(
            playback::StemInput { name: String::new(), channels: [click.clone(), click], sample_rate: rate },
            rate,
        )?);
        names.push("metronome".into());
        *state.loaded.lock().unwrap() = None;
        let duration = crate::with_player(&state, |p| {
            p.install(playback::Prepared::new(p.rate(), names, packed))?;
            reset(p, metronome)?;
            Ok(p.duration_secs())
        })
        .map_err(anyhow::Error::msg)?;
        *lib.held.lock().unwrap() = Some(Held { id: id.clone(), rate, frames, keys: now });
        eprintln!("tablib_load: {} parts played in {:.2?}", parts.len(), t.elapsed());
        Ok(TabLoaded { tracks, voices: out, duration, timeline })
    })
    .await
}

/// The player as a tab of `parts` parts is first heard: stopped at the start, no loop, count-in,
/// speed or pitch, every part up and the metronome (after the parts) off.
fn reset(p: &playback::Player, parts: usize) -> Result<()> {
    p.pause();
    p.seek(0.0);
    p.set_loop(None);
    p.set_count_in(None, 0);
    p.set_speed(1.0);
    p.set_pitch(0.0);
    for i in 0..parts {
        p.set_stem(i, 1.0, false, false)?;
    }
    p.set_stem(parts, 1.0, true, false)
}

/// Plays one part of the tab in the player with another voice, without stopping.
#[tauri::command]
pub async fn tablib_voice(
    app: tauri::AppHandle,
    id: String,
    part: usize,
    voice: crate::sounds::Voice,
) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        let sounds = app.state::<crate::sounds::Sounds>();
        let lib = app.state::<TabLib>();
        let score = lib.score(&id)?;
        let p = *parts(&score).get(part).context("no such part")?;
        let rate = rate(&state);
        let frames = (score::synth::length(&score) * rate as f64) as usize;
        let channels = crate::sounds::render(&sounds, &score, p, &voice, rate, frames)?;
        crate::with_player(&state, |pl| {
            pl.put_stem(playback::StemInput { name: format!("tab{part}"), channels, sample_rate: rate })
        })
        .map_err(anyhow::Error::msg)?;
        if let Some(h) =
            lib.held.lock().unwrap().as_mut().filter(|h| h.id == id && h.frames == frames && h.rate == rate)
        {
            if let Some(k) = h.keys.get_mut(part) {
                *k = part_key(&score, p, &voice, rate, frames);
            }
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Guns N' Roses--Sweet Child O' Mine"), "guns-n-roses-sweet-child-o-mine");
        assert_eq!(slug("  Ærø  "), "r");
        assert_eq!(slug("…"), "tab");
    }

    #[test]
    fn adds_lists_and_removes() {
        let dir = std::env::temp_dir().join(format!("prisjam-tablib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lib = TabLib::open(dir.clone());
        let s = score::Score {
            title: "Riff".into(),
            artist: "Band".into(),
            tempo: 120.0,
            bars: vec![score::MasterBar::new(4, 4)],
            tracks: vec![score::Track {
                name: "Guitar".into(),
                instrument: score::Instrument::Guitar,
                stem: None,
                strings: vec![64, 59, 55, 50, 45, 40],
                frets: 24,
                capo: 0,
                program: 27,
                bars: vec![score::Bar { beats: vec![score::Beat::rest(score::Duration::plain(1))] }],
            }],
            drums: Vec::new(),
            source: None,
        };
        let bytes = score::gp::write(&s);
        let a = lib.add(&bytes, "x.gp5", None, None, None, Some("/en/tabs/band/riff")).unwrap();
        assert_eq!(
            (a.id.as_str(), a.title.as_str(), a.artist.as_str(), a.kind.as_str()),
            ("band-riff", "Riff", "Band", "gp5")
        );
        // the same page again: the same tab
        let again = lib.add(&bytes, "x.gp5", None, None, None, Some("/en/tabs/band/riff")).unwrap();
        assert_eq!(again.id, a.id);
        let b = lib.add(&bytes, "x.gp5", None, None, None, None).unwrap();
        assert_eq!(b.id, "band-riff-2");
        assert_eq!(lib.list().len(), 2);
        assert_eq!(lib.score(&a.id).unwrap().title, "Riff");
        assert!(lib.add(b"not a tab", "y.gp5", None, None, None, None).is_err());
        lib.remove(&a.id).unwrap();
        assert_eq!(lib.list().len(), 1);
        // exported from a song twice: one tab, the second in place of the first, under its id
        let p = lib.put_from_song(&bytes, "Song.gp5", "My song", "song-1").unwrap();
        assert_eq!(p.title, "My song");
        let q = lib.put_from_song(&bytes, "Song.gp5", "My song", "song-1").unwrap();
        assert_eq!(q.id, p.id);
        assert_eq!(lib.list().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod voice_tests {
    use super::{matched, part_key};

    #[test]
    fn voices_follow_their_parts_by_name() {
        let names: Vec<String> = ["Lead", "Rhythm", "Bass", "Drums"].map(String::from).to_vec();
        // Rhythm taken out
        assert_eq!(matched(vec![1, 2, 3, 4], Some(&names), &["Lead", "Bass", "Drums"]), [Some(1), Some(3), Some(4)]);
        // a part added in front
        assert_eq!(
            matched(vec![1, 2, 3, 4], Some(&names), &["New", "Lead", "Rhythm", "Bass", "Drums"]),
            [None, Some(1), Some(2), Some(3), Some(4)]
        );
        // two parts of one name keep their order
        let twin: Vec<String> = ["Gtr", "Gtr"].map(String::from).to_vec();
        assert_eq!(matched(vec![1, 2], Some(&twin), &["Gtr", "Gtr"]), [Some(1), Some(2)]);
        // no names: by place
        assert_eq!(matched(vec![1, 2], None, &["a", "b", "c"]), [Some(1), Some(2), None]);
        // one renamed
        assert_eq!(
            matched(vec![1, 2, 3, 4], Some(&names), &["Solo", "Rhythm", "Bass", "Drums"]),
            [Some(1), Some(2), Some(3), Some(4)]
        );
    }

    #[test]
    fn only_the_part_that_changed_is_played_again() {
        let track = |name: &str| score::Track {
            name: name.into(),
            instrument: score::Instrument::Guitar,
            stem: None,
            strings: vec![64, 59, 55, 50, 45, 40],
            frets: 24,
            capo: 0,
            program: 27,
            bars: vec![score::Bar { beats: vec![score::Beat::rest(score::Duration::plain(1))] }],
        };
        let s = score::Score {
            title: "Riff".into(),
            artist: "Band".into(),
            tempo: 120.0,
            bars: vec![score::MasterBar::new(4, 4)],
            tracks: vec![track("A"), track("B")],
            drums: Vec::new(),
            source: None,
        };
        let (a, b) = (score::sound::Part::Track(0), score::sound::Part::Track(1));
        let v = crate::sounds::Voice::Pluck;
        let keys = |s: &score::Score, v: &crate::sounds::Voice| {
            (part_key(s, a, v, 48_000, 100), part_key(s, b, v, 48_000, 100))
        };
        let before = keys(&s, &v);
        let mut edited = s.clone();
        edited.tracks[1].bars[0].beats[0].notes.push(score::Note::new(1, 5));
        let after = keys(&edited, &v);
        assert_eq!(before.0, after.0);
        assert_ne!(before.1, after.1);
        // the bars and the tempo are every part's
        let mut faster = s.clone();
        faster.tempo = 140.0;
        let f = keys(&faster, &v);
        assert!(f.0 != before.0 && f.1 != before.1);
        // and so is a part's voice
        let font = crate::sounds::Voice::Font { pack: "basic".into(), bank: 0, preset: 27 };
        assert_ne!(keys(&s, &font).0, before.0);
    }
}
