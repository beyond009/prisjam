//! Editing one of the user's tabs. The Guitar Pro file it came as stays as it was: the tab as
//! changed is kept beside it (`<id>.edited.json`) and read in its place from then on, so going
//! back to the original is always possible. Edits go through `score::edit` with undo and redo,
//! as a song's score does, and the result can be saved out as a Guitar Pro 5 file.

use crate::tablib::TabLib;
use crate::{err, CmdResult};
use anyhow::{Context, Result};
use score::edit::{Cursor, Edit, History};
use score::Score;
use std::path::PathBuf;
use tauri::State;

/// The tab being edited.
struct Current {
    id: String,
    score: Score,
    edited: bool,
    history: History,
    /// The tab as its file has it, read the first time a change is kept.
    original: Option<Score>,
}

#[derive(Default)]
pub struct TabEditState(std::sync::Mutex<Option<Current>>);

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedScore {
    version: u32,
    score: Score,
}

/// As a song's `ScoreView`: the score, whether it differs from the file, what can be undone, and
/// where the cursor goes after an edit.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabView {
    score: Score,
    edited: bool,
    can_undo: bool,
    can_redo: bool,
    cursor: Option<Cursor>,
}

fn view(c: &Current, cursor: Option<Cursor>) -> TabView {
    TabView {
        score: c.score.clone(),
        edited: c.edited,
        can_undo: c.history.can_undo(),
        can_redo: c.history.can_redo(),
        cursor,
    }
}

/// Where a tab's changes are kept.
pub fn edited_path(lib: &TabLib, id: &str) -> Result<PathBuf> {
    let file = lib.path(id)?;
    let name = file.file_stem().and_then(|s| s.to_str()).context("a tab's file has no name")?.to_string();
    Ok(file.with_file_name(format!("{name}.edited.json")))
}

/// The tab as the user left it, if they changed it.
pub fn load_edited(lib: &TabLib, id: &str) -> Result<Option<Score>> {
    let p = edited_path(lib, id)?;
    let Ok(s) = std::fs::read_to_string(&p) else { return Ok(None) };
    let saved: SavedScore = serde_json::from_str(&s).with_context(|| format!("reading {}", p.display()))?;
    Ok(Some(saved.score))
}

/// Keeps the tab as it is now: beside its file while it differs from it, and not at all once it is
/// the same again (undone back to it, say), so it shows as changed only while it is.
fn keep(lib: &TabLib, c: &mut Current) -> Result<()> {
    if c.original.is_none() {
        c.original = Some(lib.original(&c.id)?);
    }
    c.edited = c.original.as_ref() != Some(&c.score);
    if c.edited {
        save(lib, &c.id, &c.score)
    } else {
        let p = edited_path(lib, &c.id)?;
        if p.exists() {
            std::fs::remove_file(&p)?;
        }
        Ok(())
    }
}

fn save(lib: &TabLib, id: &str, score: &Score) -> Result<()> {
    let p = edited_path(lib, id)?;
    let tmp = p.with_extension("json.part");
    std::fs::write(&tmp, serde_json::to_vec(&SavedScore { version: 1, score: score.clone() })?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

/// Makes `id` the tab being edited if it isn't (its changes kept for undo while it stays so).
fn ensure<'a>(lib: &TabLib, cur: &'a mut Option<Current>, id: &str) -> Result<&'a mut Current> {
    if cur.as_ref().is_none_or(|c| c.id != id) {
        let edited = edited_path(lib, id)?.is_file();
        let score = lib.score(id)?;
        *cur = Some(Current { id: id.to_string(), score, edited, history: History::default(), original: None });
    }
    Ok(cur.as_mut().unwrap())
}

/// The tab to edit: as changed, else as its file has it.
#[tauri::command]
pub fn tabedit_get(lib: State<'_, TabLib>, edits: State<'_, TabEditState>, id: String) -> CmdResult<TabView> {
    let mut cur = edits.0.lock().unwrap();
    ensure(&lib, &mut cur, &id).map(|c| view(c, None)).map_err(err)
}

/// One change, kept at once.
#[tauri::command]
pub fn tabedit_edit(
    lib: State<'_, TabLib>,
    edits: State<'_, TabEditState>,
    id: String,
    edit: Edit,
) -> CmdResult<TabView> {
    let run = || -> Result<TabView> {
        let mut cur = edits.0.lock().unwrap();
        let c = ensure(&lib, &mut cur, &id)?;
        let cursor = c.history.apply(&mut c.score, &edit)?;
        keep(&lib, c)?;
        Ok(view(c, cursor))
    };
    run().map_err(err)
}

#[tauri::command]
pub fn tabedit_undo(lib: State<'_, TabLib>, edits: State<'_, TabEditState>, id: String) -> CmdResult<TabView> {
    let run = || -> Result<TabView> {
        let mut cur = edits.0.lock().unwrap();
        let c = ensure(&lib, &mut cur, &id)?;
        c.history.undo(&mut c.score)?;
        keep(&lib, c)?;
        Ok(view(c, None))
    };
    run().map_err(err)
}

#[tauri::command]
pub fn tabedit_redo(lib: State<'_, TabLib>, edits: State<'_, TabEditState>, id: String) -> CmdResult<TabView> {
    let run = || -> Result<TabView> {
        let mut cur = edits.0.lock().unwrap();
        let c = ensure(&lib, &mut cur, &id)?;
        c.history.redo(&mut c.score)?;
        keep(&lib, c)?;
        Ok(view(c, None))
    };
    run().map_err(err)
}

/// Back to the tab as its file has it (and the changes can be undone).
#[tauri::command]
pub fn tabedit_revert(lib: State<'_, TabLib>, edits: State<'_, TabEditState>, id: String) -> CmdResult<TabView> {
    let run = || -> Result<TabView> {
        let mut cur = edits.0.lock().unwrap();
        let c = ensure(&lib, &mut cur, &id)?;
        let p = edited_path(&lib, &id)?;
        if p.exists() {
            std::fs::remove_file(&p)?;
        }
        let original = lib.original(&id)?;
        c.original = Some(original.clone());
        let before = std::mem::replace(&mut c.score, original);
        c.history.push(before);
        c.edited = false;
        Ok(view(c, None))
    };
    run().map_err(err)
}

/// A new, empty tab in the user's tabs, to write in: `bars` bars of `num`/`den` at `tempo`, one
/// guitar (or bass, `bass`) track in standard tuning.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn tabedit_new(
    lib: State<'_, TabLib>,
    title: String,
    artist: String,
    bass: bool,
    tempo: f32,
    num: u8,
    den: u8,
    bars: usize,
) -> CmdResult<crate::tablib::LocalTab> {
    let run = || -> Result<crate::tablib::LocalTab> {
        let title = if title.trim().is_empty() { "Untitled".to_string() } else { title.trim().to_string() };
        let instrument = if bass { score::Instrument::Bass } else { score::Instrument::Guitar };
        let score = score::edit::blank(&title, &artist, instrument, tempo, num, den, bars.clamp(1, 999))?;
        lib.add(&score::gp::write(&score), &format!("{title}.gp5"), Some(&title), Some(&artist), None, None)
    };
    run().map_err(err)
}

/// The tab as it is now, written as a Guitar Pro 5 file at `path`.
#[tauri::command]
pub async fn tabedit_save_gp5(app: tauri::AppHandle, id: String, path: String) -> CmdResult<()> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let lib = app.state::<TabLib>();
        let edits = app.state::<TabEditState>();
        let score = {
            let cur = edits.0.lock().unwrap();
            match cur.as_ref().filter(|c| c.id == id) {
                Some(c) => c.score.clone(),
                None => lib.score(&id)?,
            }
        };
        let path = std::path::Path::new(&path);
        let tmp = path.with_extension("gp5.part");
        std::fs::write(&tmp, score::gp::write(&score)).with_context(|| format!("writing {}", path.display()))?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use score::edit::Cursor;

    #[test]
    fn edits_are_kept_beside_the_file_and_can_be_dropped() {
        let dir = std::env::temp_dir().join(format!("prisjam-tabedit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lib = TabLib::open(dir.clone());
        let bar = || score::Bar {
            voice2: Vec::new(),
            beats: vec![score::Beat {
                dur: score::Duration::plain(1),
                notes: vec![],
                text: None,
                stroke: None,
                whammy: None,
                chord: None,
            }],
        };
        let song = score::Score {
            title: "Test".into(),
            artist: String::new(),
            tempo: 120.0,
            drums: Vec::new(),
            source: None,
            bars: vec![score::MasterBar::new(4, 4), score::MasterBar::new(4, 4)],
            tracks: vec![score::Track {
                name: "Guitar".into(),
                instrument: score::Instrument::Guitar,
                stem: None,
                strings: vec![64, 59, 55, 50, 45, 40],
                frets: 22,
                capo: 0,
                program: 27,
                bars: vec![bar(), bar()],
            }],
        };
        let t = lib.add(&score::gp::write(&song), "test.gp5", None, None, None, None).unwrap();
        let at = Cursor { track: 0, bar: 1, beat: 0, string: 2 };

        let mut cur = None;
        let c = ensure(&lib, &mut cur, &t.id).unwrap();
        assert!(!c.edited);
        c.history.apply(&mut c.score, &Edit::SetFret { at, fret: 7 }).unwrap();
        save(&lib, &t.id, &c.score).unwrap();
        let fret = |s: &Score| s.tracks[0].bars[1].beats[0].notes.iter().find(|n| n.string == 2).map(|n| n.fret);

        // read back in place of the file, and listed as changed
        assert_eq!(fret(&lib.score(&t.id).unwrap()), Some(7));
        assert_eq!(fret(&lib.original(&t.id).unwrap()), None);
        assert!(lib.list()[0].edited);

        // undone back to the file: no longer changed, nothing kept beside it
        c.history.undo(&mut c.score).unwrap();
        keep(&lib, c).unwrap();
        assert!(!c.edited);
        assert!(!edited_path_exists(&dir));
        assert!(!lib.list()[0].edited);
        c.history.redo(&mut c.score).unwrap();
        keep(&lib, c).unwrap();
        assert!(c.edited);
        assert!(lib.list()[0].edited);

        // removing the tab takes its changes too
        lib.remove(&t.id).unwrap();
        assert!(!edited_path_exists(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn edited_path_exists(dir: &std::path::Path) -> bool {
        std::fs::read_dir(dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".edited.json"))
    }
}
