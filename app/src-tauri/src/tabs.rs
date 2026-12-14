//! A song's score (tablature of its guitar and bass stems, `score::Score`): made from the
//! transcribed notes on the song's beats until the user changes it, then kept as they left it in
//! `<library>/<id>/score.json`. Edits go through `score::edit` with undo and redo; each track can
//! be heard through the plucked-string synth as an extra stem of the player ("tab:<stem>").

use crate::{err, song_grid, song_tuning, stem_tab, tab_settings, with_player, AppState, CmdResult, Mark};
use anyhow::{Context, Result};
use score::edit::{Cursor, Edit, History};
use score::Score;
use tauri::State;

/// The score being looked at and edited.
pub struct Current {
    id: String,
    score: Score,
    /// Changed by the user (saved), rather than made from the notes.
    edited: bool,
    history: History,
}

#[derive(Default)]
pub struct ScoreState(std::sync::Mutex<Option<Current>>);

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedScore {
    version: u32,
    score: Score,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreView {
    score: Score,
    edited: bool,
    can_undo: bool,
    can_redo: bool,
    /// Where the cursor goes after an edit.
    cursor: Option<Cursor>,
}

fn view(c: &Current, cursor: Option<Cursor>) -> ScoreView {
    ScoreView {
        score: c.score.clone(),
        edited: c.edited,
        can_undo: c.history.can_undo(),
        can_redo: c.history.can_redo(),
        cursor,
    }
}

fn path(state: &AppState, id: &str) -> Result<std::path::PathBuf> {
    Ok(state.library.song_dir(id)?.join("score.json"))
}

fn load(state: &AppState, id: &str) -> Result<Option<Score>> {
    let p = path(state, id)?;
    let Ok(s) = std::fs::read_to_string(&p) else { return Ok(None) };
    let saved: SavedScore = serde_json::from_str(&s).with_context(|| format!("reading {}", p.display()))?;
    Ok(Some(saved.score))
}

fn save(state: &AppState, id: &str, score: &Score) -> Result<()> {
    let p = path(state, id)?;
    let tmp = p.with_extension("json.part");
    std::fs::write(&tmp, serde_json::to_vec(&SavedScore { version: 1, score: score.clone() })?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

/// The score made from the song's notes, in its tuning: a track per guitar or bass stem with
/// notes, guitars first.
fn generate(state: &AppState, id: &str, sections: Vec<Mark>, chords: Vec<Mark>) -> Result<Score> {
    let notes = state.library.notes(id)?.context("no notes yet")?;
    let grid = song_grid(state, id, &notes)?;
    let mut stems: Vec<&String> = notes.stems.keys().filter(|s| tab_settings(s).is_some()).collect();
    anyhow::ensure!(!stems.is_empty(), "no guitar, bass or drum notes yet");
    // guitars, the bass, then the drums (which to_score keeps apart, in `drums`)
    stems.sort_by_key(|s| (*s == "drums", *s == "bass", (*s).clone()));
    let tuned = song_tuning(state, id, &notes)?;
    let tabs: Vec<(&String, analyze::Tab)> =
        stems.into_iter().map(|s| Ok((s, stem_tab(s, &notes, &grid, tuned)?))).collect::<Result<_>>()?;
    let title = state.library.get(id).map(|t| t.title).unwrap_or_default();
    let song = analyze::gp5::Song {
        title: &title,
        artist: "",
        grid: &grid,
        tracks: tabs
            .iter()
            .map(|(s, tab)| {
                let (_, name, program) = tab_settings(s).unwrap();
                analyze::gp5::Track { name, tab, program }
            })
            .collect(),
        sections: sections.into_iter().map(|m| (m.t, m.name)).collect(),
        chords: chords.into_iter().map(|m| (m.t, m.name)).collect(),
    };
    let mut score = analyze::gp5::to_score(&song);
    for (t, (stem, _)) in score.tracks.iter_mut().chain(score.drums.iter_mut()).zip(&tabs) {
        t.stem = Some((*stem).clone());
    }
    Ok(score)
}

/// Makes `id` the current score if it isn't: the saved one, else one made from the notes. An
/// unedited score is made again every time, so it follows new notes, beats and chords.
fn ensure<'a>(
    state: &AppState,
    cur: &'a mut Option<Current>,
    id: &str,
    sections: Vec<Mark>,
    chords: Vec<Mark>,
) -> Result<&'a mut Current> {
    let same = cur.as_ref().is_some_and(|c| c.id == id);
    if same && cur.as_ref().unwrap().edited {
        return Ok(cur.as_mut().unwrap());
    }
    let (score, edited) = match load(state, id)? {
        Some(s) => (s, true),
        None => (generate(state, id, sections, chords)?, false),
    };
    match cur {
        Some(c) if same => {
            c.score = score;
            c.edited = edited;
        }
        _ => *cur = Some(Current { id: id.to_string(), score, edited, history: History::default() }),
    }
    Ok(cur.as_mut().unwrap())
}

/// The song's score; `sections` and `chords` (as the UI shows them) go into one made from the notes.
#[tauri::command]
pub fn score_get(
    state: State<'_, AppState>,
    scores: State<'_, ScoreState>,
    id: String,
    sections: Vec<Mark>,
    chords: Vec<Mark>,
) -> CmdResult<ScoreView> {
    let mut cur = scores.0.lock().unwrap();
    ensure(&state, &mut cur, &id, sections, chords).map(|c| view(c, None)).map_err(err)
}

fn current<'a>(cur: &'a mut Option<Current>, id: &str) -> Result<&'a mut Current> {
    cur.as_mut().filter(|c| c.id == id).context("the score isn't loaded; open the song again")
}

#[tauri::command]
pub fn score_edit(
    state: State<'_, AppState>,
    scores: State<'_, ScoreState>,
    id: String,
    edit: Edit,
) -> CmdResult<ScoreView> {
    let run = || -> Result<ScoreView> {
        let mut cur = scores.0.lock().unwrap();
        let c = current(&mut cur, &id)?;
        let cursor = c.history.apply(&mut c.score, &edit)?;
        c.edited = true;
        save(&state, &id, &c.score)?;
        Ok(view(c, cursor))
    };
    run().map_err(err)
}

#[tauri::command]
pub fn score_undo(state: State<'_, AppState>, scores: State<'_, ScoreState>, id: String) -> CmdResult<ScoreView> {
    let run = || -> Result<ScoreView> {
        let mut cur = scores.0.lock().unwrap();
        let c = current(&mut cur, &id)?;
        c.history.undo(&mut c.score)?;
        c.edited = true;
        save(&state, &id, &c.score)?;
        Ok(view(c, None))
    };
    run().map_err(err)
}

#[tauri::command]
pub fn score_redo(state: State<'_, AppState>, scores: State<'_, ScoreState>, id: String) -> CmdResult<ScoreView> {
    let run = || -> Result<ScoreView> {
        let mut cur = scores.0.lock().unwrap();
        let c = current(&mut cur, &id)?;
        c.history.redo(&mut c.score)?;
        c.edited = true;
        save(&state, &id, &c.score)?;
        Ok(view(c, None))
    };
    run().map_err(err)
}

/// Drops the user's changes: the score is made from the notes again (and can be undone).
#[tauri::command]
pub fn score_reset(
    state: State<'_, AppState>,
    scores: State<'_, ScoreState>,
    id: String,
    sections: Vec<Mark>,
    chords: Vec<Mark>,
) -> CmdResult<ScoreView> {
    let run = || -> Result<ScoreView> {
        let mut cur = scores.0.lock().unwrap();
        let fresh = generate(&state, &id, sections, chords)?;
        let c = current(&mut cur, &id)?;
        let before = std::mem::replace(&mut c.score, fresh);
        c.history.push(before);
        c.edited = false;
        let p = path(&state, &id)?;
        if p.exists() {
            std::fs::remove_file(p)?;
        }
        Ok(view(c, None))
    };
    run().map_err(err)
}

/// Makes `score` the song's score (saved, as if edited), the one before it kept for undo.
pub fn replace(state: &AppState, scores: &ScoreState, id: &str, score: Score) -> Result<ScoreView> {
    save(state, id, &score)?;
    let mut cur = scores.0.lock().unwrap();
    match cur.as_mut() {
        Some(c) if c.id == id => {
            let before = std::mem::replace(&mut c.score, score);
            c.history.push(before);
            c.edited = true;
        }
        _ => *cur = Some(Current { id: id.to_string(), score, edited: true, history: History::default() }),
    }
    Ok(view(cur.as_ref().unwrap(), None))
}

/// A synth stem in the player.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Heard {
    stem: String,
    index: usize,
}

/// Plays the tracks of these stems with the synth into the player (as stems "tab:<stem>", muted
/// until the UI unmutes them), as the score is now. Returns their indices in the player.
#[tauri::command]
pub async fn score_hear(app: tauri::AppHandle, id: String, stems: Vec<String>) -> CmdResult<Vec<Heard>> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<Heard>> {
        let state = app.state::<AppState>();
        let scores = app.state::<ScoreState>();
        let score = {
            let cur = scores.0.lock().unwrap();
            cur.as_ref().filter(|c| c.id == id).map(|c| c.score.clone()).context("the score isn't loaded")?
        };
        anyhow::ensure!(state.loaded.lock().unwrap().as_deref() == Some(id.as_str()), "the song isn't loaded");
        let player =
            |f: &dyn Fn(&playback::Player) -> Result<usize>| with_player(&state, f).map_err(anyhow::Error::msg);
        let rate = player(&|p| Ok(p.device().1 as usize))? as u32;
        let frames = player(&|p| Ok((p.duration_secs() * rate as f64) as usize))?;
        let mut out = Vec::new();
        for stem in stems {
            let Some(ti) = score.tracks.iter().position(|t| t.stem.as_deref() == Some(stem.as_str())) else { continue };
            let mono = score::synth::render_track(&score, ti, rate, frames);
            let input =
                playback::StemInput { name: format!("tab:{stem}"), channels: [mono.clone(), mono], sample_rate: rate };
            let input = std::sync::Mutex::new(Some(input));
            let index = player(&|p| p.put_stem(input.lock().unwrap().take().context("used")?))?;
            out.push(Heard { stem, index });
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// The score as it is now (edited or made from the notes), for exporting.
pub fn for_export(
    state: &AppState,
    scores: &ScoreState,
    id: &str,
    sections: Vec<Mark>,
    chords: Vec<Mark>,
) -> Result<Score> {
    let mut cur = scores.0.lock().unwrap();
    Ok(ensure(state, &mut cur, id, sections, chords)?.score.clone())
}
