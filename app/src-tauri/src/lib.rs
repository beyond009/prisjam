//! Tauri shell: thin commands over the engines. All heavy work runs on blocking threads;
//! progress is pushed to the UI as `separate-progress` events.

mod export;
mod feedback;
mod gpu_pack;
mod library;
mod midi;
mod models;
mod sounds;
mod tabedit;
mod tablib;
mod tabs;
mod tabsite;
mod tone3000;
mod tones;

use anyhow::{Context, Result};
use library::{Library, Prefs, Track};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use tauri::{Emitter, Manager, State};

const DEFAULT_MODEL: &str = "htdemucs_6s";
/// Specialists that redo one stem of the main model's output, run in this order when their model
/// is present. Each won a blind listening test against htdemucs_6s's own stem (2026-12-10):
/// bass from htdemucs_ft's bass model, guitar from becruily's Mel-Band RoFormer.
const SPECIALISTS: [(&str, &str); 2] = [("bass", "htdemucs_ft_bass"), ("guitar", "guitar_becruily")];

/// A loaded specialist: a Demucs or a RoFormer network.
enum Specialist {
    Demucs(separate::Separator),
    Roformer(separate::Roformer),
}

impl Specialist {
    fn open(name: &str, path: &std::path::Path, device: infer::Device, cache: &std::path::Path) -> Result<Self> {
        Ok(if name.starts_with("htdemucs") {
            Self::Demucs(separate::Separator::open(path, device, Some(cache))?)
        } else {
            Self::Roformer(separate::Roformer::open(path, device, Some(cache))?)
        })
    }

    fn device(&self) -> infer::Device {
        match self {
            Self::Demucs(s) => s.device(),
            Self::Roformer(r) => r.device(),
        }
    }

    fn run(
        &mut self,
        stem: &str,
        mix: &[Vec<f32>; 2],
        progress: impl FnMut(usize, usize),
        cancel: &AtomicBool,
    ) -> Result<[Vec<f32>; 2]> {
        let stems = match self {
            Self::Demucs(s) => s.separate(mix, progress, cancel)?,
            Self::Roformer(r) => r.separate(mix, progress, cancel)?,
        };
        stems
            .into_iter()
            .find(|s| s.name == stem)
            .map(|s| s.channels)
            .with_context(|| format!("the {stem} model gave no {stem}"))
    }
}

/// Specialists whose model is installed, as (stem, model name).
fn specialists(state: &AppState) -> Vec<(&'static str, &'static str)> {
    SPECIALISTS.into_iter().filter(|(_, m)| models::installed(&state.models_dir, m)).collect()
}

/// The .onnx of an installed model. Every file of the model must be there: a download stopped
/// half way leaves the graph without its weights, which must not count as the model.
fn model_file(state: &AppState, id: &str) -> Result<PathBuf> {
    anyhow::ensure!(models::installed(&state.models_dir, id), "{}", missing(id));
    Ok(state.models_dir.join(format!("{id}.onnx")))
}

struct WarmSeparator {
    model: PathBuf,
    sep: separate::Separator,
}

/// True when a job that failed on `ran_on` should run again elsewhere: `Auto` chose that
/// accelerator and the user didn't cancel. Marks the accelerator broken, so reopening the model
/// for `Auto` picks the next device (in the end the CPU).
fn retry_elsewhere(requested: infer::Device, ran_on: infer::Device, e: &anyhow::Error, cancel: &AtomicBool) -> bool {
    if requested != infer::Device::Auto || ran_on == infer::Device::Cpu || cancel.load(Ordering::Relaxed) {
        return false;
    }
    eprintln!("{ran_on:?} failed, trying the next device: {e:#}");
    infer::mark_broken(ran_on);
    true
}

struct AppState {
    library: Library,
    models_dir: PathBuf,
    cache_dir: PathBuf,
    /// Kept loaded between jobs (CoreML model loading takes seconds), until the app has been
    /// idle for IDLE_RELEASE; see release_idle_models. The same goes for every model below.
    separator: Mutex<Option<WarmSeparator>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    player: Mutex<Option<playback::Player>>,
    loaded: Mutex<Option<String>>, // track id in the player
    /// Counts player_load requests; a load that is no longer the latest leaves the player alone.
    load_turn: AtomicU64,
    /// Specialist models by name (see SPECIALISTS), used right after the main model.
    specialists: Mutex<HashMap<String, Specialist>>,
    /// Loaded on first use: most songs never need it.
    lead_splitter: Mutex<Option<separate::Roformer>>,
    /// Chord recogniser, loaded on first use (CPU, ~0.1 s).
    chords: Mutex<Option<analyze::ChordRecognizer>>,
    /// Note transcriber (Basic Pitch), loaded on first use (CPU, tiny).
    notes: Mutex<Option<analyze::NoteTranscriber>>,
    /// Drum transcriber (ADTOF), loaded on first use (CPU, tiny).
    drums: Mutex<Option<analyze::DrumTranscriber>>,
    /// Beat tracker, loaded on first analysis (CPU: ~0.1 s to load, ~2 s per 3-minute song).
    analyzer: Mutex<Option<analyze::Analyzer>>,
    /// True while the startup preload holds `separator`.
    preloading: AtomicBool,
    /// Jobs using a model right now, and when the last one ended (ms since `started`).
    model_jobs: AtomicUsize,
    model_last_use: AtomicU64,
    started: std::time::Instant,
}

/// Loaded models are freed once no job has used one for this long. The guitar RoFormer alone
/// holds gigabytes; reloading costs a few seconds (CoreML reads its compiled cache).
const IDLE_RELEASE: std::time::Duration = std::time::Duration::from_secs(120);

/// Starts a job on a song (or a model download, keyed "model:<id>") and gives its cancel flag.
/// One at a time per key: two jobs on a song would write its stems and track.json over each
/// other, and the second would take the first's place in `cancels`. The caller removes the key
/// when the job ends.
fn begin_job(state: &AppState, key: &str) -> CmdResult<Arc<AtomicBool>> {
    let mut jobs = locked(&state.cancels);
    if jobs.contains_key(key) {
        return Err("That is already being worked on; wait for it to finish, or stop it first.".into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    jobs.insert(key.to_string(), cancel.clone());
    Ok(cancel)
}

/// Marks a job as using models for as long as it lives (see release_idle_models).
struct ModelUse<'a>(&'a AppState);

impl AppState {
    fn model_use(&self) -> ModelUse<'_> {
        self.model_jobs.fetch_add(1, Ordering::SeqCst);
        ModelUse(self)
    }
}

impl Drop for ModelUse<'_> {
    fn drop(&mut self) {
        let s = self.0;
        s.model_last_use.store(s.started.elapsed().as_millis() as u64, Ordering::SeqCst);
        s.model_jobs.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Every 15 s: if no job is running and none has used a model for IDLE_RELEASE, drops every
/// loaded model. A model whose lock is taken is in use and is left alone.
fn release_idle_models(app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(15));
        let state = app.state::<AppState>();
        let idle = state.started.elapsed().as_millis() as u64 - state.model_last_use.load(Ordering::SeqCst);
        if state.model_jobs.load(Ordering::SeqCst) > 0 || idle < IDLE_RELEASE.as_millis() as u64 {
            continue;
        }
        let mut freed = Vec::new();
        if let Some(mut g) = try_locked(&state.separator) {
            if g.take().is_some() {
                freed.push(DEFAULT_MODEL.to_string());
            }
        }
        if let Some(mut g) = try_locked(&state.specialists) {
            freed.extend(g.drain().map(|(name, _)| name));
        }
        if let Some(mut g) = try_locked(&state.lead_splitter) {
            if g.take().is_some() {
                freed.push(GUITAR_LEAD_MODEL.to_string());
            }
        }
        if let Some(mut g) = try_locked(&state.chords) {
            if g.take().is_some() {
                freed.push(CHORD_MODEL.to_string());
            }
        }
        if let Some(mut g) = try_locked(&state.analyzer) {
            if g.take().is_some() {
                freed.push(BEAT_MODEL.to_string());
            }
        }
        if let Some(mut g) = try_locked(&state.notes) {
            if g.take().is_some() {
                freed.push(NOTE_MODEL.to_string());
            }
        }
        if let Some(mut g) = try_locked(&state.drums) {
            if g.take().is_some() {
                freed.push(DRUM_MODEL.to_string());
            }
        }
        if !freed.is_empty() {
            eprintln!("idle: released {}", freed.join(", "));
        }
    });
}

type CmdResult<T> = Result<T, String>;

/// Locks, whatever happened to the last holder. A job that panicked (inside ONNX Runtime, say)
/// poisons its lock; taking that as an error would keep the model, the player or the cancel list
/// out of reach until the app restarts. What the locks guard stays valid across a panic: an
/// `Option` of a loaded model or a map.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `try_lock`: `None` only while someone else holds the lock.
fn try_locked<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(g) => Some(g),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

fn err(e: anyhow::Error) -> String {
    // a reason said to the person (an edit that can't be made) goes to the UI to be translated:
    // \u{1} and its JSON (`errorText` in api.ts)
    if let Some(said) = e.downcast_ref::<score::edit::Said>() {
        if let Ok(j) = serde_json::to_string(said) {
            return format!("\u{1}{j}");
        }
    }
    format!("{e:#}")
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    id: String,
    /// "stems" (the main separation), "guitar" (lead / rhythm from the guitar stem), or "bass" /
    /// "guitar-stem" (that stem redone by its specialist)
    job: &'static str,
    phase: &'static str, // "queued" | "loading-model" | "separating" | "writing"
    done: usize,
    total: usize,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PlayerLoaded {
    track_id: String,
    stems: Vec<String>,
    duration: f64,
    /// Peak levels per stem, `PEAK_RATE` per second of audio, 0..=255 on one scale across stems.
    peaks: Vec<Vec<u8>>,
    peak_rate: f64,
}

/// 50 per second (20 ms) is enough detail for a few seconds across the screen at full zoom,
/// and keeps a 4-minute, 8-stem song under 100k values.
const PEAK_RATE: usize = 50;

fn peaks(inputs: &[playback::StemInput]) -> Vec<Vec<u8>> {
    let raw: Vec<Vec<f32>> = inputs.iter().map(|s| audio_io::peaks(&s.channels, s.sample_rate, PEAK_RATE)).collect();
    let max = raw.iter().flatten().copied().fold(1e-6f32, f32::max);
    raw.into_iter().map(|v| v.into_iter().map(|x| (x / max * 255.0).round() as u8).collect()).collect()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PlayerStatus {
    position: f64,
    duration: f64,
    playing: bool,
    /// Count-in beats still to come (0 when not counting in).
    counting: u32,
    /// Times round the loop since it was set or playback was moved.
    passes: u32,
}

#[tauri::command(async)]
fn library_list(state: State<'_, AppState>) -> CmdResult<Vec<Track>> {
    state.library.list().map_err(err)
}

#[tauri::command]
async fn library_import(state: State<'_, AppState>, path: String) -> CmdResult<Track> {
    let lib = state.library.clone();
    tauri::async_runtime::spawn_blocking(move || lib.import(&PathBuf::from(path)))
        .await
        .map_err(|e| e.to_string())?
        .map_err(err)
}

#[tauri::command(async)]
fn library_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    // a job still writing stems would bring half the folder back
    if locked(&state.cancels).contains_key(&id) {
        return Err("This song is being worked on; stop that first.".into());
    }
    if locked(&state.loaded).as_deref() == Some(id.as_str()) {
        *locked(&state.player) = None; // release the buffers
        *locked(&state.loaded) = None;
    }
    state.library.delete(&id).map_err(err)
}

#[tauri::command]
async fn separate_track(app: tauri::AppHandle, id: String, device: Option<String>) -> CmdResult<Track> {
    let cancel = begin_job(&app.state::<AppState>(), &id)?;
    let app2 = app.clone();
    let id2 = id.clone();
    let res = tauri::async_runtime::spawn_blocking(move || run_separation(&app2, &id2, device.as_deref(), &cancel))
        .await
        .map_err(|e| e.to_string());
    locked(&app.state::<AppState>().cancels).remove(&id);
    res?.map_err(err)
}

fn run_separation(app: &tauri::AppHandle, id: &str, device: Option<&str>, cancel: &AtomicBool) -> Result<Track> {
    let state = app.state::<AppState>();
    let _use = state.model_use();
    let device = infer::Device::parse(device.unwrap_or("auto"))?;
    let model = model_file(&state, DEFAULT_MODEL)?;
    let emit = |phase, done, total| {
        let _ = app.emit("separate-progress", Progress { id: id.to_string(), job: "stems", phase, done, total });
    };

    let mix = state.library.read_mix(id)?;

    // Busy: either the startup preload or another song's separation. Say which, instead of looking stuck.
    let mut guard = match try_locked(&state.separator) {
        Some(g) => g,
        None => {
            emit(if state.preloading.load(Ordering::Relaxed) { "loading-model" } else { "queued" }, 0, 0);
            locked(&state.separator)
        }
    };
    // progress: each model gets an equal share of the bar
    const UNIT: usize = 1000;
    let specs = specialists(&state);
    let passes = 1 + specs.len();
    let share = |i: usize| move |d: usize, n: usize| emit("separating", i * UNIT + d * UNIT / n.max(1), passes * UNIT);
    let mut stems = loop {
        let warm = matches!(&*guard, Some(w) if w.model == model && w.sep.device() == device.resolve());
        if !warm {
            emit("loading-model", 0, 0);
            *guard = None; // free the old one first
            let cache = state.cache_dir.join("coreml").join(DEFAULT_MODEL);
            let sep = separate::Separator::open(&model, device, Some(&cache))?;
            *guard = Some(WarmSeparator { model: model.clone(), sep });
        }
        let w = guard.as_mut().unwrap();
        match w.sep.separate(&mix, share(0), cancel) {
            Ok(stems) => break stems,
            Err(e) if retry_elsewhere(device, w.sep.device(), &e, cancel) => *guard = None,
            Err(e) => return Err(e),
        }
    };
    let mut model_name = guard.as_ref().unwrap().sep.meta().name.clone();
    drop(guard);

    for (i, (stem, model)) in specs.iter().enumerate() {
        let better = run_specialist(app, stem, model, &mix, device, cancel, share(i + 1))?;
        if let Some(s) = stems.iter_mut().find(|s| &s.name == stem) {
            s.channels = better;
            model_name = format!("{model_name}+{model}");
        }
    }

    emit("writing", 0, 0);
    state.library.save_stems(id, &model_name, &stems)
}

const GUITAR_LEAD_MODEL: &str = "guitar_lead";

/// Splits the guitar stem into "guitar-lead" (the model's estimate) and "guitar-rhythm"
/// (the guitar stem minus the lead), added after "guitar" in the song's stems.
#[tauri::command]
async fn split_guitar(app: tauri::AppHandle, id: String, device: Option<String>) -> CmdResult<Track> {
    let cancel = begin_job(&app.state::<AppState>(), &id)?;
    let (app2, id2) = (app.clone(), id.clone());
    let res = tauri::async_runtime::spawn_blocking(move || run_guitar_split(&app2, &id2, device.as_deref(), &cancel))
        .await
        .map_err(|e| e.to_string());
    locked(&app.state::<AppState>().cancels).remove(&id);
    res?.map_err(err)
}

fn run_guitar_split(app: &tauri::AppHandle, id: &str, device: Option<&str>, cancel: &AtomicBool) -> Result<Track> {
    let state = app.state::<AppState>();
    let _use = state.model_use();
    let device = infer::Device::parse(device.unwrap_or("auto"))?;
    let model = model_file(&state, GUITAR_LEAD_MODEL)?;
    let emit = |phase, done, total| {
        let _ = app.emit("separate-progress", Progress { id: id.to_string(), job: "guitar", phase, done, total });
    };
    let guitar = state.library.read_stem(id, "guitar")?;

    let mut guard = match try_locked(&state.lead_splitter) {
        Some(g) => g,
        None => {
            emit("queued", 0, 0);
            locked(&state.lead_splitter)
        }
    };
    let lead = loop {
        if !matches!(&*guard, Some(r) if r.device() == device.resolve()) {
            emit("loading-model", 0, 0);
            *guard = None;
            let cache = state.cache_dir.join("coreml").join(GUITAR_LEAD_MODEL);
            *guard = Some(separate::Roformer::open(&model, device, Some(&cache))?);
        }
        let r = guard.as_mut().unwrap();
        match r.separate(&guitar, |d, n| emit("separating", d, n), cancel) {
            Ok(mut stems) => break stems.remove(0).channels,
            Err(e) if retry_elsewhere(device, r.device(), &e, cancel) => *guard = None,
            Err(e) => return Err(e),
        }
    };
    drop(guard);

    emit("writing", 0, 0);
    let rhythm: [Vec<f32>; 2] = std::array::from_fn(|c| guitar[c].iter().zip(&lead[c]).map(|(g, l)| g - l).collect());
    state.library.add_stems(
        id,
        "guitar",
        &[
            separate::Stem { name: "guitar-lead".into(), channels: lead },
            separate::Stem { name: "guitar-rhythm".into(), channels: rhythm },
        ],
    )
}

const BEAT_MODEL: &str = "beat_this";
const CHORD_MODEL: &str = "chords_lvc";

/// The saved chords of a song, if it has any.
#[tauri::command]
fn chords_get(state: State<'_, AppState>, id: String) -> CmdResult<Option<library::SongChords>> {
    state.library.chords(&id).map_err(err)
}

/// Recognises the chords of a song from its full mix and saves them (replacing any corrections).
#[tauri::command]
async fn analyze_chords(app: tauri::AppHandle, id: String) -> CmdResult<library::SongChords> {
    tauri::async_runtime::spawn_blocking(move || -> Result<library::SongChords> {
        let state = app.state::<AppState>();
        let _use = state.model_use();
        let model = model_file(&state, CHORD_MODEL)?;
        let mix = state.library.read_mix(&id)?;
        let t = std::time::Instant::now();
        let mut guard = locked(&state.chords);
        if guard.is_none() {
            *guard = Some(analyze::ChordRecognizer::open(&model, infer::Device::Cpu, None)?);
        }
        let r = guard.as_mut().unwrap();
        let mono = analyze::mono_at(&mix, separate::SAMPLE_RATE, r.meta().sample_rate)?;
        let spans = r.recognize(&mono)?;
        drop(guard);
        eprintln!("chords for {id} in {:.1}s", t.elapsed().as_secs_f32());
        let c = library::SongChords { model: CHORD_MODEL.into(), edited: false, spans };
        state.library.save_chords(&id, &c)?;
        Ok(c)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// The song's parts from repetition (beats needed first): starts, ends and labels counted from 0
/// by first appearance. Not saved here: the frontend keeps sections with the practice state.
#[tauri::command]
async fn find_sections(app: tauri::AppHandle, id: String) -> CmdResult<Vec<analyze::Part>> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<analyze::Part>> {
        let state = app.state::<AppState>();
        let a = state.library.analysis(&id)?.context("Find the beats first: the sections are counted in bars.")?;
        let mix = state.library.read_mix(&id)?;
        let t = std::time::Instant::now();
        let mono = analyze::mono_at(&mix, separate::SAMPLE_RATE, analyze::sections::SAMPLE_RATE)?;
        let parts = analyze::find_sections(&mono, &a.beats, &a.downbeats);
        eprintln!("{} sections for {id} in {:.1}s", parts.len(), t.elapsed().as_secs_f32());
        Ok(parts)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// Saves chords the user corrected.
#[tauri::command(async)]
fn chords_set(state: State<'_, AppState>, id: String, spans: Vec<analyze::ChordSpan>) -> CmdResult<()> {
    let model = state.library.chords(&id).ok().flatten().map_or(CHORD_MODEL.to_string(), |c| c.model);
    state.library.save_chords(&id, &library::SongChords { model, edited: true, spans }).map_err(err)
}

const NOTE_MODEL: &str = "basic_pitch";
/// Writes out the drums stem; its hits are kept as notes, each `pitch` a General MIDI drum key.
const DRUM_MODEL: &str = "adtof";
/// Saved notes made with other settings are redone: bump when `note_settings` changes.
const NOTES_VERSION: &str = "basic_pitch/4";

/// How a stem's notes are tidied after transcribing.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Free,
    /// One note at a time (bass).
    Mono,
    /// Power chords completed (guitar).
    Guitar,
}

/// Which stems get notes, and how: the instrument's range in MIDI notes, and the tidying.
fn note_settings(stem: &str) -> Option<(analyze::NoteParams, Line)> {
    match stem {
        // 7-string low B to the 24th fret of the high E, with a little room
        "guitar" | "guitar-lead" | "guitar-rhythm" => Some((analyze::NoteParams::guitar(), Line::Guitar)),
        // 5-string low B to the 24th fret of the G string
        "bass" => Some((analyze::NoteParams::bass(), Line::Mono)),
        "piano" => Some((analyze::NoteParams::default(), Line::Free)),
        _ => None,
    }
}

/// The song's notes for each stem that gets them: the saved ones while the stem is unchanged,
/// otherwise transcribed now (about a second per stem) and saved. Before splitting: none.
#[tauri::command]
async fn analyze_notes(app: tauri::AppHandle, id: String) -> CmdResult<library::SongNotes> {
    tauri::async_runtime::spawn_blocking(move || -> Result<library::SongNotes> {
        let state = app.state::<AppState>();
        let _use = state.model_use();
        let track = state.library.get(&id)?;
        let mut saved = state.library.notes(&id)?.filter(|n| n.model == NOTES_VERSION).unwrap_or_default();
        let mut out = library::SongNotes { model: NOTES_VERSION.into(), stems: Default::default() };
        let mut todo = Vec::new();
        // the drums only once their model is installed: it is a download of its own
        let drums_too = models::installed(&state.models_dir, DRUM_MODEL);
        for stem in track.stems.iter().filter(|s| note_settings(s).is_some() || (drums_too && *s == "drums")) {
            let Some(stamp) = state.library.stem_stamp(&id, stem)? else { continue };
            match saved.stems.remove(stem) {
                Some(n) if n.stamp == stamp => {
                    out.stems.insert(stem.clone(), n);
                }
                _ => todo.push((stem.clone(), stamp)),
            }
        }
        let dropped = !saved.stems.is_empty(); // stems the song no longer has
        if todo.is_empty() {
            if dropped {
                state.library.save_notes(&id, &out)?;
            }
            return Ok(out);
        }
        let t = std::time::Instant::now();
        let (drums, todo): (Vec<_>, Vec<_>) = todo.into_iter().partition(|(stem, _)| stem == "drums");
        for (stem, stamp) in drums {
            let model = model_file(&state, DRUM_MODEL)?;
            let mut guard = locked(&state.drums);
            if guard.is_none() {
                *guard = Some(analyze::DrumTranscriber::open(&model, infer::Device::Cpu, None)?);
            }
            let tr = guard.as_mut().unwrap();
            let audio = state.library.read_stem(&id, &stem)?;
            let mono = analyze::mono_at(&audio, separate::SAMPLE_RATE, tr.meta().sample_rate)?;
            let notes = tr.transcribe(&mono)?.iter().map(analyze::drums::Hit::to_note).collect();
            out.stems.insert(stem, library::StemNotes { stamp, notes });
        }
        if todo.is_empty() {
            state.library.save_notes(&id, &out)?;
            return Ok(out);
        }
        let model = model_file(&state, NOTE_MODEL)?;
        let mut guard = locked(&state.notes);
        if guard.is_none() {
            *guard = Some(analyze::NoteTranscriber::open(&model, infer::Device::Cpu, None)?);
        }
        let tr = guard.as_mut().unwrap();
        for (stem, stamp) in todo {
            let (params, line) = note_settings(&stem).unwrap();
            let audio = state.library.read_stem(&id, &stem)?;
            let mono = analyze::mono_at(&audio, separate::SAMPLE_RATE, tr.meta().sample_rate)?;
            let mut notes = match line {
                Line::Mono => analyze::notes::monophonic(tr.transcribe(&mono, &params)?, 0.05),
                Line::Guitar => tr.guitar(&mono, &params)?,
                Line::Free => tr.transcribe(&mono, &params)?,
            };
            for n in &mut notes {
                n.bends = None; // not drawn; keeps notes.json small
            }
            out.stems.insert(stem, library::StemNotes { stamp, notes });
        }
        drop(guard);
        eprintln!("notes for {id} in {:.1}s", t.elapsed().as_secs_f32());
        state.library.save_notes(&id, &out)?;
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// Which of `paths` already exist, so the UI can ask before replacing them.
#[tauri::command]
fn files_existing(paths: Vec<String>) -> Vec<String> {
    paths.into_iter().filter(|p| Path::new(p).exists()).collect()
}

/// Writes stems, or mixes of them, as WAV or FLAC files (see `export`). Returns how many dB the
/// export was turned down to keep it from clipping, 0 if not at all.
#[tauri::command]
async fn export_audio(app: tauri::AppHandle, id: String, files: Vec<export::ExportFile>) -> CmdResult<f32> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        export::export(&files, separate::SAMPLE_RATE, |name| state.library.read_stem(&id, name))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// Writes one stem's saved notes as a MIDI file, at the song's tempo when known (note times are
/// kept exactly; only the grid a sequencer shows depends on the tempo).
#[tauri::command(async)]
fn notes_export_midi(state: State<'_, AppState>, id: String, stem: String, path: String) -> CmdResult<()> {
    let notes = state.library.notes(&id).map_err(err)?.and_then(|mut n| n.stems.remove(&stem));
    let notes = notes.ok_or_else(|| format!("no notes for the {stem} stem yet"))?.notes;
    let bpm = state.library.analysis(&id).ok().flatten().and_then(|a| a.bpm).unwrap_or(120.0);
    // General MIDI programs, counted from 0
    if stem == "drums" {
        return analyze::notes::write_drum_midi(Path::new(&path), &notes, bpm).map_err(err);
    }
    let program = match stem.as_str() {
        "bass" => 33,                       // Electric Bass (finger)
        s if s.starts_with("guitar") => 27, // Electric Guitar (clean)
        _ => 0,                             // Acoustic Grand Piano
    };
    analyze::notes::write_midi(Path::new(&path), &notes, bpm, program).map_err(err)
}

/// Stems written as tablature, and their name in a Guitar Pro file.
fn tab_settings(stem: &str) -> Option<(analyze::Instrument, &'static str, u8)> {
    match stem {
        "guitar" => Some((analyze::Instrument::Guitar, "Guitar", 27)),
        "guitar-lead" => Some((analyze::Instrument::Guitar, "Lead guitar", 27)),
        "guitar-rhythm" => Some((analyze::Instrument::Guitar, "Rhythm guitar", 27)),
        "bass" => Some((analyze::Instrument::Bass, "Bass", 33)),
        "drums" => Some((analyze::Instrument::Drums, "Drums", 0)),
        _ => None,
    }
}

/// The song's beat grid, long enough for all its notes.
fn song_grid(state: &AppState, id: &str, notes: &library::SongNotes) -> Result<analyze::Grid> {
    let a = state.library.analysis(id)?.context("the beats haven't been found yet")?;
    let until = notes.stems.values().flat_map(|s| s.notes.iter().map(|n| n.end)).fold(0.0, f64::max);
    Ok(analyze::Grid::new(&a.beats, &a.downbeats, a.beats_per_bar, until))
}

/// A stem's saved notes as tablature on the song's beat grid, in the song's tuning.
fn stem_tab(
    stem: &str,
    notes: &library::SongNotes,
    grid: &analyze::Grid,
    tuned: analyze::Tuned,
) -> Result<analyze::Tab> {
    let (instrument, _, _) = tab_settings(stem).with_context(|| format!("no tablature for the {stem} stem"))?;
    let notes = &notes.stems.get(stem).with_context(|| format!("no notes for the {stem} stem yet"))?.notes;
    if instrument == analyze::Instrument::Drums {
        let hits: Vec<analyze::Hit> = notes.iter().map(analyze::Hit::from_note).collect();
        return Ok(analyze::Tab::drums(&hits, grid, &analyze::RhythmCost::default()));
    }
    let tuning = analyze::Tuning::for_stem(notes, instrument, tuned);
    Ok(analyze::Tab::new(notes, grid, instrument, tuning))
}

/// Opens a page of Prisjam's releases on GitHub in the browser (a newer version to download).
#[tauri::command]
fn open_release(url: String) -> CmdResult<()> {
    if !is_release_page(&url) {
        return Err("not a page of Prisjam's releases".into());
    }
    tone3000::open_browser(&url).map_err(|e| e.to_string())
}

/// Opens a new GitHub issue for Prisjam in the browser, with a template in the person's language,
/// the error they saw (if any) and the versions, system and where models run already filled in.
/// Async: it asks the system for its version, which shouldn't hold up the window.
#[tauri::command]
async fn report_bug(app: tauri::AppHandle, error: Option<String>, zh: bool, device: String) -> CmdResult<()> {
    let data = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let lang = if zh { "zh" } else { "en" };
    let url = feedback::issue_url(zh, error.as_deref(), &feedback::environment(&data, &device, lang));
    tone3000::open_browser(&url).map_err(|e| e.to_string())
}

/// A page under Prisjam's releases on GitHub, and nothing a shell could read more into.
fn is_release_page(url: &str) -> bool {
    const RELEASES: &str = "https://github.com/beyond009/prisjam/releases";
    url.strip_prefix(RELEASES).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        && !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\' || c.is_control())
}

/// Opens the system print dialog for the window (the score page; "Save as PDF" is in it).
#[tauri::command]
fn print_page(window: tauri::WebviewWindow) -> CmdResult<()> {
    window.print().map_err(|e| e.to_string())
}

/// The song's tuning: the user's choice, else found from the notes.
fn song_tuning(state: &AppState, id: &str, notes: &library::SongNotes) -> Result<analyze::Tuned> {
    Ok(state.library.tuning(id)?.unwrap_or_else(|| detected_tuning(notes)))
}

/// How the band tuned, from the notes of all the guitar stems and the bass stem.
fn detected_tuning(notes: &library::SongNotes) -> analyze::Tuned {
    let of = |kind: analyze::Instrument| -> Vec<analyze::Note> {
        notes
            .stems
            .iter()
            .filter(|(stem, _)| tab_settings(stem).is_some_and(|(i, _, _)| i == kind))
            .flat_map(|(_, s)| s.notes.iter().cloned())
            .collect()
    };
    analyze::Tuned::detect(&of(analyze::Instrument::Guitar), &of(analyze::Instrument::Bass))
}

/// A name placed at a time in the song (a section, a chord), as the UI shows it.
#[derive(serde::Deserialize)]
struct Mark {
    t: f64,
    name: String,
}

/// Writes the score's tracks of these stems (as edited, or made from the notes) as one Guitar
/// Pro 5 file, guitars before bass (the first track has the chord names over it), then the drum
/// parts of a tab laid onto the song, with the sections as markers. The file also goes into the
/// tab library (in place of one exported from the song before): the tab it puts there.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
fn notes_export_gp5(
    state: State<'_, AppState>,
    scores: State<'_, tabs::ScoreState>,
    tabs_lib: State<'_, tablib::TabLib>,
    id: String,
    title: String,
    stems: Vec<String>,
    path: String,
    sections: Vec<Mark>,
    chords: Vec<Mark>,
) -> CmdResult<Option<tablib::LocalTab>> {
    let run = || -> Result<Option<tablib::LocalTab>> {
        let mut score = tabs::for_export(&state, &scores, &id, sections, chords)?;
        score.tracks.retain(|t| t.stem.as_ref().is_some_and(|s| stems.contains(s)));
        // a tab's drum parts go along with the chosen tracks; transcribed drums when chosen
        score.drums.retain(|t| t.stem.as_ref().is_none_or(|s| stems.contains(s)));
        anyhow::ensure!(!score.tracks.is_empty() || !score.drums.is_empty(), "no guitar, bass or drum notes to write");
        let bytes = score::gp::write(&score);
        std::fs::write(&path, &bytes)?;
        let name = std::path::Path::new(&path).file_name().and_then(|n| n.to_str()).unwrap_or("tab.gp5");
        // the file is saved whatever happens to the library's copy
        Ok(tabs_lib
            .put_from_song(&bytes, name, &title, &id)
            .inspect_err(|e| eprintln!("the exported tab didn't go into the library: {e:#}"))
            .ok())
    };
    run().map_err(err)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SongTuning {
    /// Found from the notes (standard before there are any).
    detected: analyze::Tuned,
    /// The user's choice, if any: it wins.
    chosen: Option<analyze::Tuned>,
}

/// The song's tuning as found and as chosen.
#[tauri::command]
fn tuning_get(state: State<'_, AppState>, id: String) -> CmdResult<SongTuning> {
    let run = || -> Result<SongTuning> {
        let detected = state.library.notes(&id)?.map(|n| detected_tuning(&n)).unwrap_or_default();
        Ok(SongTuning { detected, chosen: state.library.tuning(&id)? })
    };
    run().map_err(err)
}

/// Sets the song's tuning for its tablature (`None`: as found).
#[tauri::command]
fn tuning_set(state: State<'_, AppState>, id: String, tuning: Option<analyze::Tuned>) -> CmdResult<()> {
    state.library.save_tuning(&id, tuning).map_err(err)
}

/// The saved analysis, if there is a current one.
#[tauri::command]
fn analysis_get(state: State<'_, AppState>, id: String) -> CmdResult<Option<analyze::Analysis>> {
    state.library.analysis(&id).map_err(err)
}

/// Finds beats, downbeats, tempo, meter and key, and saves them with the song. The key is read
/// from the song without drums once it has been split, otherwise from the full mix.
#[tauri::command]
async fn analyze_track(app: tauri::AppHandle, id: String) -> CmdResult<analyze::Analysis> {
    tauri::async_runtime::spawn_blocking(move || run_analysis(&app, &id)).await.map_err(|e| e.to_string())?.map_err(err)
}

fn run_analysis(app: &tauri::AppHandle, id: &str) -> Result<analyze::Analysis> {
    let state = app.state::<AppState>();
    let _use = state.model_use();
    let model = model_file(&state, BEAT_MODEL)?;
    let mix = state.library.read_mix(id)?;
    let pitched = state.library.read_pitched(id, &mix)?;
    let t = std::time::Instant::now();
    let mut guard = locked(&state.analyzer);
    if guard.is_none() {
        // CPU: faster than CoreML for this model (2.3 s vs 4.6 s per 3 minutes) and no compile wait
        *guard = Some(analyze::Analyzer::open(&model, infer::Device::Cpu, None)?);
    }
    let a = guard.as_mut().unwrap().analyze(&mix, pitched.as_ref(), separate::SAMPLE_RATE)?;
    drop(guard);
    eprintln!("analysed {id} in {:.1}s", t.elapsed().as_secs_f32());
    state.library.save_analysis(id, &a)?;
    Ok(a)
}

/// One stem from its specialist model (loaded on first use, kept until idle).
fn run_specialist(
    app: &tauri::AppHandle,
    stem: &str,
    model: &str,
    mix: &[Vec<f32>; 2],
    device: infer::Device,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Result<[Vec<f32>; 2]> {
    let state = app.state::<AppState>();
    let _use = state.model_use();
    let path = model_file(&state, model)?;
    let mut all = locked(&state.specialists);
    loop {
        if !matches!(all.get(model), Some(s) if s.device() == device.resolve()) {
            all.remove(model);
            let cache = state.cache_dir.join("coreml").join(model);
            all.insert(model.to_string(), Specialist::open(model, &path, device, &cache)?);
        }
        let s = all.get_mut(model).unwrap();
        match s.run(stem, mix, &mut progress, cancel) {
            Err(e) if retry_elsewhere(device, s.device(), &e, cancel) => {
                all.remove(model);
            }
            res => return res,
        }
    }
}

/// Redoes one stem ("bass" or "guitar") of an already split song with its specialist. Lead and
/// rhythm guitar, if the song has them, are split again from the new guitar.
#[tauri::command]
async fn improve_stem(app: tauri::AppHandle, id: String, stem: String, device: Option<String>) -> CmdResult<Track> {
    let cancel = begin_job(&app.state::<AppState>(), &id)?;
    let (app2, id2) = (app.clone(), id.clone());
    let res = tauri::async_runtime::spawn_blocking(move || -> Result<Track> {
        let state = app2.state::<AppState>();
        let (stem, model) =
            *SPECIALISTS.iter().find(|(s, _)| *s == stem).with_context(|| format!("no better model for {stem}"))?;
        let job = if stem == "bass" { "bass" } else { "guitar-stem" };
        let emit = |phase, done, total| {
            let _ = app2.emit("separate-progress", Progress { id: id2.clone(), job, phase, done, total });
        };
        emit("loading-model", 0, 0);
        let mix = state.library.read_mix(&id2)?;
        let better = run_specialist(
            &app2,
            stem,
            model,
            &mix,
            infer::Device::parse(device.as_deref().unwrap_or("auto"))?,
            &cancel,
            |d, n| emit("separating", d, n),
        )?;
        emit("writing", 0, 0);
        let t = state.library.replace_stem(&id2, stem, better, model)?;
        if stem == "guitar" && t.stems.iter().any(|n| n == "guitar-lead") {
            return run_guitar_split(&app2, &id2, device.as_deref(), &cancel);
        }
        Ok(t)
    })
    .await
    .map_err(|e| e.to_string());
    locked(&app.state::<AppState>().cancels).remove(&id);
    res?.map_err(err)
}

/// What to tell the user when a model isn't installed.
fn missing(id: &str) -> String {
    let title = models::manifest().models.iter().find(|m| m.id == id).map_or(id, |m| m.title.as_str());
    format!("The \u{201c}{title}\u{201d} model isn't installed yet. Add it in Settings \u{2192} Models.")
}

#[derive(Clone, serde::Serialize)]
struct ModelProgress {
    id: String,
    done: u64,
    total: u64,
}

#[tauri::command]
fn models_list(state: State<'_, AppState>) -> Vec<models::ModelStatus> {
    models::status(&state.models_dir)
}

/// Downloads a model, with "model-progress" events (at most one per percent).
#[tauri::command]
async fn model_download(
    app: tauri::AppHandle,
    id: String,
    source: Option<models::Source>,
) -> CmdResult<Vec<models::ModelStatus>> {
    let source = source.unwrap_or_default();
    let key = format!("model:{id}");
    let cancel = begin_job(&app.state::<AppState>(), &key)?;
    let app2 = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<AppState>();
        let mut last = u64::MAX;
        models::download(
            &state.models_dir,
            &id,
            &source,
            |done, total| {
                let pct = done * 100 / total.max(1);
                if pct != last {
                    last = pct;
                    let _ = app2.emit("model-progress", ModelProgress { id: id.clone(), done, total });
                }
            },
            &cancel,
        )
    })
    .await
    .map_err(|e| e.to_string());
    let state = app.state::<AppState>();
    locked(&state.cancels).remove(&key);
    res?.map_err(err)?;
    Ok(models::status(&state.models_dir))
}

#[tauri::command]
fn model_cancel(state: State<'_, AppState>, id: String) {
    if let Some(c) = locked(&state.cancels).get(&format!("model:{id}")) {
        c.store(true, Ordering::Relaxed);
    }
}

/// Whether the GPU is used, and the CUDA pack (Windows with an NVIDIA GPU).
#[tauri::command]
fn gpu_status(app: tauri::AppHandle) -> CmdResult<gpu_pack::GpuStatus> {
    let mut s = gpu_pack::status(&app.path().app_local_data_dir().map_err(|e| e.to_string())?);
    s.downloading = app.state::<AppState>().cancels.lock().unwrap().contains_key(&format!("model:{}", gpu_pack::ID));
    Ok(s)
}

/// Drops every loaded separation model, so the next job opens its model on the device `Auto`
/// now picks. Waits for running jobs.
fn reload_models(state: &AppState) {
    *state.separator.lock().unwrap() = None;
    state.specialists.lock().unwrap().clear();
    *state.lead_splitter.lock().unwrap() = None;
}

/// Downloads and installs the CUDA pack, with "model-progress" events under gpu_pack::ID;
/// model_cancel with that id stops it.
#[tauri::command]
async fn gpu_pack_download(app: tauri::AppHandle, source: Option<models::Source>) -> CmdResult<gpu_pack::GpuStatus> {
    let source = source.unwrap_or_default();
    let key = format!("model:{}", gpu_pack::ID);
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let state = app.state::<AppState>();
        let mut cancels = state.cancels.lock().unwrap();
        if cancels.contains_key(&key) {
            return Err("the CUDA pack is already downloading".into());
        }
        cancels.insert(key.clone(), cancel.clone());
    }
    let app2 = app.clone();
    let res = tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let data = app2.path().app_local_data_dir()?;
        let mut last = u64::MAX;
        gpu_pack::download(
            &data,
            &source,
            |done, total| {
                let pct = done * 100 / total.max(1);
                if pct != last {
                    last = pct;
                    let id = gpu_pack::ID.to_string();
                    let _ = app2.emit("model-progress", ModelProgress { id, done, total });
                }
            },
            &cancel,
        )?;
        reload_models(&app2.state::<AppState>());
        Ok(())
    })
    .await
    .map_err(|e| e.to_string());
    app.state::<AppState>().cancels.lock().unwrap().remove(&key);
    res?.map_err(err)?;
    gpu_status(app)
}

#[tauri::command]
async fn gpu_pack_remove(app: tauri::AppHandle) -> CmdResult<gpu_pack::GpuStatus> {
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        reload_models(&app2.state::<AppState>());
        gpu_pack::remove(&app2.path().app_local_data_dir()?)?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)?;
    gpu_status(app)
}

/// Adds a model from an .onnx file (with its .json beside it) the user converted themselves.
#[tauri::command]
async fn model_import(app: tauri::AppHandle, id: String, path: String) -> CmdResult<Vec<models::ModelStatus>> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        unload(&state, &id)?;
        models::import(&state.models_dir, &id, std::path::Path::new(&path))?;
        Ok(models::status(&state.models_dir))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

#[tauri::command(async)]
fn model_remove(state: State<'_, AppState>, id: String) -> CmdResult<Vec<models::ModelStatus>> {
    unload(&state, &id).map_err(err)?;
    models::remove(&state.models_dir, &state.cache_dir.join("coreml"), &id).map_err(err)?;
    Ok(models::status(&state.models_dir))
}

/// Lets go of a loaded model before its files change. Refuses while a job is using it.
fn unload(state: &AppState, id: &str) -> Result<()> {
    let busy = || anyhow::anyhow!("that model is working right now; try again when it's done");
    if id == DEFAULT_MODEL {
        *try_locked(&state.separator).ok_or_else(busy)? = None;
    } else if id == GUITAR_LEAD_MODEL {
        *try_locked(&state.lead_splitter).ok_or_else(busy)? = None;
    } else if id == BEAT_MODEL {
        *try_locked(&state.analyzer).ok_or_else(busy)? = None;
    } else if id == CHORD_MODEL {
        *try_locked(&state.chords).ok_or_else(busy)? = None;
    } else if id == NOTE_MODEL {
        *try_locked(&state.notes).ok_or_else(busy)? = None;
    } else if id == DRUM_MODEL {
        *try_locked(&state.drums).ok_or_else(busy)? = None;
    } else {
        try_locked(&state.specialists).ok_or_else(busy)?.remove(id);
    }
    Ok(())
}

#[tauri::command]
fn separate_cancel(state: State<'_, AppState>, id: String) {
    if let Some(c) = locked(&state.cancels).get(&id) {
        c.store(true, Ordering::Relaxed);
    }
}

fn with_player<T>(state: &AppState, f: impl FnOnce(&playback::Player) -> Result<T>) -> CmdResult<T> {
    let mut guard = locked(&state.player);
    if guard.is_none() {
        *guard = Some(playback::Player::new().context("open audio output").map_err(err)?);
    }
    f(guard.as_ref().unwrap()).map_err(err)
}

#[tauri::command]
async fn player_load(app: tauri::AppHandle, id: String) -> CmdResult<PlayerLoaded> {
    let app2 = app.clone();
    // counted here, in the order the requests arrive: of two loads running at once the later
    // request is the one the UI shows, whichever finishes reading first
    let turn = app.state::<AppState>().load_turn.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn_blocking(move || {
        let state = app2.state::<AppState>();
        let t0 = std::time::Instant::now();
        let inputs = state.library.playback_inputs(&id).map_err(err)?;
        let t1 = t0.elapsed();
        let stems = inputs.iter().map(|s| s.name.clone()).collect();
        let peaks = peaks(&inputs);
        let t2 = t0.elapsed();
        // resampled before taking the player: the status polls wait on that lock
        let rate = with_player(&state, |p| Ok(p.rate()))?;
        let ready = playback::prepare(inputs, rate).map_err(err)?;
        let duration = with_player(&state, |p| {
            anyhow::ensure!(state.load_turn.load(Ordering::SeqCst) == turn, "another song was opened meanwhile");
            p.install(ready)?;
            Ok(p.duration_secs())
        })?;
        eprintln!("player_load: read {:?}, peaks {:?}, player {:?}", t1, t2 - t1, t0.elapsed() - t2);
        *locked(&state.loaded) = Some(id.clone());
        Ok(PlayerLoaded { track_id: id, stems, duration, peaks, peak_rate: PEAK_RATE as f64 })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn prefs_get(state: State<'_, AppState>, id: String) -> CmdResult<Prefs> {
    state.library.prefs(&id).map_err(err)
}

/// The OS's preferred languages, most preferred first (e.g. "zh-Hans-CN"). The webview's
/// navigator.language can't be trusted for this on macOS: it reports the app's own localisation.
#[tauri::command]
fn system_locales() -> Vec<String> {
    sys_locale::get_locales().collect()
}

#[tauri::command(async)]
fn prefs_set(state: State<'_, AppState>, id: String, prefs: Prefs) -> CmdResult<()> {
    state.library.save_prefs(&id, &prefs).map_err(err)
}

#[tauri::command]
fn player_play(state: State<'_, AppState>) -> CmdResult<()> {
    with_player(&state, |p| {
        p.play();
        Ok(())
    })
}

#[tauri::command]
fn player_pause(state: State<'_, AppState>) -> CmdResult<()> {
    with_player(&state, |p| {
        p.pause();
        Ok(())
    })
}

#[tauri::command]
fn player_seek(state: State<'_, AppState>, seconds: f64) -> CmdResult<()> {
    with_player(&state, |p| {
        p.seek(seconds);
        Ok(())
    })
}

#[tauri::command]
fn player_set_stem(state: State<'_, AppState>, index: usize, gain: f32, mute: bool, solo: bool) -> CmdResult<()> {
    with_player(&state, |p| p.set_stem(index, gain, mute, solo))
}

#[tauri::command]
fn player_status(state: State<'_, AppState>) -> CmdResult<PlayerStatus> {
    with_player(&state, |p| {
        let s = p.status();
        Ok(PlayerStatus {
            position: s.position,
            duration: s.duration,
            playing: s.playing,
            counting: s.counting,
            passes: s.passes,
        })
    })
}

/// Speed (1 = as recorded) and transposition in semitones.
#[tauri::command]
fn player_tempo_pitch(state: State<'_, AppState>, speed: f32, semitones: f32) -> CmdResult<()> {
    with_player(&state, |p| {
        p.set_speed(speed);
        p.set_pitch(semitones);
        Ok(())
    })
}

/// Loop between `start` and `end` seconds; both `None` stops looping.
#[tauri::command]
fn player_loop(state: State<'_, AppState>, start: Option<f64>, end: Option<f64>) -> CmdResult<()> {
    with_player(&state, |p| {
        p.set_loop(start.zip(end));
        Ok(())
    })
}

/// Count-in clicks at `bpm` (`None`: off).
#[tauri::command]
fn player_count_in(state: State<'_, AppState>, bpm: Option<f32>, beats: u32) -> CmdResult<()> {
    with_player(&state, |p| {
        p.set_count_in(bpm, beats);
        Ok(())
    })
}

/// Models: $PRISJAM_MODELS, else the repo's models/ (development), else <app data>/models.
fn models_dir(app_data: &std::path::Path) -> PathBuf {
    if let Some(d) = std::env::var_os("PRISJAM_MODELS") {
        return d.into();
    }
    let dev = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../models"));
    if dev.exists() {
        return dev;
    }
    app_data.join("models")
}

/// Loads the default model on the default device in the background at startup, so the first
/// separation starts at once (CoreML takes ~5 s from its cache, ~30 s the very first time).
/// Like any model it is released if the app stays idle (release_idle_models).
fn preload_separator(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let Ok(model) = model_file(&state, DEFAULT_MODEL) else { return };
        state.preloading.store(true, Ordering::Relaxed); // before locking, so no one sees the lock taken without it
        let mut guard = locked(&state.separator);
        if guard.is_some() {
            state.preloading.store(false, Ordering::Relaxed);
            return;
        }
        let device = infer::Device::Auto;
        let cache = state.cache_dir.join("coreml").join(DEFAULT_MODEL);
        let t = std::time::Instant::now();
        match separate::Separator::open(&model, device, Some(&cache)) {
            Ok(sep) => {
                eprintln!("preloaded {DEFAULT_MODEL} in {:.1}s", t.elapsed().as_secs_f32());
                *guard = Some(WarmSeparator { model, sep });
            }
            Err(e) => eprintln!("preload failed (will retry on first separation): {e:#}"),
        }
        state.preloading.store(false, Ordering::Relaxed);
        drop(guard);
        // The specialists and the lead-guitar model load when first needed: kept loaded from
        // startup they held gigabytes the whole time.
        state.model_last_use.store(state.started.elapsed().as_millis() as u64, Ordering::SeqCst);
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            midi::spawn(app.handle().clone());
            let data = app.path().app_data_dir()?;
            let cache = app.path().app_cache_dir()?;
            gpu_pack::activate(&app.path().app_local_data_dir()?);
            app.manage(AppState {
                library: Library::open(data.join("library"))?,
                models_dir: models_dir(&data),
                cache_dir: cache,
                separator: Mutex::new(None),
                cancels: Mutex::new(HashMap::new()),
                player: Mutex::new(None),
                loaded: Mutex::new(None),
                load_turn: AtomicU64::new(0),
                preloading: AtomicBool::new(false),
                lead_splitter: Mutex::new(None),
                specialists: Mutex::new(HashMap::new()),
                chords: Mutex::new(None),
                notes: Mutex::new(None),
                drums: Mutex::new(None),
                analyzer: Mutex::new(None),
                model_jobs: AtomicUsize::new(0),
                model_last_use: AtomicU64::new(0),
                started: std::time::Instant::now(),
            });
            app.manage(tabs::ScoreState::default());
            app.manage(tablib::TabLib::open(data.join("tabs")));
            app.manage(tabedit::TabEditState::default());
            app.manage(sounds::Sounds::new(data.join("sounds")));
            app.manage(tone3000::Tone3000::default());
            tabsite::set_cache_dir(data.join("cache").join("tabsite"));
            tabsite::warm();
            preload_separator(app.handle().clone());
            release_idle_models(app.handle().clone());
            let lib = app.state::<AppState>().library.clone();
            std::thread::spawn(move || match lib.migrate_storage() {
                Ok(0) => {}
                Ok(freed) => eprintln!("library: converted old files, freed {} MB", freed >> 20),
                Err(e) => eprintln!("library: storage conversion stopped: {e:#}"),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            library_list,
            library_import,
            library_delete,
            separate_track,
            separate_cancel,
            models_list,
            model_download,
            model_cancel,
            model_import,
            model_remove,
            gpu_status,
            gpu_pack_download,
            gpu_pack_remove,
            split_guitar,
            improve_stem,
            analysis_get,
            analyze_track,
            chords_get,
            analyze_chords,
            chords_set,
            analyze_notes,
            notes_export_midi,
            export_audio,
            files_existing,
            notes_export_gp5,
            tabs::score_get,
            tabs::score_edit,
            tabs::score_undo,
            tabs::score_redo,
            tabs::score_reset,
            tabs::score_hear,
            tabsite::tabsite_search,
            tabsite::tabsite_details,
            tabsite::tabsite_import,
            tabsite::tabsite_open,
            tabsite::tabsite_find,
            tabsite::tabsite_home,
            tabsite::tabsite_artist,
            tabsite::tabsite_letter,
            tablib::tablib_list,
            tablib::tablib_download,
            tablib::tablib_add_files,
            tablib::tablib_remove,
            tablib::tablib_score,
            tablib::tablib_reveal,
            tablib::tablib_use,
            tablib::tablib_load,
            tablib::tablib_voice,
            tabedit::tabedit_get,
            tabedit::tabedit_edit,
            tabedit::tabedit_undo,
            tabedit::tabedit_redo,
            tabedit::tabedit_revert,
            tabedit::tabedit_save_gp5,
            tabedit::tabedit_new,
            sounds::sounds_list,
            sounds::sounds_models,
            sounds::sounds_rigs,
            sounds::sounds_catalog,
            sounds::sounds_download,
            sounds::sounds_cancel,
            sounds::sounds_remove,
            sounds::sounds_preview,
            tones::tones_list,
            tones::tones_import,
            tones::tones_remove,
            tone3000::tones_fetch,
            tone3000::tone3000_status,
            tone3000::tone3000_set_key,
            tone3000::tone3000_sign_out,
            tone3000::tone3000_cancel,
            tone3000::tone3000_open,
            tone3000::tone3000_pick,
            print_page,
            open_release,
            report_bug,
            find_sections,
            player_load,
            player_play,
            player_pause,
            player_seek,
            player_set_stem,
            player_status,
            player_tempo_pitch,
            player_loop,
            player_count_in,
            prefs_get,
            prefs_set,
            tuning_get,
            tuning_set,
            system_locales,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the app");
}

#[cfg(test)]
mod tests {
    use super::is_release_page;

    #[test]
    fn only_prisjam_release_pages_are_opened() {
        assert!(is_release_page("https://github.com/beyond009/prisjam/releases"));
        assert!(is_release_page("https://github.com/beyond009/prisjam/releases/tag/v0.1.6"));
        assert!(!is_release_page("https://github.com/beyond009/prisjam/releases-evil"));
        assert!(!is_release_page("https://github.com/someone/else/releases/tag/v1"));
        assert!(!is_release_page("http://github.com/beyond009/prisjam/releases"));
        assert!(!is_release_page("https://github.com/beyond009/prisjam/releases/x y"));
        assert!(!is_release_page("https://github.com/beyond009/prisjam/releases/\"x"));
        assert!(!is_release_page("file:///etc/passwd"));
    }
}
