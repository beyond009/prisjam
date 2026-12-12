//! Audio export: stems, or the stems mixed as the player has them, written as WAV or FLAC.
//!
//! Every file is a mix of stems at given gains: one stem at 1.0 is that stem as separated. All
//! files of one export share one level, turned down only if some sample would pass full scale,
//! so exported stems still add up to the song in another program.

use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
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
pub fn export(
    files: &[ExportFile],
    sample_rate: u32,
    read: impl Fn(&str) -> Result<[Vec<f32>; 2]> + Sync,
) -> Result<f32> {
    let names: Vec<&str> = files
        .iter()
        .flat_map(|f| f.gains.iter().filter(|(_, g)| **g > 0.0).map(|(n, _)| n.as_str()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let audio: BTreeMap<&str, [Vec<f32>; 2]> = std::thread::scope(|s| {
        let read = &read;
        let jobs: Vec<_> = names.iter().map(|&n| (n, s.spawn(move || read(n)))).collect();
        jobs.into_iter()
            .map(|(n, j)| {
                let a = j.join().map_err(|_| anyhow::anyhow!("worker thread panicked"))??;
                Ok((n, a))
            })
            .collect::<Result<_>>()
    })?;

    let peak = files.iter().map(|f| peak(&mix(&audio, &f.gains))).fold(0f32, f32::max);
    let gain = if peak > CEILING { CEILING / peak } else { 1.0 };

    // a few at a time: each holds a whole rendered file
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).min(4);
    for batch in files.chunks(threads) {
        std::thread::scope(|s| {
            let jobs: Vec<_> = batch
                .iter()
                .map(|f| {
                    let audio = &audio;
                    s.spawn(move || {
                        let out = mix(audio, &f.gains);
                        write(Path::new(&f.path), &out, sample_rate, gain)
                    })
                })
                .collect();
            jobs.into_iter().try_for_each(|j| j.join().map_err(|_| anyhow::anyhow!("worker thread panicked"))?)
        })?;
    }
    Ok(if gain < 1.0 { -20.0 * gain.log10() } else { 0.0 })
}

fn mix(audio: &BTreeMap<&str, [Vec<f32>; 2]>, gains: &BTreeMap<String, f32>) -> [Vec<f32>; 2] {
    let len = audio.values().map(|a| a[0].len()).max().unwrap_or(0);
    let mut out = [vec![0f32; len], vec![0f32; len]];
    for (name, &g) in gains {
        let Some(a) = audio.get(name.as_str()) else { continue };
        for (o, x) in out.iter_mut().zip(a) {
            for (o, x) in o.iter_mut().zip(x) {
                *o += x * g;
            }
        }
    }
    out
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
}
