//! Spike: HTDemucs source separation in Rust.
//!
//! The neural core runs in ONNX Runtime (exported by tools/model-lab/export_htdemucs.py).
//! Everything around it is reimplemented here to match PyTorch Demucs bit-for-bit
//! (up to float noise): global normalization, overlapping chunks with triangular
//! cross-fade (demucs.apply.apply_model, shifts=0, overlap=0.25), HTDemucs._spec /
//! _ispec (torch.stft / torch.istft, normalized, reflect padding).
//!
//! Usage: demucs-ort --model models/htdemucs.onnx --input data/ref/mix.wav --out data/rust [--ep cpu|coreml]

use anyhow::{bail, ensure, Context, Result};
use ort::ep;
use ort::session::Session;
use ort::value::Tensor;
use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(serde::Deserialize)]
struct Meta {
    name: String,
    sources: Vec<String>,
    samplerate: u32,
    segment_len: usize,
    nfft: usize,
    hop: usize,
    freqs: usize,
    frames: usize,
}

struct Args {
    model: PathBuf,
    input: PathBuf,
    out: PathBuf,
    ep: String,
}

fn parse_args() -> Result<Args> {
    let mut model = None;
    let mut input = None;
    let mut out = None;
    let mut ep = "cpu".to_string();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut val = || it.next().with_context(|| format!("missing value for {a}"));
        match a.as_str() {
            "--model" => model = Some(PathBuf::from(val()?)),
            "--input" => input = Some(PathBuf::from(val()?)),
            "--out" => out = Some(PathBuf::from(val()?)),
            "--ep" => ep = val()?,
            _ => bail!("unknown argument {a}"),
        }
    }
    Ok(Args {
        model: model.context("--model is required")?,
        input: input.context("--input is required")?,
        out: out.context("--out is required")?,
        ep,
    })
}

// ---------------------------------------------------------------- audio I/O

/// Returns (left, right) planar f32 and the sample rate.
fn read_wav(path: &Path) -> Result<([Vec<f32>; 2], u32)> {
    let mut r = hound::WavReader::open(path).with_context(|| format!("open {}", path.display()))?;
    let spec = r.spec();
    let ch = spec.channels as usize;
    let inter: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    let n = inter.len() / ch;
    let mut l = Vec::with_capacity(n);
    let mut rr = Vec::with_capacity(n);
    for f in inter.chunks_exact(ch) {
        l.push(f[0]);
        rr.push(if ch > 1 { f[1] } else { f[0] });
    }
    Ok(([l, rr], spec.sample_rate))
}

fn write_wav(path: &Path, chans: &[Vec<f32>], sr: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: chans.len() as u16,
        sample_rate: sr,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec)?;
    for i in 0..chans[0].len() {
        for c in chans {
            w.write_sample(c[i])?;
        }
    }
    w.finalize()?;
    Ok(())
}

// ---------------------------------------------------------------- STFT matching torch

/// torch "reflect" padding (edge sample not repeated). Requires left, right < len.
fn reflect_pad(x: &[f32], left: usize, right: usize) -> Vec<f32> {
    let n = x.len() as isize;
    (-(left as isize)..n + right as isize)
        .map(|i| {
            let j = if i < 0 { -i } else if i >= n { 2 * (n - 1) - i } else { i };
            x[j as usize]
        })
        .collect()
}

struct Stft {
    nfft: usize,
    hop: usize,
    win: Vec<f32>,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
}

impl Stft {
    fn new(nfft: usize, hop: usize) -> Self {
        let mut p = RealFftPlanner::<f32>::new();
        // torch.hann_window default: periodic
        let win = (0..nfft)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / nfft as f64).cos())
            .map(|v| v as f32)
            .collect();
        Self { nfft, hop, win, fwd: p.plan_fft_forward(nfft), inv: p.plan_fft_inverse(nfft) }
    }

    /// HTDemucs._spec for one channel of length L.
    /// Returns frames x (nfft/2) complex bins, frames = ceil(L / hop).
    fn spec(&self, x: &[f32]) -> Vec<Vec<Complex32>> {
        let (nfft, hl) = (self.nfft, self.hop);
        let le = x.len().div_ceil(hl);
        let pad = hl / 2 * 3;
        let x = reflect_pad(x, pad, pad + le * hl - x.len());
        // torch.stft(center=True, pad_mode="reflect")
        let x = reflect_pad(&x, nfft / 2, nfft / 2);
        let n_frames = 1 + (x.len() - nfft) / hl;
        assert_eq!(n_frames, le + 4);
        let norm = 1.0 / (nfft as f32).sqrt(); // normalized=True
        let mut buf = self.fwd.make_input_vec();
        let mut spec = self.fwd.make_output_vec();
        (2..2 + le)
            .map(|t| {
                let frame = &x[t * hl..t * hl + nfft];
                for i in 0..nfft {
                    buf[i] = frame[i] * self.win[i];
                }
                self.fwd.process(&mut buf, &mut spec).unwrap();
                spec[..nfft / 2].iter().map(|c| c * norm).collect()
            })
            .collect()
    }

    /// HTDemucs._ispec(z, length=L) for one channel. `bin(f, t)` gives the complex value
    /// for f < nfft/2, t < frames.
    fn ispec(&self, frames: usize, length: usize, bin: impl Fn(usize, usize) -> Complex32) -> Vec<f32> {
        let (nfft, hl) = (self.nfft, self.hop);
        let n_frames = frames + 4; // F.pad(z, (2, 2))
        let ola_len = nfft + hl * (n_frames - 1);
        let mut y = vec![0f32; ola_len];
        let mut env = vec![0f32; ola_len];
        // normalized=True multiplies by sqrt(nfft); realfft's inverse is unnormalized (x nfft)
        let scale = (nfft as f32).sqrt() / nfft as f32;
        let mut spec = self.inv.make_input_vec();
        let mut buf = self.inv.make_output_vec();
        for k in 0..n_frames {
            let has_data = k >= 2 && k < frames + 2;
            if has_data {
                for f in 0..nfft / 2 {
                    spec[f] = bin(f, k - 2) * scale;
                }
                spec[0].im = 0.0; // irfft ignores imag of DC / Nyquist
                spec[nfft / 2] = Complex32::new(0.0, 0.0); // F.pad(z, (0,0,0,1))
                self.inv.process(&mut spec, &mut buf).unwrap();
            }
            let off = k * hl;
            for i in 0..nfft {
                if has_data {
                    y[off + i] += buf[i] * self.win[i];
                }
                env[off + i] += self.win[i] * self.win[i];
            }
        }
        for (v, e) in y.iter_mut().zip(&env) {
            if *e > 1e-11 {
                *v /= e;
            }
        }
        // torch.istft(center=True, length=le) then x[pad: pad + length]
        let pad = hl / 2 * 3;
        let start = nfft / 2 + pad;
        y[start..start + length].to_vec()
    }
}

// ---------------------------------------------------------------- separation

struct Separator {
    meta: Meta,
    session: Session,
    stft: Stft,
    t_model: Duration,
    t_dsp: Duration,
}

impl Separator {
    /// One fixed-length chunk (2 x L) -> sources (S x 2 x L), like HTDemucs.forward.
    fn run_chunk(&mut self, chunk: &[Vec<f32>; 2]) -> Result<Vec<[Vec<f32>; 2]>> {
        let m = &self.meta;
        let (l, fq, t) = (m.segment_len, m.freqs, m.frames);
        let s_n = m.sources.len();

        let t0 = Instant::now();
        let specs = [self.stft.spec(&chunk[0]), self.stft.spec(&chunk[1])];
        ensure!(specs[0].len() == t, "frames {} != {t}", specs[0].len());
        // complex-as-channels: [ch0.re, ch0.im, ch1.re, ch1.im]
        let mut mag = vec![0f32; 4 * fq * t];
        for (c, sp) in specs.iter().enumerate() {
            for (ti, frame) in sp.iter().enumerate() {
                for (f, z) in frame.iter().enumerate() {
                    mag[((2 * c) * fq + f) * t + ti] = z.re;
                    mag[((2 * c + 1) * fq + f) * t + ti] = z.im;
                }
            }
        }
        let mut mix = Vec::with_capacity(2 * l);
        mix.extend_from_slice(&chunk[0]);
        mix.extend_from_slice(&chunk[1]);
        self.t_dsp += t0.elapsed();
        if std::env::var_os("DEMUCS_DEBUG").is_some() {
            let nan = mag.iter().filter(|x| !x.is_finite()).count();
            let max = mag.iter().fold(0f32, |a, b| a.max(b.abs()));
            eprintln!("  in.mag: non-finite {nan} max|.| {max:.3e}");
        }

        let dump = std::env::var_os("DEMUCS_DUMP").map(PathBuf::from);
        let dump_f32 = |name: &str, v: &[f32]| -> Result<()> {
            if let Some(d) = &dump {
                std::fs::create_dir_all(d)?;
                let p = d.join(format!("{name}.f32"));
                if !p.exists() {
                    std::fs::write(p, v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())?;
                }
            }
            Ok(())
        };
        dump_f32("mix", &mix)?;
        dump_f32("mag", &mag)?;

        let t0 = Instant::now();
        let outputs = self.session.run(ort::inputs![
            "mix" => Tensor::from_array(([1usize, 2, l], mix))?,
            "mag" => Tensor::from_array(([1usize, 4, fq, t], mag))?,
        ])?;
        let (xs, x) = outputs["x"].try_extract_tensor::<f32>()?;
        let (xts, xt) = outputs["xt"].try_extract_tensor::<f32>()?;
        if std::env::var_os("DEMUCS_DEBUG").is_some() {
            let stats = |name: &str, v: &[f32]| {
                let nan = v.iter().filter(|x| !x.is_finite()).count();
                let max = v.iter().filter(|x| x.is_finite()).fold(0f32, |a, b| a.max(b.abs()));
                eprintln!("  {name}: len {} non-finite {nan} max|.| {max:.3e}", v.len());
            };
            stats("in.mix", &chunk[0]);
            stats("out.x", x);
            stats("out.xt", xt);
        }
        ensure!(xs.iter().copied().eq([1, s_n as i64, 4, fq as i64, t as i64]), "x shape {xs:?}");
        ensure!(xts.iter().copied().eq([1, s_n as i64, 2, l as i64]), "xt shape {xts:?}");
        dump_f32("x", x)?;
        dump_f32("xt", xt)?;
        self.t_model += t0.elapsed();

        let t0 = Instant::now();
        let mut out = Vec::with_capacity(s_n);
        for s in 0..s_n {
            let chan = |c: usize| {
                let re = (s * 4 + 2 * c) * fq * t;
                let im = (s * 4 + 2 * c + 1) * fq * t;
                let mut y = self.stft.ispec(t, l, |f, ti| Complex32::new(x[re + f * t + ti], x[im + f * t + ti]));
                let xt0 = (s * 2 + c) * l;
                for (v, a) in y.iter_mut().zip(&xt[xt0..xt0 + l]) {
                    *v += a;
                }
                y
            };
            out.push([chan(0), chan(1)]);
        }
        self.t_dsp += t0.elapsed();
        Ok(out)
    }

    /// demucs.apply.apply_model with split=True, overlap=0.25, transition_power=1, shifts=0.
    fn separate(&mut self, mix: &[Vec<f32>; 2]) -> Result<Vec<[Vec<f32>; 2]>> {
        let l = self.meta.segment_len;
        let n = mix[0].len();
        let s_n = self.meta.sources.len();
        let stride = (0.75 * l as f64) as usize;
        let max_w = (l / 2) as f32;
        let weight: Vec<f32> = (0..l)
            .map(|i| if i < l / 2 { (i + 1) as f32 } else { (l - i) as f32 } / max_w)
            .collect();

        let mut out: Vec<[Vec<f32>; 2]> = (0..s_n).map(|_| [vec![0f32; n], vec![0f32; n]]).collect();
        let mut sum_w = vec![0f32; n];
        let offsets: Vec<usize> = (0..n).step_by(stride).collect();
        for (ci, &offset) in offsets.iter().enumerate() {
            let chunk_len = l.min(n - offset);
            // TensorChunk.padded: centred, real neighbouring audio as context, zeros past the ends
            let delta = l - chunk_len;
            let start = offset as isize - (delta / 2) as isize;
            let take = |c: &Vec<f32>| -> Vec<f32> {
                (0..l as isize)
                    .map(|i| {
                        let j = start + i;
                        if j >= 0 && (j as usize) < n { c[j as usize] } else { 0.0 }
                    })
                    .collect()
            };
            let chunk = [take(&mix[0]), take(&mix[1])];
            let y = self.run_chunk(&chunk)?;
            let trim = delta / 2; // center_trim
            for (s, src) in y.iter().enumerate() {
                for c in 0..2 {
                    let dst = &mut out[s][c][offset..offset + chunk_len];
                    let srcv = &src[c][trim..trim + chunk_len];
                    for i in 0..chunk_len {
                        dst[i] += weight[i] * srcv[i];
                    }
                }
            }
            for i in 0..chunk_len {
                sum_w[offset + i] += weight[i];
            }
            eprint!("\rchunk {}/{}", ci + 1, offsets.len());
        }
        eprintln!();
        for src in &mut out {
            for c in src.iter_mut() {
                for (v, w) in c.iter_mut().zip(&sum_w) {
                    *v /= w;
                }
            }
        }
        Ok(out)
    }
}

fn main() -> Result<()> {
    let args = parse_args()?;
    let meta_path = args.model.with_extension("json");
    let meta: Meta = serde_json::from_str(&std::fs::read_to_string(&meta_path).with_context(|| format!("read {}", meta_path.display()))?)?;
    ensure!(meta.hop * 4 == meta.nfft && meta.freqs == meta.nfft / 2);
    eprintln!("model {} sources {:?}", meta.name, meta.sources);

    let t_all = Instant::now();
    let t0 = Instant::now();
    let env = ort::init().build()?;
    let mut builder = Session::builder(&env)?;
    // DEMUCS_CFG="key=value,key=value": raw ONNX Runtime session config entries
    if let Ok(cfg) = std::env::var("DEMUCS_CFG") {
        for kv in cfg.split(',').filter(|s| !s.is_empty()) {
            let (k, v) = kv.split_once('=').context("DEMUCS_CFG entries are key=value")?;
            builder = builder.with_config_entry(k, v).map_err(ort::Error::<()>::from)?;
        }
    }
    if let Ok(n) = std::env::var("DEMUCS_THREADS") {
        builder = builder.with_intra_threads(n.parse()?).map_err(ort::Error::<()>::from)?;
    }
    // DEMUCS_OPT=0|1|2|3 (default: ONNX Runtime's default, all optimizations)
    if let Ok(lvl) = std::env::var("DEMUCS_OPT") {
        use ort::session::builder::GraphOptimizationLevel as L;
        let lvl = match lvl.as_str() { "0" => L::Disable, "1" => L::Level1, "2" => L::Level2, _ => L::Level3 };
        builder = builder.with_optimization_level(lvl).map_err(ort::Error::<()>::from)?;
    }
    // NB: ort is built with api-21 (see Cargo.toml) so that it does not set ONNX Runtime's
    // automatic "MaxEfficiency" device policy, which overrode this choice and broke outputs.
    let dispatch = match args.ep.as_str() {
        "cpu" => ep::CPU::default().build(),
        "coreml" => {
            use ep::coreml::{ComputeUnits, ModelFormat};
            let units = match std::env::var("DEMUCS_COREML_UNITS").as_deref() {
                Ok("ane") => ComputeUnits::CPUAndNeuralEngine,
                Ok("all") => ComputeUnits::All,
                Ok("cpu") => ComputeUnits::CPUOnly,
                _ => ComputeUnits::CPUAndGPU,
            };
            eprintln!("coreml compute units: {units}");
            ep::CoreML::default()
                .with_model_format(ModelFormat::MLProgram)
                .with_compute_units(units)
                .with_low_precision_accumulation_on_gpu(false)
                .with_static_input_shapes(true)
                .with_model_cache_dir(args.model.with_extension("coreml-cache").display())
                .build()
        }
        _ => bail!("--ep must be cpu or coreml"),
    };
    builder = builder
        .with_execution_providers([dispatch.error_on_failure()])
        .map_err(ort::Error::<()>::from)?;
    let session = builder.commit_from_file(&args.model)?;
    eprintln!("load model ({}): {:.2}s", args.ep, t0.elapsed().as_secs_f32());

    let t0 = Instant::now();
    let (mut mix, sr) = read_wav(&args.input)?;
    ensure!(sr == meta.samplerate, "input is {sr} Hz, model needs {} Hz (resampling not in this spike)", meta.samplerate);
    let n = mix[0].len();
    eprintln!("read {:.1}s of audio: {:.2}s", n as f32 / sr as f32, t0.elapsed().as_secs_f32());

    // demucs.separate: normalize by the mono reference (torch .std() is unbiased)
    let refm: Vec<f64> = (0..n).map(|i| (mix[0][i] as f64 + mix[1][i] as f64) / 2.0).collect();
    let mean = refm.iter().sum::<f64>() / n as f64;
    let std = (refm.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0)).sqrt();
    for c in mix.iter_mut() {
        for v in c.iter_mut() {
            *v = ((*v as f64 - mean) / std) as f32;
        }
    }

    let mut sep = Separator { stft: Stft::new(meta.nfft, meta.hop), meta, session, t_model: Duration::ZERO, t_dsp: Duration::ZERO };
    let t0 = Instant::now();
    let mut sources = sep.separate(&mix)?;
    let t_sep = t0.elapsed();

    std::fs::create_dir_all(&args.out)?;
    for (name, src) in sep.meta.sources.iter().zip(sources.iter_mut()) {
        for c in src.iter_mut() {
            for v in c.iter_mut() {
                *v = (*v as f64 * std + mean) as f32;
            }
        }
        write_wav(&args.out.join(format!("{name}.wav")), src, sr)?;
    }
    eprintln!(
        "separate: {:.1}s (model {:.1}s, stft/istft {:.1}s) | total {:.1}s | {:.1}x realtime",
        t_sep.as_secs_f32(),
        sep.t_model.as_secs_f32(),
        sep.t_dsp.as_secs_f32(),
        t_all.elapsed().as_secs_f32(),
        n as f32 / sr as f32 / t_sep.as_secs_f32()
    );
    eprintln!("wrote stems to {}", args.out.display());
    Ok(())
}
