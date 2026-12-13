//! Finding tabs on gprotab.net (Guitar Pro files shared by its users) and bringing one into a
//! song: searched and downloaded from inside the app, laid onto the recording (`score::align`),
//! and kept with its source so the app can always say where it came from.
//!
//! The site has no API: its search and tab pages are read as HTML, which is small and regular.

use crate::{err, tab_settings, tabs, AppState, CmdResult};
use anyhow::{bail, ensure, Context, Result};
use std::time::Duration;

pub const SITE: &str = "gprotab.net";
const BASE: &str = "https://gprotab.net";

/// A tab in the search results.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub artist: String,
    pub song: String,
    /// The tab's page on the site, from its root: /en/tabs/<artist>/<song>.
    pub path: String,
}

/// What a tab's page says about it.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    /// gp3, gp4, gp5, gpx, gp…
    pub file_type: String,
    pub size: String,
    pub downloads: String,
    pub rating: String,
}

fn agent() -> ureq::Agent {
    ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .proxy(ureq::Proxy::try_from_env())
            .max_redirects(5)
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent("PrisJam (open-source practice app)")
            .build(),
    )
}

fn get(agent: &ureq::Agent, url: &str, limit: u64) -> Result<(Vec<u8>, Option<String>)> {
    let mut resp = agent.get(url).call().with_context(|| format!("couldn't reach {SITE}"))?;
    let disposition = resp.headers().get("content-disposition").and_then(|v| v.to_str().ok()).map(str::to_string);
    let body = resp.body_mut().with_config().limit(limit).read_to_vec().with_context(|| format!("reading {url}"))?;
    Ok((body, disposition))
}

/// Letters and digits only, lower case, single spaces: how the site's search wants it.
fn plain(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let c = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match c {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// The text of the next `<a ... class="CLASS">TEXT</a>` after `from`, with its href.
fn link(html: &str, class: &str, from: usize) -> Option<(String, String, usize)> {
    let mark = format!("class=\"{class}\">");
    let i = from + html[from..].find(&mark)?;
    let text_start = i + mark.len();
    let text_end = text_start + html[text_start..].find('<')?;
    let tag_start = html[..i].rfind("<a ")?;
    let tag = &html[tag_start..i];
    let h = tag.find("href=\"")? + 6;
    let href = &tag[h..h + tag[h..].find('"')?];
    Some((unescape(href), unescape(&html[text_start..text_end]), text_end))
}

/// The tabs listed on a search results page.
fn parse_search(html: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = html[at..].find("class=\"tab search-tab\"").map(|i| at + i) {
        let Some((_, artist, j)) = link(html, "tab-band", i) else { break };
        let Some((path, song, k)) = link(html, "tab-name", j) else { break };
        if valid_path(&path) {
            out.push(Hit { artist, song, path });
        }
        at = k;
    }
    out
}

/// The cell after `<td>LABEL</td>` on a tab's page.
fn cell(html: &str, label: &str) -> String {
    let mark = format!("<td>{label}</td>");
    let Some(i) = html.find(&mark) else { return String::new() };
    let rest = &html[i + mark.len()..];
    let Some(a) = rest.find("<td") else { return String::new() };
    let rest = &rest[a..];
    let Some(b) = rest.find('>') else { return String::new() };
    let rest = &rest[b + 1..];
    let end = rest.find("</td>").unwrap_or(rest.len());
    // Strip tags inside (the rating is drawn; its text is in <strong>).
    let mut text = String::new();
    let mut inside = false;
    for c in rest[..end].chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => text.push(c),
            _ => {}
        }
    }
    unescape(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn parse_details(html: &str) -> Details {
    Details {
        file_type: cell(html, "Tab file type").to_lowercase(),
        size: cell(html, "File size"),
        downloads: cell(html, "Times downloaded"),
        rating: cell(html, "Rating"),
    }
}

/// A tab page's path as the site writes it, and nothing else (it goes into a URL).
fn valid_path(p: &str) -> bool {
    let parts: Vec<&str> = p.split('/').collect();
    parts.len() == 5
        && parts[0].is_empty()
        && parts[1] == "en"
        && parts[2] == "tabs"
        && parts[3..]
            .iter()
            .all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
}

fn search_once(agent: &ureq::Agent, q: &str) -> Result<Vec<Hit>> {
    let enc: String = q.split(' ').collect::<Vec<_>>().join("+");
    let (body, _) = get(agent, &format!("{BASE}/en/search?type=song&q={enc}"), 4 << 20)?;
    Ok(parse_search(&String::from_utf8_lossy(&body)))
}

/// Tabs for a song: `query` is a song name, or "artist - song" as files are often named. The site
/// matches song names only, so an artist given is used to put that artist's tabs first, and words
/// are dropped from the front of a query that finds nothing (a leading artist name).
pub fn search(query: &str) -> Result<Vec<Hit>> {
    let agent = agent();
    let parts: Vec<String> = query.split(" - ").map(plain).filter(|s| !s.is_empty()).collect();
    ensure!(!parts.is_empty(), "type a song name to search for");
    let mut hits: Vec<Hit> = Vec::new();
    let add = |found: Vec<Hit>, hits: &mut Vec<Hit>| {
        for h in found {
            if !hits.iter().any(|x| x.path == h.path) {
                hits.push(h);
            }
        }
    };
    // "Artist - Song": the song part first; also the other way round.
    let tries: Vec<&String> = if parts.len() >= 2 { vec![&parts[1], &parts[0]] } else { vec![&parts[0]] };
    for q in &tries {
        let mut words: Vec<&str> = q.split(' ').collect();
        loop {
            let found = search_once(&agent, &words.join(" "))?;
            if !found.is_empty() || words.len() <= 1 {
                add(found, &mut hits);
                break;
            }
            words.remove(0);
        }
        if parts.len() >= 2 && !hits.is_empty() {
            break;
        }
    }
    // Tabs by the artist named (or whose name is in the query) first, then by name.
    let all = plain(query);
    let by_artist = |h: &Hit| {
        let a = plain(&h.artist);
        !a.is_empty() && (all.contains(&a) || parts.iter().any(|p| a.contains(p.as_str())))
    };
    hits.sort_by_key(|h| !by_artist(h));
    Ok(hits)
}

pub fn details(path: &str) -> Result<Details> {
    ensure!(valid_path(path), "not a tab on {SITE}");
    let (body, _) = get(&agent(), &format!("{BASE}{path}"), 4 << 20)?;
    Ok(parse_details(&String::from_utf8_lossy(&body)))
}

/// The tab's file: its bytes and the name the site gives it.
pub fn download(path: &str) -> Result<(Vec<u8>, String)> {
    ensure!(valid_path(path), "not a tab on {SITE}");
    let (body, disposition) = get(&agent(), &format!("{BASE}{path}?download"), 32 << 20)?;
    let name = disposition
        .and_then(|d| {
            d.split("filename=").nth(1).map(|s| s.trim_matches(|c| c == '"' || c == ';' || c == ' ').to_string())
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| format!("{}.gp", path.rsplit('/').next().unwrap_or("tab")));
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect();
    Ok((body, name))
}

#[tauri::command]
pub async fn tabsite_search(query: String) -> CmdResult<Vec<Hit>> {
    tauri::async_runtime::spawn_blocking(move || search(&query)).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn tabsite_details(path: String) -> CmdResult<Details> {
    tauri::async_runtime::spawn_blocking(move || details(&path)).await.map_err(|e| e.to_string())?.map_err(err)
}

/// Opens a page of the site in the browser (the source of a tab, or its search).
#[tauri::command]
pub fn tabsite_open(url: String) -> CmdResult<()> {
    let ok = url.strip_prefix(BASE).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        && !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\');
    if !ok {
        return Err(format!("not a page on {SITE}"));
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(&url).status();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(&url).status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(&url).status();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// What came in with a tab.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    view: tabs::ScoreView,
    /// Tracks in the file (drums left out) and how many of them were matched to a stem.
    tracks: usize,
    matched: usize,
    /// How well the tab fits the recording: 0 (well) to 1.
    cost: f64,
}

/// Downloads the tab at `path` and makes it the song's score, laid onto its recording; the old
/// score can be had back with undo, or by starting over.
#[tauri::command]
pub async fn tabsite_import(app: tauri::AppHandle, id: String, hit: HitIn) -> CmdResult<Imported> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || -> Result<Imported> {
        let state = app.state::<AppState>();
        let scores = app.state::<tabs::ScoreState>();
        let (bytes, name) = download(&hit.path)?;
        let dir = state.library.song_dir(&id)?.join("tabs");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(&name), &bytes)?;
        let (mut score, _) = match score::gp::read(&bytes) {
            Ok(s) => s,
            Err(_) if bytes.starts_with(b"PK") || bytes.starts_with(b"BCFZ") || bytes.starts_with(b"BCFS") => {
                bail!("this tab is in the newer Guitar Pro 6–8 format, which can't be read yet; try another")
            }
            Err(e) => return Err(e),
        };
        ensure!(!score.tracks.is_empty(), "this tab has no guitar or bass parts");
        score.source = Some(score::Source {
            site: SITE.into(),
            url: format!("{BASE}{}", hit.path),
            artist: hit.artist.clone(),
            title: hit.song.clone(),
        });
        let (laid, fit) = lay_onto(&state, &id, score)?;
        let tracks = laid.tracks.len();
        let matched = fit.0;
        let view = tabs::replace(&state, &scores, &id, laid)?;
        Ok(Imported { view, tracks, matched, cost: fit.1 })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// A search result as the UI sends it back.
#[derive(serde::Deserialize)]
pub struct HitIn {
    artist: String,
    song: String,
    path: String,
}

/// The score aligned to the song's beats and notes, its tracks matched to the song's stems; with
/// how many tracks matched one and the cost of the alignment.
fn lay_onto(state: &AppState, id: &str, score: score::Score) -> Result<(score::Score, (usize, f64))> {
    let analysis = state.library.analysis(id)?.context("find the song's beats first")?;
    let notes = state
        .library
        .notes(id)?
        .context("the song's notes are needed to line the tab up: make the tab of a guitar or bass stem first")?;
    let stems: Vec<(String, score::Instrument, Vec<score::align::Heard>)> = notes
        .stems
        .iter()
        .filter_map(|(s, n)| {
            let (inst, _, _) = tab_settings(s)?;
            Some((
                s.clone(),
                inst,
                n.notes.iter().map(|n| score::align::Heard { start: n.start, end: n.end, pitch: n.pitch }).collect(),
            ))
        })
        .collect();
    ensure!(!stems.is_empty(), "the song's guitar or bass notes are needed to line the tab up");
    let heard: Vec<score::align::Heard> = stems.iter().flat_map(|s| s.2.iter().copied()).collect();
    let (mut aligned, fit) = score::align::align(&score, &analysis.beats, &heard)?;
    let owners = score::align::match_stems(&aligned, &stems);
    for (t, o) in aligned.tracks.iter_mut().zip(&owners) {
        t.stem = o.clone();
    }
    let matched = owners.iter().filter(|o| o.is_some()).count();
    // A stem with no track matched still gets the closest of its instrument, so its lane shows the tab.
    for (s, inst, _) in &stems {
        if aligned.tracks.iter().any(|t| t.stem.as_deref() == Some(s)) {
            continue;
        }
        if let Some(t) = aligned.tracks.iter_mut().find(|t| t.instrument == *inst && t.stem.is_none()) {
            t.stem = Some(s.clone());
        }
    }
    Ok((aligned, (matched, fit.cost)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_search_results() {
        let html = r#"<h1>Search</h1>
            <div class="tab search-tab">
                <img src="/uploads/bands/guns-n-roses.webp" alt="guns-n-roses" />
                <div class="tab-data">
                    <a href="/en/tabs/guns-n-roses" class="tab-band">Guns N&#039; roses</a>
                    <a href="/en/tabs/guns-n-roses/sweet-child-o-mine-2" class="tab-name">Sweet child o mine 2</a>
                </div>
            </div>
            <div class="tab search-tab"><div class="tab-data">
                <a href="/en/tabs/x" class="tab-band">Bad &amp; Co</a>
                <a href="/en/tabs/x/../../evil" class="tab-name">Evil</a>
            </div></div>
            <div class="tab search-tab"><div class="tab-data">
                <a href="/en/tabs/acdc" class="tab-band">Acdc</a>
                <a href="/en/tabs/acdc/back-in-black" class="tab-name">Back in black</a>
            </div></div>"#;
        let hits = parse_search(html);
        assert_eq!(
            hits,
            vec![
                Hit {
                    artist: "Guns N' roses".into(),
                    song: "Sweet child o mine 2".into(),
                    path: "/en/tabs/guns-n-roses/sweet-child-o-mine-2".into()
                },
                Hit { artist: "Acdc".into(), song: "Back in black".into(), path: "/en/tabs/acdc/back-in-black".into() },
            ]
        );
    }

    #[test]
    fn reads_a_tab_page() {
        let html = r#"<table> <tr> <td>Band</td><td><a href="/en/tabs/guns-n-roses">Guns N' roses</td> </tr>
            <tr> <td>Tab file type</td><td>gp5</td> </tr> <tr> <td>File size</td><td>~68.1 kb</td> </tr>
            <tr> <td>Times downloaded</td><td>2026</td> </tr> <tr> <td>Rating</td><td> <div class="review-rating-holder">
            <div class="review-rating"><div class="rating-bar" style="width: 100%"></div></div> <strong>5/5</strong> - <u>4 votes</u> </div> </td> </tr>"#;
        assert_eq!(
            parse_details(html),
            Details {
                file_type: "gp5".into(),
                size: "~68.1 kb".into(),
                downloads: "2026".into(),
                rating: "5/5 - 4 votes".into()
            }
        );
    }

    #[test]
    fn plain_queries() {
        assert_eq!(plain("Sweet Child O' Mine"), "sweet child o mine");
        assert_eq!(plain("  AC/DC  "), "ac dc");
        assert!(valid_path("/en/tabs/acdc/back-in-black-2"));
        assert!(!valid_path("/en/tabs/acdc/back?x"));
        assert!(!valid_path("https://evil/en/tabs/a/b"));
    }

    /// Against the live site: `cargo test -p prisjam-app tabsite -- --ignored`.
    #[test]
    #[ignore]
    fn live_search_and_download() {
        let hits = search("Guns N' Roses - Sweet Child O' Mine").unwrap();
        assert!(hits.len() >= 3, "{hits:?}");
        assert_eq!(plain(&hits[0].artist), "guns n roses");
        let d = details(&hits[0].path).unwrap();
        assert!(!d.file_type.is_empty(), "{d:?}");
        let (bytes, name) = download(&hits[0].path).unwrap();
        assert!(name.contains('.'), "{name}");
        if d.file_type.starts_with("gp") && d.file_type.len() == 3 {
            score::gp::read(&bytes).unwrap();
        }
    }
}
