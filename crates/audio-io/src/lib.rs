//! Audio in/out: decode any common format to planar f32, resample, read/write WAV.

mod resample;

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub use resample::resample;

/// Planar f32 audio.
#[derive(Debug, Clone)]
pub struct Audio {
    pub sample_rate: u32,
    /// One Vec per channel, all the same length.
    pub channels: Vec<Vec<f32>>,
}

impl Audio {
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    pub fn duration_secs(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64
    }

    /// Mono is duplicated; more than two channels keep the first two.
    pub fn into_stereo(mut self) -> Result<[Vec<f32>; 2]> {
        match self.channels.len() {
            0 => bail!("no audio channels"),
            1 => {
                let m = self.channels.pop().unwrap();
                Ok([m.clone(), m])
            }
            _ => {
                self.channels.truncate(2);
                let r = self.channels.pop().unwrap();
                let l = self.channels.pop().unwrap();
                Ok([l, r])
            }
        }
    }
}

/// Decodes mp3, aac/m4a, flac, wav, ogg/vorbis, alac, ... with gapless trimming (so mp3 encoder
/// delay is removed the same way ffmpeg does).
pub fn decode(path: &Path) -> Result<Audio> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let fmt_opts = FormatOptions { enable_gapless: true, ..Default::default() };
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &fmt_opts, &MetadataOptions::default())
        .with_context(|| format!("unsupported or corrupt audio file {}", path.display()))?;
    let mut format = probed.format;
    let track =
        format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).context("file has no audio track")?;
    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;

    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut sbuf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => return Err(e.into()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => continue, // skip a corrupt packet, like ffmpeg
            Err(e) => return Err(e.into()),
        };
        let spec = *decoded.spec();
        let n = decoded.frames();
        if n == 0 {
            continue;
        }
        let ch = spec.channels.count();
        if channels.is_empty() {
            channels = vec![Vec::new(); ch];
            sample_rate = Some(spec.rate);
        }
        let sb = match &mut sbuf {
            Some(sb) if sb.capacity() >= decoded.capacity() => sb,
            _ => sbuf.insert(SampleBuffer::new(decoded.capacity() as u64, spec)),
        };
        sb.copy_planar_ref(decoded);
        let samples = sb.samples();
        for (c, dst) in channels.iter_mut().enumerate() {
            dst.extend_from_slice(&samples[c * n..(c + 1) * n]);
        }
    }
    let sample_rate = sample_rate.context("unknown sample rate")?;
    if channels.is_empty() {
        bail!("no audio decoded from {}", path.display());
    }
    Ok(Audio { sample_rate, channels })
}

/// Decodes `path` and returns stereo audio at `sample_rate`.
pub fn load_stereo(path: &Path, sample_rate: u32) -> Result<[Vec<f32>; 2]> {
    let audio = decode(path)?;
    let audio = if audio.sample_rate == sample_rate { audio } else { resample(&audio, sample_rate)? };
    audio.into_stereo()
}

/// Writes 32-bit float WAV.
pub fn write_wav(path: &Path, channels: &[Vec<f32>], sample_rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: channels.len() as u16,
        sample_rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let tmp = path.with_extension("wav.part");
    let mut w = hound::WavWriter::new(std::io::BufWriter::new(std::fs::File::create(&tmp)?), spec)?;
    for i in 0..channels.first().map_or(0, Vec::len) {
        for c in channels {
            w.write_sample(c[i])?;
        }
    }
    w.finalize()?;
    std::fs::rename(&tmp, path)?; // never leave a half-written file under the real name
    Ok(())
}

/// Writes 24-bit integer WAV, the samples multiplied by `gain` first; anything still past full
/// scale is clipped. For files people take elsewhere: every program reads it.
pub fn write_wav24(path: &Path, channels: &[Vec<f32>], sample_rate: u32, gain: f32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: channels.len() as u16,
        sample_rate,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let tmp = path.with_extension("wav.part");
    let mut w = hound::WavWriter::new(std::io::BufWriter::new(std::fs::File::create(&tmp)?), spec)?;
    let scale = gain * 8_388_608.0;
    for i in 0..channels.first().map_or(0, Vec::len) {
        for c in channels {
            w.write_sample((c[i] * scale).round().clamp(-8_388_608.0, 8_388_607.0) as i32)?;
        }
    }
    w.finalize()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Reads a WAV (float or int PCM) as planar f32.
pub fn read_wav(path: &Path) -> Result<Audio> {
    let r = hound::WavReader::open(path).with_context(|| format!("open {}", path.display()))?;
    let spec = r.spec();
    let ch = spec.channels as usize;
    anyhow::ensure!(ch > 0, "{}: no channels", path.display());
    let mut channels = vec![Vec::with_capacity(r.len() as usize / ch); ch];

    if spec.sample_format == hound::SampleFormat::Float && spec.bits_per_sample == 32 {
        // Fast path for our own files (stems, mixes): one bulk read, then split channels.
        // Going sample by sample through hound is ~10x slower on a few hundred MB.
        let samples = r.len() as usize;
        let mut file = r.into_inner(); // positioned at the start of the sample data
        let mut bytes = vec![0u8; samples * 4];
        std::io::Read::read_exact(&mut file, &mut bytes).with_context(|| format!("read {}", path.display()))?;
        for frame in bytes.chunks_exact(4 * ch) {
            for (c, b) in channels.iter_mut().zip(frame.chunks_exact(4)) {
                c.push(f32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            }
        }
    } else {
        let mut r = r;
        let inter: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
            hound::SampleFormat::Int => {
                let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
                r.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
            }
        };
        for frame in inter.chunks_exact(ch) {
            for (c, v) in channels.iter_mut().zip(frame) {
                c.push(*v);
            }
        }
    }
    Ok(Audio { sample_rate: spec.sample_rate, channels })
}

/// 16-bit FLAC, lossless at CD resolution and about a sixth of the size of 32-bit float WAV.
/// Samples are multiplied by `headroom` before quantising (and divided by it in `read_flac`):
/// separated stems can peak above full scale, and 0.5 (−6 dB) keeps them from clipping.
pub fn write_flac(path: &Path, channels: &[Vec<f32>], sample_rate: u32, headroom: f32) -> Result<()> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let ch = channels.len();
    anyhow::ensure!(ch > 0, "no channels");
    let frames = channels[0].len();
    let scale = headroom * 32768.0;
    let mut inter = Vec::with_capacity(frames * ch);
    for i in 0..frames {
        for c in channels {
            inter.push((c[i] * scale).round().clamp(-32768.0, 32767.0) as i32);
        }
    }
    let config =
        flacenc::config::Encoder::default().into_verified().map_err(|e| anyhow::anyhow!("flac config: {e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(&inter, ch, 16, sample_rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| anyhow::anyhow!("flac encode {}: {e:?}", path.display()))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| anyhow::anyhow!("flac write: {e:?}"))?;
    let mut bytes = sink.as_slice().to_vec();
    // flacenc puts the short final block's length in STREAMINFO's "minimum block size". The spec
    // excludes the last block from that field, and symphonia refuses such files ("end of stream").
    // For a fixed-block-size stream the right value is the block size itself.
    if bytes.len() >= 12 && &bytes[..4] == b"fLaC" && bytes[4] & 0x7f == 0 {
        let max = [bytes[10], bytes[11]];
        bytes[8..10].copy_from_slice(&max);
    }
    let tmp = path.with_extension("flac.part");
    std::fs::write(&tmp, &bytes).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Reads a file written by `write_flac` with the same `headroom`, back at its original level.
pub fn read_flac(path: &Path, headroom: f32) -> Result<Audio> {
    let mut a = decode(path)?;
    let g = 1.0 / headroom;
    for c in &mut a.channels {
        for v in c.iter_mut() {
            *v *= g;
        }
    }
    Ok(a)
}

/// Reads several WAV files at once, one thread each. Same order as `paths`.
pub fn read_wavs(paths: &[PathBuf]) -> Result<Vec<Audio>> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = paths.iter().map(|p| s.spawn(move || read_wav(p))).collect();
        jobs.into_iter().map(|j| j.join().map_err(|_| anyhow::anyhow!("reader thread panicked"))?).collect()
    })
}

/// Waveform overview: the peak of the mono sum in each 1/`per_sec` s window, as plain levels.
pub fn peaks(channels: &[Vec<f32>; 2], sample_rate: u32, per_sec: usize) -> Vec<f32> {
    let per = (sample_rate as usize / per_sec).max(1);
    let [l, r] = channels;
    l.chunks(per)
        .zip(r.chunks(per))
        .map(|(l, r)| l.iter().zip(r).map(|(a, b)| (0.5 * (a + b)).abs()).fold(0f32, f32::max))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_roundtrip_is_exact_and_bulk_read_matches_hound() {
        let dir = std::env::temp_dir().join(format!("audio-io-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let l: Vec<f32> = (0..10_001).map(|i| (i as f32 * 0.013).sin() * 0.9).collect();
        let r: Vec<f32> = (0..10_001).map(|i| (i as f32 * 0.007).cos() * -0.5).collect();
        let p = dir.join("x.wav");
        write_wav(&p, &[l.clone(), r.clone()], 44_100).unwrap();

        let fast = read_wav(&p).unwrap();
        assert_eq!(fast.sample_rate, 44_100);
        assert_eq!(fast.channels, vec![l.clone(), r.clone()]);

        // the slow, sample-by-sample reading through hound gives the same thing
        let mut h = hound::WavReader::open(&p).unwrap();
        let inter: Vec<f32> = h.samples::<f32>().map(|s| s.unwrap()).collect();
        let (hl, hr): (Vec<f32>, Vec<f32>) = inter.chunks_exact(2).map(|f| (f[0], f[1])).unzip();
        assert_eq!((hl, hr), (l, r));

        let both = read_wavs(&[p.clone(), p.clone()]).unwrap();
        assert_eq!(both.len(), 2);
        assert_eq!(both[1].channels, fast.channels);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn flac_roundtrip_within_16_bit_and_keeps_peaks_above_full_scale() {
        let dir = std::env::temp_dir().join(format!("audio-io-flac-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // a stem that peaks at 1.5, like separated drums sometimes do
        let l: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.031).sin() * 1.5).collect();
        let r: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.017).cos() * 0.25).collect();
        let p = dir.join("x.flac");
        write_flac(&p, &[l.clone(), r.clone()], 44_100, 0.5).unwrap();
        let a = read_flac(&p, 0.5).unwrap();
        assert_eq!(a.sample_rate, 44_100);
        assert_eq!(a.channels[0].len(), l.len());
        let err = a.channels[0]
            .iter()
            .zip(&l)
            .chain(a.channels[1].iter().zip(&r))
            .map(|(x, y)| (x - y).abs())
            .fold(0f32, f32::max);
        // one 16-bit step at -6 dB headroom is 2/32768
        assert!(err <= 1.01 / 16384.0, "max error {err}");
        std::fs::remove_dir_all(dir).ok();
    }
}
