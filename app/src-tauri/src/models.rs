//! The models the app can use: which are installed, where they come from, under what licence,
//! and downloading, importing and removing them. The list is `models.json` next to Cargo.toml,
//! filled in by tools/release/models_manifest.py.
//!
//! A model is shared for download only when its licence allows it (`shareable`). For some others
//! (`upstream`) we share only the ONNX graph, which is ours, and the app fetches the weights from
//! the author's own page: it checks the author's checkpoint against a pinned SHA-256, reads its
//! tensors without unpickling (infer::torch_ckpt) and writes them where the graph expects them.
//! Any model can also be added from a file the user converted themselves (tools/model-lab/export_*.py).

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    /// Where shareable files are served: `{base_url}/{file name}`. $PRISJAM_MODEL_URL overrides
    /// it (a mirror, or a local server while testing).
    base_url: String,
    pub models: Vec<Entry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub title: String,
    /// What it is used for, in a sentence a musician understands.
    pub purpose: String,
    pub author: String,
    pub source: String,
    pub license: String,
    pub license_url: Option<String>,
    /// The licence allows us to redistribute it.
    pub shareable: bool,
    /// The app can't split songs without it.
    pub required: bool,
    pub files: Vec<FileEntry>,
    /// The author's checkpoint the weights are built from, when we may not share them.
    #[serde(default)]
    pub upstream: Option<Upstream>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    /// Built here from `upstream` rather than downloaded.
    #[serde(default)]
    pub built: bool,
    /// Fetched from this address (at a fixed revision) instead of the models' base address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Upstream {
    /// At a fixed revision, so the checksum holds.
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
    #[serde(flatten)]
    pub entry: Entry,
    pub installed: bool,
    pub can_download: bool,
    /// What a download fetches, in bytes.
    pub size: u64,
}

pub fn manifest() -> &'static Manifest {
    static M: OnceLock<Manifest> = OnceLock::new();
    M.get_or_init(|| serde_json::from_str(include_str!("../models.json")).expect("models.json is valid"))
}

fn entry(id: &str) -> Result<&'static Entry> {
    manifest().models.iter().find(|m| m.id == id).with_context(|| format!("unknown model {id}"))
}

fn base_url() -> Option<String> {
    let b = std::env::var("PRISJAM_MODEL_URL").ok().unwrap_or_else(|| manifest().base_url.clone());
    let b = b.trim_end_matches('/').to_string();
    (!b.is_empty()).then_some(b)
}

/// Where to download models from, chosen in Settings → Models. Whatever the source, every file is
/// checked against the SHA-256 in models.json, so a mirror can't slip in anything else.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    /// Hugging Face, then hf-mirror.com if that fails (huggingface.co is blocked in mainland China).
    #[default]
    Auto,
    HuggingFace,
    /// hf-mirror.com only.
    Mirror,
    /// The user's own server: files are fetched as `{url}/{file name}`.
    Custom {
        url: String,
    },
}

fn mirror_of(b: &str) -> String {
    b.replacen("https://huggingface.co/", "https://hf-mirror.com/", 1)
}

/// Addresses to try in turn.
fn bases(source: &Source) -> Result<Vec<String>> {
    if let Source::Custom { url } = source {
        let url = url.trim().trim_end_matches('/');
        ensure!(!url.is_empty(), "enter your download address in Settings \u{2192} Models");
        ensure!(
            url.starts_with("https://") || url.starts_with("http://"),
            "the download address must start with https:// or http://"
        );
        return Ok(vec![url.to_string()]);
    }
    let b = base_url().context("no download address is set for models")?;
    Ok(match source {
        Source::HuggingFace => vec![b],
        Source::Mirror => vec![mirror_of(&b)],
        _ => {
            let m = mirror_of(&b);
            if m == b {
                vec![b]
            } else {
                vec![b, m]
            }
        }
    })
}

/// Installed: every file is there. Sizes are not checked: a model converted by the user may differ
/// by a few bytes from ours and still be fine. A built weights file is not needed when the model
/// was imported whole (its .json then says nothing about separate weights).
pub fn installed(dir: &Path, id: &str) -> bool {
    let Ok(e) = entry(id) else { return false };
    let whole = || {
        std::fs::read(dir.join(format!("{id}.json")))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .is_some_and(|m| m.get("weights").is_none())
    };
    e.files.iter().filter(|f| !f.built).all(|f| dir.join(&f.name).is_file())
        && (e.files.iter().filter(|f| f.built).all(|f| dir.join(&f.name).is_file()) || whole())
}

fn downloadable(e: &Entry) -> bool {
    e.shareable || e.upstream.as_ref().is_some_and(|u| !u.sha256.is_empty())
}

pub fn status(dir: &Path) -> Vec<ModelStatus> {
    let base = base_url().is_some();
    manifest()
        .models
        .iter()
        .map(|e| ModelStatus {
            installed: installed(dir, &e.id),
            can_download: base && downloadable(e) && e.files.iter().all(|f| !f.sha256.is_empty()),
            // what is downloaded: built files come from the (smaller) upstream checkpoint
            size: e.files.iter().filter(|f| !f.built).map(|f| f.size).sum::<u64>()
                + e.upstream.as_ref().map_or(0, |u| u.size),
            entry: e.clone(),
        })
        .collect()
}

/// Downloads every file of a model, checking each against its SHA-256 before it takes its place.
/// For a model with `upstream` weights, also fetches the author's checkpoint, checks it, builds the
/// weights file from it, checks that too, and deletes the checkpoint. `progress(done, total)` in bytes.
pub fn download(
    dir: &Path,
    id: &str,
    source: &Source,
    mut progress: impl FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<()> {
    let e = entry(id)?;
    ensure!(
        downloadable(e),
        "{} can't be downloaded: its licence doesn't allow sharing it. Add it from a file instead.",
        e.title
    );
    let bases = bases(source)?;
    std::fs::create_dir_all(dir)?;
    let agent = agent();
    let fetched = e.files.iter().filter(|f| !f.built);
    let total: u64 = fetched.clone().map(|f| f.size).sum::<u64>() + e.upstream.as_ref().map_or(0, |u| u.size);
    let mut done = 0u64;
    progress(0, total);
    for f in fetched {
        let dest = dir.join(&f.name);
        if !(dest.is_file() && sha256_file(&dest)? == f.sha256) {
            let urls: Vec<String> = match &f.url {
                Some(u) => match source {
                    Source::Mirror => vec![mirror_of(u)],
                    Source::HuggingFace => vec![u.clone()],
                    _ if mirror_of(u) != *u => vec![u.clone(), mirror_of(u)],
                    _ => vec![u.clone()],
                },
                None => bases.iter().map(|b| format!("{b}/{}", f.name)).collect(),
            };
            fetch(&agent, &urls, &f.name, f.size, &f.sha256, &dest, |got| progress(done + got, total), cancel)?;
        }
        done += f.size;
        progress(done, total);
    }
    let built: Vec<&FileEntry> = e.files.iter().filter(|f| f.built).collect();
    let Some(up) = &e.upstream else { return Ok(()) };
    if built.iter().all(|f| dir.join(&f.name).is_file() && sha256_file(&dir.join(&f.name)).is_ok_and(|h| h == f.sha256))
    {
        progress(total, total);
        return Ok(());
    }
    // the author's file: from Hugging Face, or its mirror, as the download source says
    let urls = match source {
        Source::Mirror => vec![mirror_of(&up.url)],
        Source::HuggingFace => vec![up.url.clone()],
        _ if mirror_of(&up.url) != up.url => vec![up.url.clone(), mirror_of(&up.url)],
        _ => vec![up.url.clone()],
    };
    let ckpt = dir.join(format!("{id}.upstream.ckpt"));
    let name = up.url.rsplit('/').next().unwrap_or("checkpoint");
    fetch(&agent, &urls, name, up.size, &up.sha256, &ckpt, |got| progress(done + got, total), cancel)?;
    let res = (|| -> Result<()> {
        #[derive(Deserialize)]
        struct Meta {
            weights: infer::torch_ckpt::WeightsSource,
        }
        let meta: Meta = serde_json::from_slice(&std::fs::read(dir.join(format!("{id}.json")))?)
            .with_context(|| format!("{id}.json does not say how to build the weights"))?;
        for f in &built {
            ensure!(meta.weights.file == f.name, "{id}.json builds {}, not {}", meta.weights.file, f.name);
            let part = dir.join(format!("{}.part", f.name));
            let r = infer::torch_ckpt::build_weights(&ckpt, &meta.weights, &part)
                .and_then(|()| sha256_file(&part))
                .and_then(|h| {
                    ensure!(h == f.sha256, "the weights built from {name} are not the expected ones");
                    Ok(())
                });
            if let Err(err) = r {
                let _ = std::fs::remove_file(&part);
                return Err(err);
            }
            std::fs::rename(&part, dir.join(&f.name))?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&ckpt);
    res?;
    progress(total, total);
    Ok(())
}

/// The HTTP client for downloads: the system's proxy and certificates, redirects followed
/// (Hugging Face sends files from its CDN).
pub fn agent() -> ureq::Agent {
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
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            // no limit on the whole body (a model takes minutes); `fetch_one` watches for stalls
            .timeout_recv_body(None)
            .build(),
    )
}

/// The address of a file on Hugging Face as tried for this source: Hugging Face, the mirror, or
/// both in turn (`Custom` is for models only and goes to Hugging Face, then the mirror).
pub fn hf_urls(url: &str, source: &Source) -> Vec<String> {
    match source {
        Source::Mirror => vec![mirror_of(url)],
        Source::HuggingFace => vec![url.to_string()],
        _ => vec![url.to_string(), mirror_of(url)],
    }
}

/// A download with no bytes for this long has stalled.
const STALL: Duration = Duration::from_secs(60);

/// Fetches `urls` in turn until one gives the whole file, into `dest` through a `.part` file,
/// checking the size and SHA-256. An address that doesn't answer, breaks off or stalls half way
/// gives way to the next. `progress(bytes so far)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch(
    agent: &ureq::Agent,
    urls: &[String],
    name: &str,
    size: u64,
    sha256: &str,
    dest: &Path,
    mut progress: impl FnMut(u64),
    cancel: &AtomicBool,
) -> Result<()> {
    let mut tried = Vec::new();
    for url in urls {
        match fetch_one(agent, url, name, size, sha256, dest, &mut progress, cancel) {
            Ok(()) => return Ok(()),
            Err(e) if cancel.load(Ordering::Relaxed) => return Err(e),
            Err(e) => tried.push(format!("{url}: {e:#}")),
        }
    }
    bail!("could not download {name}: {}. Try another download source in Settings \u{2192} Models", tried.join("; "))
}

#[allow(clippy::too_many_arguments)]
fn fetch_one(
    agent: &ureq::Agent,
    url: &str,
    name: &str,
    size: u64,
    sha256: &str,
    dest: &Path,
    progress: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    let resp = agent.get(url).call()?;
    let mut body = resp.into_body().into_with_config().limit(u64::MAX).reader();
    // The body is read on its own thread: a read on a connection gone quiet can block for as
    // long as the system keeps the connection, and here that must neither hold up a cancel nor
    // go unnoticed. Left behind after a stall or a cancel, the thread ends when its read does.
    let (tx, rx) = std::sync::mpsc::sync_channel::<std::io::Result<Vec<u8>>>(16);
    std::thread::spawn(move || loop {
        let mut buf = vec![0u8; 1 << 16];
        let sent = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                buf.truncate(n);
                tx.send(Ok(buf))
            }
            Err(e) => {
                let _ = tx.send(Err(e));
                break;
            }
        };
        if sent.is_err() {
            break; // the download was given up
        }
    });
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let res = (|| -> Result<()> {
        use std::sync::mpsc::RecvTimeoutError;
        let mut out = std::io::BufWriter::new(std::fs::File::create(&part)?);
        let mut hash = Sha256::new();
        let mut got = 0u64;
        let mut last = std::time::Instant::now();
        loop {
            if cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(chunk) => {
                    let chunk = chunk?;
                    hash.update(&chunk);
                    out.write_all(&chunk)?;
                    got += chunk.len() as u64;
                    progress(got.min(size));
                    last = std::time::Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => {
                    ensure!(last.elapsed() < STALL, "{name} stopped arriving ({got} of {size} bytes)");
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        out.flush()?;
        ensure!(got == size, "{name} arrived incomplete ({got} of {size} bytes)");
        ensure!(hex(&hash.finalize()) == sha256, "{name} arrived damaged (checksum mismatch)");
        Ok(())
    })();
    if let Err(err) = res {
        let _ = std::fs::remove_file(&part);
        return Err(err);
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// Copies a model the user has (its .onnx, with the .json written next to it by the export
/// script) into the models folder under the names the app looks for.
pub fn import(dir: &Path, id: &str, onnx: &Path) -> Result<()> {
    let e = entry(id)?;
    ensure!(onnx.extension().is_some_and(|x| x == "onnx"), "choose the model's .onnx file");
    let meta = onnx.with_extension("json");
    ensure!(meta.is_file(), "{} must be next to the model: the export script writes both", meta.display());
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta)?).context("the .json next to the model is not valid")?;
    ensure!(m.get("sample_rate").is_some(), "{} doesn't look like a Prisjam model description", meta.display());
    std::fs::create_dir_all(dir)?;
    for f in e.files.iter().filter(|f| !f.built) {
        let src = if f.name.ends_with(".onnx") { onnx } else { &meta };
        let part = dir.join(format!("{}.part", f.name));
        std::fs::copy(src, &part).with_context(|| format!("could not copy {}", src.display()))?;
        std::fs::rename(&part, dir.join(&f.name))?;
    }
    Ok(())
}

/// Deletes a model's files and its compiled CoreML cache.
pub fn remove(dir: &Path, coreml_cache: &Path, id: &str) -> Result<()> {
    let e = entry(id)?;
    for f in &e.files {
        let p = dir.join(&f.name);
        if p.exists() {
            std::fs::remove_file(&p).with_context(|| format!("could not delete {}", p.display()))?;
        }
    }
    let _ = std::fs::remove_dir_all(coreml_cache.join(id));
    Ok(())
}

pub fn sha256_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_parses_and_names_every_model_the_app_uses() {
        let ids: Vec<_> = manifest().models.iter().map(|m| m.id.as_str()).collect();
        for id in [
            "htdemucs_6s",
            "htdemucs_ft_bass",
            "guitar_becruily",
            "guitar_lead",
            "chords_lvc",
            "basic_pitch",
            "beat_this",
        ] {
            assert!(ids.contains(&id), "{id} missing from models.json");
        }
        for m in &manifest().models {
            assert!(m.files.iter().any(|f| f.name == format!("{}.onnx", m.id)), "{}: no {}.onnx", m.id, m.id);
        }
    }

    /// Downloads beat_this from $PRISJAM_MODEL_URL (e.g. `python3 -m http.server` in models/) and
    /// from a copy whose .json was tampered with ($PRISJAM_BAD_URL).
    #[test]
    #[ignore = "needs a local server"]
    fn download_checks_every_file() {
        let dir = std::env::temp_dir().join(format!("pj-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut seen = Vec::new();
        // the same server given as a custom address in Settings
        let custom = Source::Custom { url: std::env::var("PRISJAM_MODEL_URL").expect("PRISJAM_MODEL_URL") };
        download(&dir, "beat_this", &custom, |d, t| seen.push((d, t)), &AtomicBool::new(false)).unwrap();
        assert!(installed(&dir, "beat_this"));
        let total = seen.last().unwrap().1;
        assert_eq!(seen.last().unwrap().0, total);
        assert!(seen.len() > 10, "progress should be reported along the way");

        // already there and intact: nothing is fetched again
        std::env::set_var("PRISJAM_MODEL_URL", "http://127.0.0.1:9/nowhere");
        download(&dir, "beat_this", &Source::Auto, |_, _| {}, &AtomicBool::new(false)).unwrap();

        // a damaged file is refused and leaves nothing behind
        std::fs::remove_file(dir.join("beat_this.json")).unwrap();
        std::env::set_var("PRISJAM_MODEL_URL", std::env::var("PRISJAM_BAD_URL").unwrap());
        let e = download(&dir, "beat_this", &Source::Auto, |_, _| {}, &AtomicBool::new(false)).unwrap_err();
        assert!(format!("{e:#}").contains("damaged") || format!("{e:#}").contains("incomplete"), "{e:#}");
        assert!(!dir.join("beat_this.json").exists() && !dir.join("beat_this.json.part").exists());
        assert!(!installed(&dir, "beat_this"));

        // cancelling stops it
        std::fs::remove_file(dir.join("beat_this.onnx")).unwrap();
        let e = download(&dir, "beat_this", &Source::Auto, |_, _| {}, &AtomicBool::new(true)).unwrap_err();
        assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A model with upstream weights ($PRISJAM_UPSTREAM_MODEL, default guitar_becruily): the graph
    /// from $PRISJAM_MODEL_URL (e.g. `python3 -m http.server` in models/), the weights built from
    /// the author's checkpoint, fetched from Hugging Face or its mirror.
    #[test]
    #[ignore = "needs a local server and the network"]
    fn builds_weights_from_the_authors_checkpoint() {
        let dir = std::env::temp_dir().join(format!("pj-upstream-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let id = std::env::var("PRISJAM_UPSTREAM_MODEL").unwrap_or_else(|_| "guitar_becruily".into());
        let id = id.as_str();
        let custom = Source::Custom { url: std::env::var("PRISJAM_MODEL_URL").expect("PRISJAM_MODEL_URL") };
        assert!(status(&dir).iter().any(|m| m.entry.id == id && m.can_download));
        let t = std::time::Instant::now();
        let mut last = (0, 0);
        download(&dir, id, &custom, |d, t| last = (d, t), &AtomicBool::new(false)).unwrap();
        eprintln!("fetched and built in {:.1}s", t.elapsed().as_secs_f32());
        assert_eq!(last.0, last.1);
        assert!(installed(&dir, id));
        assert!(!dir.join(format!("{id}.upstream.ckpt")).exists(), "the checkpoint is deleted once used");
        let weights = dir.join(format!("{id}.weights"));
        let want = &entry(id).unwrap().files.iter().find(|f| f.built).unwrap().sha256;
        assert_eq!(&sha256_file(&weights).unwrap(), want);

        // without its weights the model is not installed; imported whole (no "weights" in its
        // .json) it is
        std::fs::remove_file(&weights).unwrap();
        assert!(!installed(&dir, id));
        std::fs::write(dir.join(format!("{id}.json")), r#"{"sample_rate": 44100}"#).unwrap();
        assert!(installed(&dir, id));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mirror_follows_hugging_face() {
        std::env::set_var("PRISJAM_MODEL_URL", "https://huggingface.co/someone/models/resolve/main");
        let hf = "https://huggingface.co/someone/models/resolve/main";
        let mirror = "https://hf-mirror.com/someone/models/resolve/main";
        assert_eq!(bases(&Source::Auto).unwrap(), [hf, mirror]);
        assert_eq!(bases(&Source::HuggingFace).unwrap(), [hf]);
        assert_eq!(bases(&Source::Mirror).unwrap(), [mirror]);
        std::env::set_var("PRISJAM_MODEL_URL", "http://127.0.0.1:1/");
        assert_eq!(bases(&Source::Auto).unwrap(), ["http://127.0.0.1:1"]);
        std::env::remove_var("PRISJAM_MODEL_URL");
    }

    #[test]
    fn custom_source_is_used_as_given() {
        let custom = |url: &str| bases(&Source::Custom { url: url.into() });
        assert_eq!(custom(" https://models.example.com/prisjam/ ").unwrap(), ["https://models.example.com/prisjam"]);
        assert!(custom("").is_err());
        assert!(custom("ftp://example.com").is_err());
        let s: Source = serde_json::from_str(r#"{"kind":"custom","url":"http://x"}"#).unwrap();
        assert!(matches!(s, Source::Custom { url } if url == "http://x"));
        let s: Source = serde_json::from_str(r#"{"kind":"huggingface"}"#).unwrap();
        assert!(matches!(s, Source::HuggingFace));
    }

    /// The real address from models.json, with the large file already in place so only the small
    /// .json is fetched: where huggingface.co is blocked this exercises the mirror.
    #[test]
    #[ignore = "needs the network"]
    fn downloads_from_the_published_address() {
        let dir = std::env::temp_dir().join(format!("pj-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../models"));
        std::fs::copy(repo.join("beat_this.onnx"), dir.join("beat_this.onnx")).unwrap();
        let t = std::time::Instant::now();
        download(&dir, "beat_this", &Source::Auto, |_, _| {}, &AtomicBool::new(false)).unwrap();
        eprintln!("fetched beat_this.json in {:.1}s", t.elapsed().as_secs_f32());
        assert!(installed(&dir, "beat_this"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
