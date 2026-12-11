//! Offline whole-clip resampling (rubato 5, FFT-based synchronous resampler).

use crate::Audio;
use anyhow::{anyhow, Result};
use rubato::audioadapter::Adapter;
use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
use rubato::{Fft, FixedSync, Resampler};

/// Resamples the whole clip to `target_rate`. Output length is `ceil(frames * ratio)`, with the
/// resampler's startup delay already trimmed, so it stays time-aligned with the input.
pub fn resample(audio: &Audio, target_rate: u32) -> Result<Audio> {
    if audio.sample_rate == target_rate || audio.frames() == 0 {
        return Ok(audio.clone());
    }
    let ch = audio.channels.len();
    let frames = audio.frames();
    let mut rs = Fft::<f32>::new(audio.sample_rate as usize, target_rate as usize, 1024, ch, FixedSync::Both)
        .map_err(|e| anyhow!("resampler {} -> {target_rate} Hz: {e}", audio.sample_rate))?;
    let input = SequentialSliceOfVecs::new(&audio.channels, ch, frames).map_err(|e| anyhow!("{e}"))?;
    let out = rs.process_all(&input, frames, None).map_err(|e| anyhow!("resample: {e}"))?;
    let n = out.frames();
    let channels = (0..ch)
        .map(|c| {
            let mut v = vec![0f32; n];
            out.copy_from_channel_to_slice(c, 0, &mut v);
            v
        })
        .collect();
    Ok(Audio { sample_rate: target_rate, channels })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_sine_keeping_length_and_pitch() {
        let sr = 48_000;
        let f = 440.0;
        let x: Vec<f32> = (0..sr).map(|i| (2.0 * std::f32::consts::PI * f * i as f32 / sr as f32).sin()).collect();
        let a = Audio { sample_rate: sr as u32, channels: vec![x.clone(), x] };
        let b = resample(&a, 44_100).unwrap();
        assert_eq!(b.sample_rate, 44_100);
        assert!((b.frames() as i64 - 44_100).abs() <= 1, "frames {}", b.frames());
        // compare against an ideal 440 Hz sine away from the edges
        let err = (2_000..42_000)
            .map(|i| (b.channels[0][i] - (2.0 * std::f32::consts::PI * f * i as f32 / 44_100.0).sin()).abs())
            .fold(0f32, f32::max);
        // rubato trims its startup delay to whole frames, leaving a sub-sample offset (~0.5 frame,
        // ~11 µs; measured error 0.032). One full frame of offset at 440 Hz would be 0.063.
        assert!(err < 0.06, "max error {err}");
    }
}
