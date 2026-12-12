//! Audio export: stems, or the stems mixed as the player has them, written as WAV or FLAC.
//!
//! Every file is a mix of stems at given gains: one stem at 1.0 is that stem as separated. All
//! files of one export share one level, turned down only if some sample would pass full scale,
//! so exported stems still add up to the song in another program.

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ExportFile {
    /// Where to write; ".flac" writes 16-bit FLAC, anything else 24-bit WAV.
    pub path: String,
    /// Stem name to linear gain. Stems left out are silent.
    pub gains: BTreeMap<String, f32>,
}

/// Largest sample of all files at full scale (1.0).
const CEILING: f32 = 0.999;

/// Writes `files` from the song's stems; `read` gives a stem's stereo audio at `sample_rate`.
/// Returns how many dB everything was turned down to keep it from clipping (0 if not at all).
///
/// Memory stays near one file per worker: each file is rendered on its own, once to find the
/// loudest sample and again to write it (decoding a stem twice is cheaper than keeping them all:
/// 8 stems of a 4-minute song are 0.7 GB as f32).
pub fn export(
    files: &[ExportFile],
    sample_rate: u32,
    read: impl Fn(&str) -> Result<[Vec<f32>; 2]> + Sync,
) -> Result<f32> {
    for f in files {
        if let Some(dir) = Path::new(&f.path).parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("could not make the folder {}", dir.display()))?;
        }
    }
    let peaks = each_file(files, |f| Ok(peak(&render(f, &read)?)))?;
    let peak = peaks.into_iter().fold(0f32, f32::max);
    let gain = if peak > CEILING { CEILING / peak } else { 1.0 };
    each_file(files, |f| write(Path::new(&f.path), &render(f, &read)?, sample_rate, gain))?;
    Ok(if gain < 1.0 { -20.0 * gain.log10() } else { 0.0 })
}

/// Two workers: about as fast as more (decoding and encoding are quick) and half the memory.
const WORKERS: usize = 2;

/// `job` for every file, `WORKERS` at a time; results in order.
fn each_file<R: Send>(files: &[ExportFile], job: impl Fn(&ExportFile) -> Result<R> + Sync) -> Result<Vec<R>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<Result<R>>>> = files.iter().map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(files.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(f) = files.get(i) else { break };
                let r = job(f);
                let failed = r.is_err();
                *results[i].lock().unwrap() = Some(r);
                if failed {
                    // stop the others early
                    next.store(files.len(), std::sync::atomic::Ordering::Relaxed);
                }
            });
        }
    });
    let mut out = Vec::with_capacity(files.len());
    for r in results {
        match r.into_inner().unwrap() {
            Some(r) => out.push(r?),
            None => anyhow::bail!("export stopped"),
        }
    }
    Ok(out)
}

/// One file's audio: its stems read one by one and added at their gains.
fn render(f: &ExportFile, read: &impl Fn(&str) -> Result<[Vec<f32>; 2]>) -> Result<[Vec<f32>; 2]> {
    let mut out: Option<[Vec<f32>; 2]> = None;
    for (name, &g) in f.gains.iter().filter(|(_, g)| **g > 0.0) {
        let mut a = read(name)?;
        match &mut out {
            None => {
                if g != 1.0 {
                    a.iter_mut().flatten().for_each(|x| *x *= g);
                }
                out = Some(a);
            }
            Some(o) => {
                for (o, x) in o.iter_mut().zip(&a) {
                    if o.len() < x.len() {
                        o.resize(x.len(), 0.0);
                    }
                    o.iter_mut().zip(x).for_each(|(o, x)| *o += x * g);
                }
            }
        }
    }
    Ok(out.unwrap_or_default())
}

fn peak(ch: &[Vec<f32>; 2]) -> f32 {
    ch.iter().flatten().fold(0f32, |m, x| m.max(x.abs()))
}

fn write(path: &Path, ch: &[Vec<f32>; 2], sample_rate: u32, gain: f32) -> Result<()> {
    let flac = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("flac"));
    if flac {
        audio_io::write_flac(path, ch, sample_rate, gain)
    } else {
        audio_io::write_wav24(path, ch, sample_rate, gain)
    }
    .with_context(|| format!("could not write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &Path, gains: &[(&str, f32)]) -> ExportFile {
        ExportFile { path: path.display().to_string(), gains: gains.iter().map(|(n, g)| (n.to_string(), *g)).collect() }
    }

    #[test]
    fn stems_keep_their_level_and_add_up_and_loud_mixes_are_turned_down_together() {
        let dir = std::env::temp_dir().join(format!("prisjam-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tone = |f: f32, a: f32| -> [Vec<f32>; 2] {
            let x: Vec<f32> = (0..4410).map(|i| (i as f32 * f).sin() * a).collect();
            [x.clone(), x]
        };
        let read = |n: &str| -> Result<[Vec<f32>; 2]> {
            Ok(match n {
                "bass" => tone(0.01, 0.5),
                "drums" => tone(0.07, 0.4),
                _ => anyhow::bail!("no {n} stem"),
            })
        };

        // quiet enough: written as they are
        let (b, d) = (dir.join("bass.wav"), dir.join("drums.flac"));
        let down = export(&[file(&b, &[("bass", 1.0)]), file(&d, &[("drums", 1.0)])], 44_100, read).unwrap();
        assert_eq!(down, 0.0);
        let bass = audio_io::decode(&b).unwrap();
        let err = bass.channels[0].iter().zip(&tone(0.01, 0.5)[0]).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        assert!(err < 1e-6, "24-bit wav error {err}");
        let drums = audio_io::decode(&d).unwrap();
        assert!(drums.channels[1].iter().zip(&tone(0.07, 0.4)[1]).all(|(x, y)| (x - y).abs() < 1e-4));

        // a loud mix turns every file of the export down by the same amount
        let (m, b2) = (dir.join("mix.wav"), dir.join("bass2.wav"));
        let down =
            export(&[file(&m, &[("bass", 2.0), ("drums", 2.0)]), file(&b2, &[("bass", 1.0)])], 44_100, read).unwrap();
        assert!(down > 0.0);
        let mix = audio_io::decode(&m).unwrap();
        let mix_peak = peak(&[mix.channels[0].clone(), mix.channels[1].clone()]);
        assert!((mix_peak - CEILING).abs() < 1e-3, "mix peak {mix_peak}");
        let bass2 = audio_io::decode(&b2).unwrap();
        let g = 10f32.powf(-down / 20.0);
        assert!(bass2.channels[0].iter().zip(&tone(0.01, 0.5)[0]).all(|(x, y)| (x - y * g).abs() < 1e-5));

        // a muted stem isn't even read
        export(&[file(&dir.join("x.wav"), &[("bass", 1.0), ("vocals", 0.0)])], 44_100, read).unwrap();
        std::fs::remove_dir_all(dir).ok();
    }

    /// Times an export of a real song's stems. PRISJAM_SONG=<library>/<id> cargo test --release
    /// -p prisjam-app real_song -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_song() {
        let song = std::path::PathBuf::from(std::env::var("PRISJAM_SONG").expect("PRISJAM_SONG"));
        let read = |n: &str| audio_io::read_flac(&song.join("stems").join(format!("{n}.flac")), 0.5)?.into_stereo();
        let stems: Vec<String> = std::fs::read_dir(song.join("stems"))
            .unwrap()
            .filter_map(|e| e.ok()?.path().file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        let out = std::env::temp_dir().join(format!("prisjam-export-real-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let only = std::env::var("PRISJAM_ONLY").unwrap_or_default();
        for ext in ["wav", "flac"].into_iter().filter(|e| only.is_empty() || only == *e) {
            let files: Vec<ExportFile> =
                stems.iter().map(|s| file(&out.join(format!("{s}.{ext}")), &[(s.as_str(), 1.0)])).collect();
            let t = std::time::Instant::now();
            let down = export(&files, 44_100, read).unwrap();
            eprintln!("{} stems as {ext}: {:?}, turned down {down:.2} dB", stems.len(), t.elapsed());
        }
        if !(only.is_empty() || only == "mix") {
            return;
        }
        let all: Vec<(&str, f32)> = stems.iter().map(|s| (s.as_str(), 1.0)).collect();
        let t = std::time::Instant::now();
        export(&[file(&out.join("mix.wav"), &all)], 44_100, read).unwrap();
        eprintln!("mix of {} as wav: {:?}", stems.len(), t.elapsed());
        std::fs::remove_dir_all(out).ok();
    }
}
