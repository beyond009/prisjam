//! TONE3000 (tone3000.com): the person picks an amp capture or a cabinet on TONE3000's own
//! pages, and it comes into their tones (`tones`).
//!
//! OAuth 2.0 with PKCE, as TONE3000 asks of an app: the browser opens TONE3000's select page
//! (`prompt=select_tone`); when a tone is picked, TONE3000 sends the browser back to a port on
//! this machine (`127.0.0.1`, which needs no registering) with a code, traded here for a token.
//! The token is kept in the tones folder and renewed when it runs out; nothing else is.
//!
//! A tone holds one or more models (channels, settings). All are listed, so the person can
//! choose among them; each is downloaded when first chosen, never ahead (TONE3000's terms: only
//! on the person's request, no caching of the catalog).
//!
//! The app's key is a publishable `t3k_pub_…` key: TONE3000 makes it safe to ship (it only names
//! the app; every request is made with the signed-in person's own token). Prisjam's is built in;
//! `PRISJAM_TONE3000_KEY` at build time, or a key typed in the picker, replaces it. The secret
//! `t3k_cs_` key is for servers and never goes in the app.

use crate::tones::{Kind, Origin, Tone};
use crate::{err, CmdResult};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::Manager;

const SITE: &str = "https://www.tone3000.com";
const API: &str = "https://www.tone3000.com/api/v1";
/// Prisjam's publishable key (see the top).
const APP_KEY: &str = "t3k_pub_KFAKSrhVMccKe4z4VuhpPFjRUIc7Soee";
/// How long the browser page may stay open before the pick is given up.
const WAIT: Duration = Duration::from_secs(15 * 60);

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    /// A key typed in Settings (else the build's).
    key: Option<String>,
    access: Option<String>,
    refresh: Option<String>,
    /// Seconds since 1970.
    expires: u64,
}

#[derive(Default)]
pub struct Tone3000 {
    lock: Mutex<()>,
    picking: AtomicBool,
    cancel: AtomicBool,
}

fn file(app: &tauri::AppHandle) -> Result<PathBuf> {
    Ok(app.state::<crate::sounds::Sounds>().tones.dir().join("tone3000.json"))
}

fn load(app: &tauri::AppHandle) -> Saved {
    file(app).ok().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn store(app: &tauri::AppHandle, s: &Saved) -> Result<()> {
    let p = file(app)?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

fn key(saved: &Saved) -> Option<String> {
    saved
        .key
        .clone()
        .or_else(|| Some(option_env!("PRISJAM_TONE3000_KEY").unwrap_or(APP_KEY).to_string()))
        .filter(|k| !k.trim().is_empty())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in bytes.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..=c.len() {
            s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    s
}

fn random(n: usize) -> Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(b)
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct OAuthError {
    error: Option<String>,
    error_description: Option<String>,
}

fn token_request(form: &[(&str, &str)]) -> Result<Token> {
    let resp = crate::models::agent()
        .post(&format!("{API}/oauth/token"))
        .config()
        .http_status_as_error(false)
        .build()
        .send_form(form.iter().copied())?;
    let status = resp.status().as_u16();
    let body = resp.into_body().read_to_string()?;
    if status != 200 {
        let e: Option<OAuthError> = serde_json::from_str(&body).ok();
        let why = e.and_then(|e| e.error_description.or(e.error)).unwrap_or_else(|| format!("HTTP {status}"));
        bail!("TONE3000 sign-in failed: {why}");
    }
    Ok(serde_json::from_str(&body)?)
}

fn keep(app: &tauri::AppHandle, mut saved: Saved, t: Token) -> Result<Saved> {
    saved.access = Some(t.access_token);
    if t.refresh_token.is_some() {
        saved.refresh = t.refresh_token;
    }
    saved.expires = now() + t.expires_in.unwrap_or(3600);
    store(app, &saved)?;
    Ok(saved)
}

/// The access token, renewed if it runs out within a minute.
fn access(app: &tauri::AppHandle, t3k: &Tone3000, force: bool) -> Result<String> {
    let _g = t3k.lock.lock().unwrap();
    let saved = load(app);
    let Some(token) = saved.access.clone() else { bail!("sign in to TONE3000 first") };
    if !force && saved.expires > now() + 60 {
        return Ok(token);
    }
    let (Some(refresh), Some(k)) = (saved.refresh.clone(), key(&saved)) else { bail!("sign in to TONE3000 again") };
    match token_request(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &k)]) {
        Ok(t) => Ok(keep(app, saved, t)?.access.unwrap_or_default()),
        Err(e) => {
            // a dead refresh token: start again from the sign-in
            let cleared = Saved { access: None, refresh: None, expires: 0, ..saved };
            let _ = store(app, &cleared);
            Err(e.context("sign in to TONE3000 again"))
        }
    }
}

/// A GET to the API with the person's token; renewed once if refused.
fn get(app: &tauri::AppHandle, t3k: &Tone3000, url: &str) -> Result<Vec<u8>> {
    for force in [false, true] {
        let token = access(app, t3k, force)?;
        let resp = crate::models::agent()
            .get(url)
            .header("Authorization", &format!("Bearer {token}"))
            .config()
            .http_status_as_error(false)
            .build()
            .call()?;
        let status = resp.status().as_u16();
        if status == 401 && !force {
            continue;
        }
        let mut body = Vec::new();
        resp.into_body().into_reader().take(64 << 20).read_to_end(&mut body)?;
        match status {
            200 => return Ok(body),
            403 => bail!("TONE3000 won't give this tone (it may be private)"),
            404 => bail!("this tone is no longer on TONE3000"),
            429 => bail!("TONE3000 is busy: try again in a minute"),
            s => bail!("TONE3000 answered HTTP {s}"),
        }
    }
    bail!("sign in to TONE3000 again")
}

#[derive(Deserialize)]
struct User {
    username: String,
    display_name: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
struct ToneInfo {
    id: u64,
    title: String,
    user: Option<User>,
    license: Option<String>,
    url: Option<String>,
    format: Option<String>,
    platform: Option<String>,
    gear: Option<String>,
    #[serde(default)]
    images: serde_json::Value,
}

#[derive(Deserialize)]
struct ModelInfo {
    id: u64,
    name: String,
    model_url: String,
    size: Option<String>,
}

#[derive(Deserialize)]
struct Page<T> {
    data: Vec<T>,
}

fn first_image(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Array(a) => a.iter().find_map(first_image),
        serde_json::Value::Object(o) => o.get("url").and_then(first_image),
        _ => None,
    }
}

/// The tone's models as tones of ours (listed, not downloaded). A capture offered in several
/// sizes is listed once, at the largest size TONE3000 has: the models play offline, so the
/// smaller, cheaper ones are of no use here.
fn listed(info: &ToneInfo, models: Vec<ModelInfo>) -> Vec<Tone> {
    let kind = match info.format.as_deref().or(info.platform.as_deref()) {
        Some("ir") => Kind::Ir,
        _ => Kind::Amp,
    };
    let rank = |s: &Option<String>| match s.as_deref() {
        Some("standard") | None => 0,
        Some("custom") => 1,
        Some("lite") => 2,
        Some("feather") => 3,
        _ => 4,
    };
    let mut models = models;
    models.sort_by_key(|m| rank(&m.size));
    let mut seen = std::collections::HashSet::new();
    let creator = info.user.as_ref().map(|u| u.display_name.clone().unwrap_or_else(|| u.username.clone()));
    let t = now();
    models
        .into_iter()
        .filter(|m| seen.insert(m.name.trim().to_lowercase()))
        .enumerate()
        .map(|(i, m)| Tone {
            id: format!("t3k/{}", m.id),
            kind,
            name: m.name.trim().trim_end_matches(".nam").trim_end_matches(".wav").to_string(),
            file: None,
            gear: info.gear.clone(),
            includes_cab: match (kind, info.gear.as_deref()) {
                (Kind::Ir, _) | (_, Some("amp-cab" | "full-rig")) => Some(true),
                (_, Some("amp" | "pedal" | "outboard")) => Some(false),
                _ => None,
            },
            from: Some(Origin {
                tone_id: info.id,
                model_id: m.id,
                title: info.title.clone(),
                creator: creator.clone().unwrap_or_default(),
                creator_url: info.user.as_ref().and_then(|u| u.url.clone()),
                license: info.license.clone(),
                url: info.url.clone().or_else(|| Some(format!("{SITE}/tones/{}", info.id))),
                model_url: m.model_url,
                size: m.size,
                image: first_image(&info.images),
            }),
            // keep TONE3000's order within the tone
            added: t.saturating_sub(i as u64),
            builtin: false,
        })
        .collect()
}

/// Asks TONE3000 about the request before the browser opens it: a key TONE3000 doesn't know is
/// said here, rather than as an error page in the browser while Prisjam waits.
fn check_key(url: &str) -> Result<()> {
    let resp = crate::models::agent().get(url).config().max_redirects(0).http_status_as_error(false).build().call();
    let Ok(resp) = resp else { return Ok(()) }; // offline here: the browser will say so
    if resp.status().as_u16() != 400 {
        return Ok(());
    }
    let body = resp.into_body().read_to_string().unwrap_or_default();
    let e: Option<OAuthError> = serde_json::from_str(&body).ok();
    match e.and_then(|e| e.error) {
        Some(c) if c == "invalid_client" => {
            bail!("TONE3000 doesn't know this app key: change it below")
        }
        Some(c) => bail!("TONE3000 refused the request: {c}"),
        None => Ok(()),
    }
}

pub(crate) fn open_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).status();
    r.context("opening the browser")?;
    Ok(())
}

const PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>Prisjam</title>
<body style="font:16px -apple-system,system-ui,sans-serif;background:#f3f1ee;color:#2d2a26;display:grid;place-items:center;height:90vh">
<div style="text-align:center"><p style="font-size:20px">BODY</p><p style="color:#77706a">You can close this tab. / 可以关闭这个标签页了。</p></div>"#;

/// What came back to the loopback port.
struct Callback {
    code: Option<String>,
    state: Option<String>,
    tone_id: Option<u64>,
    error: Option<String>,
}

/// Waits for TONE3000 to send the browser back, answering it with a page.
fn wait_callback(listener: &TcpListener, cancel: &AtomicBool) -> Result<Option<Callback>> {
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) || start.elapsed() > WAIT {
            return Ok(None);
        }
        let (mut s, _) = match listener.accept() {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(150));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        s.set_nonblocking(false)?;
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut buf = [0u8; 8192];
        let n = s.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let target = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("");
        let Some(query) = target.strip_prefix("/callback") else {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            continue;
        };
        let q: Vec<(String, String)> =
            url::form_urlencoded::parse(query.trim_start_matches('?').as_bytes()).into_owned().collect();
        let find = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let cb = Callback {
            code: find("code"),
            state: find("state"),
            tone_id: find("tone_id").and_then(|v| v.parse().ok()),
            error: find("error").filter(|_| find("canceled").is_none()),
        };
        let said = match (&cb.tone_id, &cb.error) {
            (Some(_), _) => "Got it: the tone is on its way to Prisjam. / 收到，音色正在传给 Prisjam。",
            (None, Some(_)) => "TONE3000 didn't give a tone. / TONE3000 没有返回音色。",
            (None, None) => "Nothing picked. / 没有选择音色。",
        };
        let page = PAGE.replace("BODY", said);
        let _ = write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        return Ok(Some(cb));
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The app has a key to sign in with.
    has_key: bool,
    /// The key was typed in Settings (rather than built in).
    own_key: bool,
    signed_in: bool,
    picking: bool,
}

#[tauri::command]
pub fn tone3000_status(app: tauri::AppHandle, t3k: tauri::State<'_, Tone3000>) -> Status {
    let s = load(&app);
    Status {
        has_key: key(&s).is_some(),
        own_key: s.key.is_some(),
        signed_in: s.refresh.is_some() || s.access.is_some(),
        picking: t3k.picking.load(Ordering::Relaxed),
    }
}

/// Sets the app's publishable key (`t3k_pub_…`), or clears it with an empty one.
#[tauri::command]
pub fn tone3000_set_key(app: tauri::AppHandle, key: String) -> CmdResult<()> {
    let key = key.trim().to_string();
    if !key.is_empty() && !key.starts_with("t3k_pub_") {
        return Err("a TONE3000 publishable key starts with t3k_pub_ (never use the secret t3k_cs_ key)".into());
    }
    let mut s = load(&app);
    if s.key.as_deref() != Some(key.as_str()) {
        // a token belongs to the key that got it
        s = Saved::default();
    }
    s.key = (!key.is_empty()).then_some(key);
    store(&app, &s).map_err(err)
}

#[tauri::command]
pub fn tone3000_sign_out(app: tauri::AppHandle) -> CmdResult<()> {
    let s = load(&app);
    let kept = Saved { key: s.key, ..Saved::default() };
    store(&app, &kept).map_err(err)
}

/// Opens a TONE3000 page (a tone, its creator, the settings) in the browser.
#[tauri::command]
pub fn tone3000_open(url: String) -> CmdResult<()> {
    let ok = url.strip_prefix(SITE).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        && !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\');
    if !ok {
        return Err("not a TONE3000 page".into());
    }
    open_browser(&url).map_err(err)
}

#[tauri::command]
pub fn tone3000_cancel(t3k: tauri::State<'_, Tone3000>) {
    t3k.cancel.store(true, Ordering::Relaxed);
}

/// Opens TONE3000's select page in the browser and waits for the person to pick a tone: `cab`
/// for cabinets (impulse responses), else amps, pedals and whole rigs. The tone's models come
/// into the tones, the first of them downloaded; none if the person gave up.
#[tauri::command]
pub async fn tone3000_pick(app: tauri::AppHandle, cab: bool, locale: Option<String>) -> CmdResult<Vec<Tone>> {
    let t3k = app.state::<Tone3000>();
    if t3k.picking.swap(true, Ordering::SeqCst) {
        return Err("TONE3000 is already open in the browser".into());
    }
    t3k.cancel.store(false, Ordering::SeqCst);
    let a = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || pick(&a, cab, locale.as_deref()))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(err));
    app.state::<Tone3000>().picking.store(false, Ordering::SeqCst);
    r
}

fn pick(app: &tauri::AppHandle, cab: bool, locale: Option<&str>) -> Result<Vec<Tone>> {
    let t3k = app.state::<Tone3000>();
    let saved = load(app);
    let Some(client) = key(&saved) else { bail!("TONE3000 needs an app key first") };
    let listener = TcpListener::bind("127.0.0.1:0").context("opening a port for TONE3000 to answer on")?;
    let redirect = format!("http://127.0.0.1:{}/callback", listener.local_addr()?.port());
    let verifier = b64url(&random(48)?);
    let challenge = {
        use sha2::{Digest, Sha256};
        b64url(&Sha256::digest(verifier.as_bytes()))
    };
    let state = b64url(&random(18)?);
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("client_id", &client)
        .append_pair("redirect_uri", &redirect)
        .append_pair("response_type", "code")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state)
        .append_pair("prompt", "select_tone");
    if cab {
        q.append_pair("gears", "cab").append_pair("format", "ir");
    } else {
        q.append_pair("gears", "amp_amp-cab_pedal").append_pair("format", "nam");
    }
    if locale.is_some_and(|l| l.starts_with("zh")) {
        q.append_pair("locale", "zh-CN");
    }
    let url = format!("{API}/oauth/authorize?{}", q.finish());
    check_key(&url)?;
    open_browser(&url)?;

    let Some(cb) = wait_callback(&listener, &t3k.cancel)? else { return Ok(vec![]) };
    if cb.state.as_deref() != Some(state.as_str()) {
        bail!("TONE3000's answer didn't match the request: try again");
    }
    if let Some(e) = cb.error {
        bail!("TONE3000: {e}");
    }
    // a code can come even when the person closed the picker (they signed in): keep the sign-in
    if let Some(code) = cb.code {
        let t = token_request(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", &redirect),
            ("client_id", &client),
        ])?;
        let _g = t3k.lock.lock().unwrap();
        keep(app, load(app), t)?;
    }
    let Some(tone_id) = cb.tone_id else { return Ok(vec![]) };
    let info: ToneInfo = serde_json::from_slice(&get(app, &t3k, &format!("{API}/tones/{tone_id}"))?)
        .context("reading the tone from TONE3000")?;
    let models: Page<ModelInfo> =
        serde_json::from_slice(&get(app, &t3k, &format!("{API}/models?tone_id={tone_id}&page_size=100"))?)
            .context("reading the tone's models from TONE3000")?;
    let tones = listed(&info, models.data);
    if tones.is_empty() {
        bail!("this tone has nothing Prisjam can play");
    }
    let sounds = app.state::<crate::sounds::Sounds>();
    // keep a model already downloaded
    for t in &tones {
        let kept = sounds.tones.get(&t.id).and_then(|old| old.file);
        sounds.tones.put(Tone { file: kept, ..t.clone() })?;
    }
    let first = fetch(app, &tones[0].id)?;
    let mut out: Vec<Tone> = tones.iter().map(|t| sounds.tones.get(&t.id).unwrap_or_else(|| t.clone())).collect();
    out[0] = first;
    Ok(out)
}

/// Downloads a listed TONE3000 model, if it isn't yet.
fn fetch(app: &tauri::AppHandle, id: &str) -> Result<Tone> {
    let sounds = app.state::<crate::sounds::Sounds>();
    let t = sounds.tones.get(id).context("tone not listed")?;
    if t.file.is_some() {
        return Ok(t);
    }
    let from = t.from.as_ref().context("this tone has no source to download from")?;
    let bytes = get(app, &app.state::<Tone3000>(), &from.model_url)?;
    sounds.tones.store(id, &bytes)
}

/// Downloads a tone's file when the person first chooses it.
#[tauri::command]
pub async fn tones_fetch(app: tauri::AppHandle, id: String) -> CmdResult<Tone> {
    tauri::async_runtime::spawn_blocking(move || fetch(&app, &id)).await.map_err(|e| e.to_string())?.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_without_padding() {
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
        // RFC 7636's example: the verifier's SHA-256 as the challenge
        use sha2::{Digest, Sha256};
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(b64url(&Sha256::digest(v.as_bytes())), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn a_tones_models_are_listed_once_at_the_largest_size() {
        let info: ToneInfo = serde_json::from_value(serde_json::json!({
            "id": 42, "title": "Plexi 1968", "license": "cc-by",
            "user": {"username": "amps4u", "display_name": null, "url": "https://www.tone3000.com/amps4u"},
            "format": "nam", "gear": "amp", "images": ["https://img/1.jpg"]
        }))
        .unwrap();
        let models: Vec<ModelInfo> = serde_json::from_value(serde_json::json!([
            {"id": 1, "name": "Crunch.nam", "model_url": "u1", "size": "lite"},
            {"id": 2, "name": "Crunch.nam", "model_url": "u2", "size": "standard"},
            {"id": 3, "name": "Lead", "model_url": "u3", "size": "standard"},
        ]))
        .unwrap();
        let t = listed(&info, models);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].id, "t3k/2");
        assert_eq!(t[0].name, "Crunch");
        assert_eq!(t[0].includes_cab, Some(false));
        let o = t[0].from.as_ref().unwrap();
        assert_eq!(o.creator, "amps4u");
        assert_eq!(o.image.as_deref(), Some("https://img/1.jpg"));
        assert_eq!(o.url.as_deref(), Some("https://www.tone3000.com/tones/42"));
        assert!(t[0].added > t[1].added);
    }
}
