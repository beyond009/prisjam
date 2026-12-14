//! Finding tabs on gprotab.net (Guitar Pro files shared by its users) and bringing one into a
//! song: searched and downloaded from inside the app, laid onto the recording (`score::align`),
//! and kept with its source so the app can always say where it came from.
//!
//! The site has no API: its search and tab pages are read as HTML, which is small and regular.

use crate::{err, tab_settings, tabs, AppState, CmdResult};
use anyhow::{ensure, Context, Result};
use std::time::Duration;

pub const SITE: &str = "gprotab.net";
const BASE: &str = "https://gprotab.net";

/// A tab in the search results.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub artist: String,
    pub song: String,
    /// The tab's page on the site, from its root: /en/tabs/<artist>/<song>.
    pub path: String,
}

/// An artist on the site, with the page listing their tabs.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    pub name: String,
    /// /en/tabs/<artist>
    pub path: String,
    /// The artist's picture on the site, a full address, when it has one (letter index pages
    /// carry them).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// The site's front page lists.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Home {
    pub popular: Vec<Hit>,
    pub recent: Vec<Hit>,
}

/// What a search found: tabs by song name, and artists by name.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub tabs: Vec<Hit>,
    pub artists: Vec<Artist>,
}

pub fn page_url(path: &str) -> String {
    format!("{BASE}{path}")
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

/// Where pages from the site are kept between runs (set once at start-up).
static CACHE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_cache_dir(dir: std::path::PathBuf) {
    let _ = CACHE.set(dir);
}

fn cache_file(url: &str) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    CACHE.get().map(|d| d.join(format!("{:016x}.html", h.finish())))
}

thread_local! {
    /// Set on the thread that fetches ahead (`warm`): there a stale page is fetched in place, so
    /// each request the network serves is paced, rather than sent off in the background.
    static IN_PLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A page of the site, from the cache when it is younger than `fresh`. An older copy is
/// returned at once and fetched again in the background (in place on the `warm` thread); with no copy, or none the network can
/// replace when asked to, the page is fetched (and an old copy is the fallback when that fails).
fn page(url: &str, limit: u64, fresh: Duration) -> Result<Vec<u8>> {
    let file = cache_file(url);
    let cached = file.as_ref().and_then(|f| {
        let age = std::fs::metadata(f).ok()?.modified().ok()?.elapsed().unwrap_or_default();
        Some((std::fs::read(f).ok()?, age))
    });
    let fetch = {
        let url = url.to_string();
        let file = file.clone();
        move || -> Result<Vec<u8>> {
            let (body, _) = get(&agent(), &url, limit)?;
            if let Some(f) = &file {
                if let Some(d) = f.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let tmp = f.with_extension("part");
                if std::fs::write(&tmp, &body).is_ok() {
                    let _ = std::fs::rename(&tmp, f);
                }
            }
            Ok(body)
        }
    };
    match cached {
        Some((body, age)) if age < fresh => Ok(body),
        Some((body, _)) if IN_PLACE.with(|c| c.get()) => fetch().or(Ok(body)),
        Some((body, _)) => {
            std::thread::spawn(move || {
                let _ = fetch();
            });
            Ok(body)
        }
        None => fetch(),
    }
}

const HOUR: Duration = Duration::from_secs(3600);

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
    parse_hits(html)
}

/// Every (artist, tab) pair of links on a page: search results, the front page lists.
fn parse_hits(html: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = html[at..].find("class=\"tab-band\"").map(|i| at + i) {
        let Some((_, artist, j)) = link(html, "tab-band", i) else { break };
        let Some((path, song, k)) = link(html, "tab-name", j) else { break };
        if valid_path(&path) {
            out.push(Hit { artist, song, path });
        }
        at = k;
    }
    out
}

fn parse_home(html: &str) -> Home {
    let pop = html.find("Most popular tabs");
    let rec = html.find("Most recent tabs");
    let part = |from: Option<usize>| -> Vec<Hit> {
        let Some(i) = from else { return Vec::new() };
        let rest = &html[i..];
        // up to the next heading
        let end = rest[1..].find("<h2").map(|e| e + 1).unwrap_or(rest.len());
        parse_hits(&rest[..end])
    };
    Home { popular: part(pop), recent: part(rec) }
}

/// The artists on a letter's index page.
fn parse_artists(html: &str) -> Vec<Artist> {
    let mut out: Vec<Artist> = Vec::new();
    let mut at = 0;
    while let Some(i) = html[at..].find("href=\"/en/tabs/").map(|i| at + i) {
        let h = i + 6;
        let Some(q) = html[h..].find('"') else { break };
        let path = &html[h..h + q];
        at = h + q;
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() != 4 || parts[3].is_empty() {
            continue;
        }
        let Some(gt) = html[at..].find('>') else { break };
        let text_start = at + gt + 1;
        let Some(lt) = html[text_start..].find('<') else { break };
        let name = unescape(&html[text_start..text_start + lt]);
        // the picture is in the same <li>, before the link: lazily loaded ones keep it in data-src
        let li = html[..i].rfind("<li").unwrap_or(i);
        let image = picture(&html[li..i]);
        if !name.is_empty() && !out.iter().any(|a| a.path == path) {
            out.push(Artist { name, path: path.to_string(), image });
        }
    }
    out
}

/// The band picture in an index entry's markup, as a full address.
fn picture(li: &str) -> Option<String> {
    let at = li
        .find("data-src=\"/uploads/bands/")
        .map(|i| i + 10)
        .or_else(|| li.find("src=\"/uploads/bands/").map(|i| i + 5))?;
    let end = li[at..].find('"')?;
    let path = &li[at..at + end];
    path.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c)).then(|| format!("{BASE}{path}"))
}

/// The tabs on an artist's page: `<li><a href="/en/tabs/<artist>/<song>">Song</a></li>`.
fn parse_artist_tabs(html: &str, artist: &str) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = html[at..].find("<li><a href=\"/en/tabs/").map(|i| at + i) {
        let h = i + 13;
        let Some(q) = html[h..].find('"') else { break };
        let path = unescape(&html[h..h + q]);
        let text_start = h + q + 2;
        let Some(lt) = html.get(text_start..).and_then(|r| r.find('<')) else { break };
        let song = unescape(&html[text_start..text_start + lt]);
        at = text_start + lt;
        if valid_path(&path) && !song.is_empty() {
            out.push(Hit { artist: artist.to_string(), song, path });
        }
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

fn search_once(q: &str) -> Result<Vec<Hit>> {
    let enc: String = q.split(' ').collect::<Vec<_>>().join("+");
    let body = page(&format!("{BASE}/en/search?type=song&q={enc}"), 4 << 20, 24 * HOUR)?;
    Ok(parse_search(&String::from_utf8_lossy(&body)))
}

/// Tabs for a song: `query` is a song name, or "artist - song" as files are often named. The site
/// matches song names only, so an artist given is used to put that artist's tabs first, and words
/// are dropped from the front of a query that finds nothing (a leading artist name).
pub fn search(query: &str) -> Result<Vec<Hit>> {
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
            let found = search_once(&words.join(" "))?;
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

pub fn home() -> Result<Home> {
    let body = page(&format!("{BASE}/en/"), 4 << 20, 3 * HOUR)?;
    Ok(parse_home(&String::from_utf8_lossy(&body)))
}

/// Letter index pages, kept for the session (they are large and change slowly).
static LETTERS: std::sync::Mutex<Option<std::collections::HashMap<String, Vec<Artist>>>> = std::sync::Mutex::new(None);

/// A page of the artist index: one letter, or 09.
fn letter_ok(letter: &str) -> bool {
    letter == "09" || (letter.len() == 1 && letter.chars().all(|c| c.is_ascii_alphabetic()))
}

/// Every artist on a letter's index page, in the site's (alphabetical) order. `letter`: a .. z,
/// or 09 for names starting with a digit.
pub fn letter(letter: &str) -> Result<Vec<Artist>> {
    ensure!(letter_ok(letter), "not a letter of {SITE}'s artist index");
    let letter = letter.to_ascii_lowercase();
    let cached = LETTERS.lock().unwrap().as_ref().and_then(|m| m.get(&letter).cloned());
    if let Some(a) = cached {
        return Ok(a);
    }
    let body = page(&format!("{BASE}/en/artists/{letter}"), 8 << 20, 7 * 24 * HOUR)?;
    let a = parse_artists(&String::from_utf8_lossy(&body));
    LETTERS.lock().unwrap().get_or_insert_with(Default::default).insert(letter, a.clone());
    Ok(a)
}

/// Artists whose name holds the query (or that the query starts with).
pub fn artists(query: &str) -> Result<Vec<Artist>> {
    let q = plain(query);
    let Some(first) = q.chars().next() else { return Ok(Vec::new()) };
    let index = if first.is_ascii_digit() {
        "09".to_string()
    } else if first.is_ascii_lowercase() {
        first.to_string()
    } else {
        return Ok(Vec::new());
    };
    let all = letter(&index)?;
    let words: Vec<&str> = q.split(' ').collect();
    let mut found: Vec<(usize, Artist)> = all
        .into_iter()
        .filter_map(|a| {
            let n = plain(&a.name);
            let nospace = n.replace(' ', "");
            if n == q || nospace == q.replace(' ', "") {
                Some((0, a))
            } else if n.starts_with(&q) || q.starts_with(&format!("{n} ")) {
                Some((1, a))
            } else if words.iter().all(|w| n.contains(w)) {
                Some((2, a))
            } else {
                None
            }
        })
        .collect();
    found.sort_by_key(|(rank, a)| (*rank, a.name.len()));
    Ok(found.into_iter().take(12).map(|(_, a)| a).collect())
}

pub fn artist_tabs(path: &str) -> Result<Vec<Hit>> {
    let parts: Vec<&str> = path.split('/').collect();
    ensure!(
        parts.len() == 4
            && parts[1] == "en"
            && parts[2] == "tabs"
            && parts[3].chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "not an artist on {SITE}"
    );
    let body = page(&format!("{BASE}{path}"), 8 << 20, 24 * HOUR)?;
    let html = String::from_utf8_lossy(&body);
    let name = html
        .find("<h1>")
        .and_then(|i| html[i + 4..].find("</h1>").map(|e| unescape(&html[i + 4..i + 4 + e])))
        .unwrap_or_else(|| parts[3].replace('-', " "));
    Ok(parse_artist_tabs(&html, &name))
}

/// Fetches ahead, once at launch, what the library shows first, so a click opens at once: the
/// front page, each of its tabs' pages, its artists' pages, then the whole artist index letter by
/// letter. One page at a time with a pause after each the network served (pages still fresh in
/// the cache cost nothing), and only what has gone stale since the last time: a few dozen
/// requests a day, a few hundred the first time.
pub fn warm() {
    std::thread::spawn(|| {
        // the app's own start comes first
        std::thread::sleep(Duration::from_secs(10));
        IN_PLACE.with(|c| c.set(true));
        // a page read from the disk takes a millisecond or two; one from the network, far longer
        let step = |f: &dyn Fn() -> bool| {
            let t = std::time::Instant::now();
            let ok = f();
            if t.elapsed() > Duration::from_millis(60) {
                std::thread::sleep(Duration::from_millis(1500));
            }
            ok
        };
        let Ok(front) = home() else { return };
        let hits: Vec<&Hit> = front.popular.iter().chain(&front.recent).collect();
        for h in &hits {
            step(&|| details(&h.path).is_ok());
        }
        let mut seen = std::collections::HashSet::new();
        for h in &hits {
            let Some(artist) = h.path.rsplit_once('/').map(|(a, _)| a.to_string()) else { continue };
            if seen.insert(artist.clone()) {
                step(&|| artist_tabs(&artist).is_ok());
            }
        }
        for l in std::iter::once("09".to_string()).chain(('a'..='z').map(String::from)) {
            if !step(&|| letter(&l).is_ok()) {
                // offline or refused: try again next launch
                return;
            }
        }
    });
}

pub fn details(path: &str) -> Result<Details> {
    ensure!(valid_path(path), "not a tab on {SITE}");
    let body = page(&format!("{BASE}{path}"), 4 << 20, 24 * HOUR)?;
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

/// Tabs by song name and artists by name, for the tab library's search.
#[tauri::command]
pub async fn tabsite_find(query: String) -> CmdResult<Found> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Found> {
        let tabs = search(&query).unwrap_or_default();
        let artists = artists(&query).unwrap_or_default();
        if tabs.is_empty() && artists.is_empty() {
            // tell a failed connection from nothing found
            search(&query)?;
        }
        Ok(Found { tabs, artists })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

#[tauri::command]
pub async fn tabsite_home() -> CmdResult<Home> {
    tauri::async_runtime::spawn_blocking(home).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn tabsite_letter(letter: String) -> CmdResult<Vec<Artist>> {
    tauri::async_runtime::spawn_blocking(move || self::letter(&letter)).await.map_err(|e| e.to_string())?.map_err(err)
}

#[tauri::command]
pub async fn tabsite_artist(path: String) -> CmdResult<Vec<Hit>> {
    tauri::async_runtime::spawn_blocking(move || artist_tabs(&path)).await.map_err(|e| e.to_string())?.map_err(err)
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

/// Downloads the tab (into the user's tabs) and makes it the song's score, laid onto its
/// recording; the old score can be had back with undo, or by starting over.
#[tauri::command]
pub async fn tabsite_import(app: tauri::AppHandle, id: String, hit: Hit) -> CmdResult<Imported> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || -> Result<Imported> {
        let state = app.state::<AppState>();
        let scores = app.state::<tabs::ScoreState>();
        let lib = app.state::<crate::tablib::TabLib>();
        let tab = crate::tablib::download(&lib, &hit)?;
        let score = lib.score(&tab.id)?;
        ensure!(!score.tracks.is_empty(), "this tab has no guitar or bass parts");
        bring_in(&state, &scores, &id, score)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(err)
}

/// Lays a score onto a song and makes it the song's score.
pub fn bring_in(state: &AppState, scores: &tabs::ScoreState, id: &str, score: score::Score) -> Result<Imported> {
    let (laid, fit) = lay_onto(state, id, score)?;
    let tracks = laid.tracks.len();
    let view = tabs::replace(state, scores, id, laid)?;
    Ok(Imported { view, tracks, matched: fit.0, cost: fit.1 })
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
            // drum keys aren't pitches: they would only confuse the alignment
            if inst == score::Instrument::Drums {
                return None;
            }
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
    fn reads_the_front_page_and_artists() {
        let home = r#"<h2>Most recent tabs</h2>
            <div class="tab"><div class="tab-data"><a href="/en/tabs/silphixia" class="tab-band">Silphixia</a>
            <a href="/en/tabs/silphixia/noedels" class="tab-name">Noedels</a></div></div>
            </td><td><h2>Most popular tabs</h2>
            <div class="tab"><div class="tab-data"><a href="/en/tabs/beatles" class="tab-band">Beatles</a>
            <a href="/en/tabs/beatles/let-it-be" class="tab-name">Let it be</a></div></div>
            <h2>Quick guide</h2><a href="/en/tabs/x" class="tab-band">X</a><a href="/en/tabs/x/y" class="tab-name">Y</a>"#;
        let h = parse_home(home);
        assert_eq!(h.recent.iter().map(|x| x.song.as_str()).collect::<Vec<_>>(), ["Noedels"]);
        assert_eq!(h.popular.iter().map(|x| x.song.as_str()).collect::<Vec<_>>(), ["Let it be"]);

        let letter = r#"<a href="/en/artists/m">m</a><ul class="artists">
            <li><img src="/uploads/bands/m83.webp"  alt="m83" /><a href="/en/tabs/m83">M83</a></li>
            <li><img src="/img/no-image.svg"  alt="metallerium" /><a href="/en/tabs/metallerium">Metallerium</a></li>
            <li><img src="/img/no-image.svg" class="lazyload" data-src="/uploads/bands/metallica.webp" alt="metallica" /><a href="/en/tabs/metallica">Metallica</a></li>
            <li><a href="/en/tabs/metallica/one">One</a></li></ul>"#;
        let image = |s: &str| Some(format!("{BASE}/uploads/bands/{s}.webp"));
        assert_eq!(
            parse_artists(letter),
            vec![
                Artist { name: "M83".into(), path: "/en/tabs/m83".into(), image: image("m83") },
                Artist { name: "Metallerium".into(), path: "/en/tabs/metallerium".into(), image: None },
                Artist { name: "Metallica".into(), path: "/en/tabs/metallica".into(), image: image("metallica") },
            ]
        );
        assert!(letter_ok("09") && letter_ok("M") && !letter_ok("mm") && !letter_ok("../"));

        let page = r#"<h1>Acdc</h1><ul class="tabs"> <li><a href="/en/tabs/acdc/back-in-black">Back in black</a></li><li><a href="/en/tabs/acdc/tnt-2">T.n.t. 2</a></li></ul>"#;
        let tabs = parse_artist_tabs(page, "Acdc");
        assert_eq!(tabs.len(), 2);
        assert_eq!((tabs[1].song.as_str(), tabs[1].path.as_str()), ("T.n.t. 2", "/en/tabs/acdc/tnt-2"));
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
        if d.file_type.starts_with("gp") {
            score::read(&bytes).unwrap();
        }
    }

    #[test]
    #[ignore]
    fn live_home_and_artists() {
        let h = home().unwrap();
        assert!(h.popular.len() >= 10 && h.recent.len() >= 10, "{h:?}");
        let a = artists("metallica").unwrap();
        assert_eq!(a[0].name.to_lowercase(), "metallica", "{a:?}");
        let tabs = artist_tabs(&a[0].path).unwrap();
        assert!(tabs.len() > 50, "{}", tabs.len());
        let m = letter("m").unwrap();
        assert!(m.len() > 300 && m.iter().filter(|a| a.image.is_some()).count() > 100, "{}", m.len());
        println!(
            "{} popular, {} recent, {} metallica tabs, first {:?}",
            h.popular.len(),
            h.recent.len(),
            tabs.len(),
            tabs[0]
        );
    }
}
