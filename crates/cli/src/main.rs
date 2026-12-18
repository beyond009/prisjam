//! Developer CLI for the engines.
//!
//!   prisjam separate INPUT [--out DIR] [--model models/htdemucs_6s.onnx] [--device auto|cpu|gpu|ane|dml|cuda]
//!   prisjam decode INPUT OUT.wav        (decode + resample to 44.1 kHz stereo, for checking the decoder)
//!   prisjam split-lead GUITAR OUT_DIR [--model models/guitar_lead.onnx] [--device auto|cpu|gpu|ane|dml|cuda]
//!                                      (lead / rhythm from a guitar stem; .flac stems are read at app headroom)
//!   prisjam roformer INPUT OUT_DIR --model M.onnx [--device ...]  (any exported RoFormer)
//!   prisjam chords INPUT|DIR [OUT.lab|OUT_DIR] [--model models/chords_lvc.onnx] [--device cpu|gpu]
//!   prisjam notes INPUT|DIR OUT.json|OUT_DIR [--model models/basic_pitch.onnx] [--device cpu|gpu]
//!                             [--as guitar [--no-restrike 1] [--no-power 1] | --as bass] [--onset T] [--frame T] [--min-ms MS]
//!                             [--tolerance N] [--post 1]
//!                                      (notes with Basic Pitch, as JSON plus a .mid beside it; --as guitar:
//!                                      the guitar's range, notes picked again split, power chords completed,
//!                                      as the app does; --post 1 also writes the model's onset and note
//!                                      outputs; a folder in gives <name>.json + <name>.mid per file, as
//!                                      eval_notes.py reads)
//!   prisjam tab INPUT OUT.gp5 [--as guitar|bass] [--beats MIX | --beats-json F] [--notes NOTES.json] [--json OUT]
//!                             [--also PATH:guitar|bass,...] [--chords CHORDS.lab] [--drums HITS.json]
//!                                      (tablature as a Guitar Pro 5 file: beats from MIX or INPUT, notes
//!                                      from NOTES.json as `notes` writes it, else transcribed; a track
//!                                      per input; chord names from a .lab as `chords` writes it)
//!   prisjam drums INPUT|DIR OUT.json|OUT_DIR [--model models/adtof.onnx] [--dump DIR]
//!                                      (drum hits with ADTOF: [{time, class, key, strength}]; a folder in
//!                                      gives <name>.json per file; --dump writes the spectrogram and
//!                                      activations as f32 for tools/model-lab/compare_drums.py)
//!   prisjam tuning GUITAR_NOTES.json [BASS_NOTES.json]   (the band's tuning, from `notes` output)
//!   prisjam tab-eval DIR [--cost fret=0.05,shift=0.3,...]  (strings against GuitarSet, from guitarset_tabs.py)
//!   prisjam analyze INPUT [--model models/beat_this.onnx] [--device cpu|gpu] [--drums DRUMS_STEM] [--dump DIR]
//!                                      (beats, tempo, meter, key; with --drums the key is read from
//!                                      INPUT minus drums, as the app does; a 22.05 kHz mono INPUT goes
//!                                      to the beat model unresampled, as in compare_beats.py)
//!   prisjam weights CKPT MODEL.json OUT.weights   (a model's .weights from its author's checkpoint,
//!                                      as the app builds it; see export_roformer.py --graph-only)
//!   prisjam score IN.gp3|gp4|gp5 [--wav OUT.wav [--track N [--plucks OUT.json]]] [--gp5 OUT.gp5] [--json OUT.json]
//!                                      (reads a Guitar Pro score; plays every track with the
//!                                      plucked-string synth into OUT.wav, writes it back as GP5 or
//!                                      as Prisjam's score JSON)
//!   prisjam play-check INPUT            (opens the audio output and plays INPUT at gain 0: silent)

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let mut pos = Vec::new();
    let mut opts = std::collections::HashMap::new();
    while let Some(a) = args.next() {
        if let Some(k) = a.strip_prefix("--") {
            opts.insert(k.to_string(), args.next().with_context(|| format!("missing value for {a}"))?);
        } else {
            pos.push(a);
        }
    }
    match cmd.as_str() {
        "score" => {
            let input = PathBuf::from(pos.first().context("score IN.gp5")?);
            let bytes = std::fs::read(&input)?;
            if let Some(out) = opts.get("xml") {
                std::fs::write(out, score::gpif::xml(&bytes)?)?;
            }
            let (mut score, skipped) = score::read(&bytes)?;
            // --align BEATS.json NOTES.json: laid onto a recording, from its beats ({"beats": [..]})
            // and transcribed notes ([{"start", "end", "pitch"}]); --bars OUT.json writes the bar starts
            if let Some(b) = opts.get("align") {
                let beats: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(b)?)?;
                let beats: Vec<f64> = serde_json::from_value(beats["beats"].clone())?;
                let notes: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(pos.get(1).context("--align BEATS.json NOTES.json")?)?)?;
                let heard: Vec<score::align::Heard> = notes
                    .iter()
                    .map(|n| score::align::Heard { start: n["start"].as_f64().unwrap_or(0.0), end: n["end"].as_f64().unwrap_or(0.0), pitch: n["pitch"].as_u64().unwrap_or(0) as u8 })
                    .collect();
                let t = Instant::now();
                let (a, fit) = score::align::align(&score, &beats, &heard)?;
                println!("aligned in {:.2?}: {fit:?}", t.elapsed());
                score = a;
                if let Some(out) = opts.get("bars") {
                    let starts: Vec<f64> = score.bars.iter().map(|b| b.times[0]).collect();
                    std::fs::write(out, serde_json::to_string(&serde_json::json!({ "bars": starts, "fit": fit }))?)?;
                }
            }
            let order = score.play_order();
            println!(
                "{:?} by {:?}: {} bars ({} played), tempo {}, {:?}",
                score.title,
                score.artist,
                score.bars.len(),
                order.len(),
                score.tempo,
                skipped
            );
            for t in &score.tracks {
                let notes: usize = t.bars.iter().flat_map(|b| &b.beats).map(|b| b.notes.len()).sum();
                println!("  {:<24} {:?} program {:3} strings {:?} capo {} notes {}", t.name, t.instrument, t.program, t.strings, t.capo, notes);
            }
            if let Some(out) = opts.get("gp5") {
                std::fs::write(out, score::gp::write(&score))?;
            }
            if let Some(out) = opts.get("json") {
                std::fs::write(out, serde_json::to_string(&score)?)?;
            }
            if let Some(out) = opts.get("wav") {
                let rate = 44100;
                let frames = (score::synth::length(&score) * rate as f64) as usize;
                let t = Instant::now();
                let only: Option<usize> = opts.get("track").map(|t| t.parse()).transpose()?;
                if let (Some(ti), Some(out)) = (only, opts.get("plucks")) {
                    let p: Vec<_> = score::synth::plucks(&score, ti).into_iter().map(|(s, e, p)| serde_json::json!({"start": s, "end": e, "pitch": p})).collect();
                    std::fs::write(out, serde_json::to_string(&p)?)?;
                }
                let tracks: Vec<Vec<f32>> = std::thread::scope(|s| {
                    let jobs: Vec<_> = (0..score.tracks.len())
                        .filter(|i| only.is_none_or(|o| o == *i))
                        .map(|i| {
                            let score = &score;
                            s.spawn(move || score::synth::render_track(score, i, rate, frames))
                        })
                        .collect();
                    jobs.into_iter().map(|j| j.join().unwrap()).collect()
                });
                println!("rendered {:.1} s in {:.2?}", frames as f64 / rate as f64, t.elapsed());
                // tracks spread a little left and right
                let mut l = vec![0f32; frames];
                let mut r = vec![0f32; frames];
                let n = tracks.len().max(1) as f32;
                for (i, x) in tracks.iter().enumerate() {
                    let pan = if tracks.len() == 1 { 0.5 } else { 0.25 + 0.5 * i as f32 / (n - 1.0) };
                    for (k, v) in x.iter().enumerate() {
                        l[k] += v * (1.0 - pan);
                        r[k] += v * pan;
                    }
                }
                let peak = l.iter().chain(&r).fold(1e-6f32, |m, x| m.max(x.abs()));
                let g = (0.9 / peak).min(1.0);
                l.iter_mut().chain(r.iter_mut()).for_each(|x| *x *= g);
                audio_io::write_wav(Path::new(out), &[l, r], rate)?;
            }
        }
        "separate" => {
            let input = PathBuf::from(pos.first().context("separate INPUT")?);
            let model = PathBuf::from(opts.get("model").map_or("models/htdemucs_6s.onnx", String::as_str));
            let device = infer::Device::parse(opts.get("device").map_or("auto", String::as_str))?;
            let out = opts.get("out").map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from("data/separated").join(input.file_stem().unwrap_or_default())
            });

            let t = Instant::now();
            let mix = audio_io::load_stereo(&input, separate::SAMPLE_RATE)?;
            eprintln!("decoded {:.1}s of audio in {:.2}s", mix[0].len() as f64 / 44_100.0, t.elapsed().as_secs_f32());

            let t = Instant::now();
            let cache = model.with_extension("coreml-cache");
            let mut sep = separate::Separator::open(&model, device, Some(&cache))?;
            eprintln!("loaded {} on {:?} in {:.2}s", sep.meta().name, device.resolve(), t.elapsed().as_secs_f32());

            let t = Instant::now();
            let cancel = AtomicBool::new(false);
            let stems = sep.separate(&mix, |d, n| eprint!("\rseparating {d}/{n}"), &cancel)?;
            let took = t.elapsed().as_secs_f32();
            eprintln!("\rseparated in {took:.1}s ({:.1}x realtime)", mix[0].len() as f32 / 44_100.0 / took);

            std::fs::create_dir_all(&out)?;
            for s in &stems {
                audio_io::write_wav(&out.join(format!("{}.wav", s.name)), &s.channels, separate::SAMPLE_RATE)?;
            }
            eprintln!("wrote {} stems to {}", stems.len(), out.display());
        }
        "weights" => {
            let [ckpt, meta, out] = pos.as_slice() else { bail!("weights CKPT MODEL.json OUT.weights") };
            #[derive(serde::Deserialize)]
            struct Meta {
                weights: infer::torch_ckpt::WeightsSource,
            }
            let m: Meta = serde_json::from_str(&std::fs::read_to_string(meta)?)?;
            let t = Instant::now();
            infer::torch_ckpt::build_weights(ckpt.as_ref(), &m.weights, out.as_ref())?;
            eprintln!("{} tensors in {:.2}s -> {out}", m.weights.tensors.len(), t.elapsed().as_secs_f32());
        }
        "decode" => {
            let (input, output) = match pos.as_slice() {
                [i, o] => (PathBuf::from(i), PathBuf::from(o)),
                _ => bail!("decode INPUT OUT.wav"),
            };
            let t = Instant::now();
            let st = audio_io::load_stereo(&input, 44_100)?;
            audio_io::write_wav(&output, &st, 44_100)?;
            eprintln!("{:.1}s of audio in {:.2}s -> {}", st[0].len() as f64 / 44_100.0, t.elapsed().as_secs_f32(), output.display());
        }
        "chords" => {
            // INPUT OUT.lab, or IN_DIR OUT_DIR for every audio file in a folder (as eval_chords.py reads)
            let input = PathBuf::from(pos.first().context("chords INPUT|DIR [OUT.lab|OUT_DIR]")?);
            let model = PathBuf::from(opts.get("model").map_or("models/chords_lvc.onnx", String::as_str));
            let device = infer::Device::parse(opts.get("device").map_or("cpu", String::as_str))?;
            let t = Instant::now();
            let mut r = analyze::ChordRecognizer::open(&model, device, Some(&model.with_extension("coreml-cache")))?;
            eprintln!("loaded {} on {:?} in {:.2}s", r.meta().name, device.resolve(), t.elapsed().as_secs_f32());
            let sr = r.meta().sample_rate;
            let jobs: Vec<(PathBuf, Option<PathBuf>)> = if input.is_dir() {
                let out = PathBuf::from(pos.get(1).context("chords IN_DIR OUT_DIR")?);
                std::fs::create_dir_all(&out)?;
                let mut files: Vec<_> = std::fs::read_dir(&input)?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|x| ["wav", "flac", "mp3"].contains(&x.to_str().unwrap_or(""))))
                    .collect();
                files.sort();
                files.into_iter().map(|p| { let o = out.join(p.with_extension("lab").file_name().unwrap()); (p, Some(o)) }).collect()
            } else {
                vec![(input.clone(), pos.get(1).map(PathBuf::from))]
            };
            let (mut audio_s, mut chord_s) = (0.0, 0.0);
            let t_all = Instant::now();
            for (i, (path, out)) in jobs.iter().enumerate() {
                let a = audio_io::decode(path)?;
                let rate = a.sample_rate;
                // librosa.load(sr=22050, mono=True): average the channels, then resample
                let mono: Vec<f32> = {
                    let n = a.channels.len() as f32;
                    let m: Vec<f32> = (0..a.channels[0].len()).map(|j| a.channels.iter().map(|c| c[j]).sum::<f32>() / n).collect();
                    audio_io::resample(&audio_io::Audio { sample_rate: rate, channels: vec![m] }, sr)?.channels.remove(0)
                };
                let t = Instant::now();
                let spans = r.recognize(&mono)?;
                chord_s += t.elapsed().as_secs_f64();
                audio_s += mono.len() as f64 / sr as f64;
                let lab: String = spans.iter().map(|s| format!("{:.6}\t{:.6}\t{}\n", s.start, s.end, s.chord)).collect();
                match out {
                    Some(o) => std::fs::write(o, lab)?,
                    None => print!("{lab}"),
                }
                if std::env::var_os("PRISJAM_TIMING").is_some() {
                    eprintln!("{} {:.2}s audio, {:.3}s", i + 1, mono.len() as f64 / sr as f64, t.elapsed().as_secs_f64());
                } else if jobs.len() > 1 && (i + 1) % 20 == 0 {
                    eprintln!("{}/{}", i + 1, jobs.len());
                }
            }
            eprintln!("{:.0}s of audio in {:.1}s ({:.1}s recognising)", audio_s, t_all.elapsed().as_secs_f64(), chord_s);
        }
        "drums" => {
            let input = PathBuf::from(pos.first().context("drums INPUT|DIR OUT.json|OUT_DIR")?);
            let out = PathBuf::from(pos.get(1).context("drums INPUT|DIR OUT.json|OUT_DIR")?);
            let model = PathBuf::from(opts.get("model").map_or("models/adtof.onnx", String::as_str));
            let device = infer::Device::parse(opts.get("device").map_or("cpu", String::as_str))?;
            let mut tr = analyze::DrumTranscriber::open(&model, device, None)?;
            let sr = tr.meta().sample_rate;
            let jobs: Vec<(PathBuf, PathBuf)> = if input.is_dir() {
                std::fs::create_dir_all(&out)?;
                let mut files: Vec<_> = std::fs::read_dir(&input)?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|x| ["wav", "flac", "mp3"].contains(&x.to_str().unwrap_or(""))))
                    .collect();
                files.sort();
                files.into_iter().map(|p| (p.clone(), out.join(p.with_extension("json").file_name().unwrap()))).collect()
            } else {
                vec![(input.clone(), out.clone())]
            };
            for (path, json) in &jobs {
                let a = audio_io::decode(path)?;
                let rate = a.sample_rate;
                let n = a.channels.len() as f32;
                let m: Vec<f32> = (0..a.channels[0].len()).map(|j| a.channels.iter().map(|c| c[j]).sum::<f32>() / n).collect();
                let mono = if rate == sr { m } else { audio_io::resample(&audio_io::Audio { sample_rate: rate, channels: vec![m] }, sr)?.channels.remove(0) };
                let t = Instant::now();
                let spect = tr.spectrogram(&mono);
                let t_spec = t.elapsed();
                let act = tr.activations(&spect)?;
                let hits = tr.hits(&act, 1.0);
                if let Some(dir) = opts.get("dump") {
                    let dir = PathBuf::from(dir);
                    std::fs::create_dir_all(&dir)?;
                    let bytes = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
                    std::fs::write(dir.join("spect.f32"), bytes(&spect))?;
                    std::fs::write(dir.join("act.f32"), bytes(&act))?;
                }
                std::fs::write(json, serde_json::to_string(&hits)?)?;
                eprintln!(
                    "{}: {} hits, {:.1} s of audio in {:.2?} (spectrogram {:.2?})",
                    path.display(),
                    hits.len(),
                    mono.len() as f64 / sr as f64,
                    t.elapsed(),
                    t_spec
                );
            }
        }
        "notes" => {
            let input = PathBuf::from(pos.first().context("notes INPUT|DIR OUT.json|OUT_DIR")?);
            let out = PathBuf::from(pos.get(1).context("notes INPUT|DIR OUT.json|OUT_DIR")?);
            let model = PathBuf::from(opts.get("model").map_or("models/basic_pitch.onnx", String::as_str));
            let device = infer::Device::parse(opts.get("device").map_or("cpu", String::as_str))?;
            let t = Instant::now();
            let mut tr = analyze::NoteTranscriber::open(&model, device, Some(&model.with_extension("coreml-cache")))?;
            eprintln!("loaded {} on {:?} in {:.2}s", tr.meta().name, device.resolve(), t.elapsed().as_secs_f32());
            let sr = tr.meta().sample_rate;
            let jobs: Vec<(PathBuf, PathBuf)> = if input.is_dir() {
                std::fs::create_dir_all(&out)?;
                let mut files: Vec<_> = std::fs::read_dir(&input)?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|x| ["wav", "flac", "mp3"].contains(&x.to_str().unwrap_or(""))))
                    .collect();
                files.sort();
                files.into_iter().map(|p| (p.clone(), out.join(p.with_extension("json").file_name().unwrap()))).collect()
            } else {
                vec![(input.clone(), out.clone())]
            };
            let (mut audio_s, mut work_s) = (0.0, 0.0);
            for (i, (path, json)) in jobs.iter().enumerate() {
                let a = audio_io::decode(path)?;
                let rate = a.sample_rate;
                // librosa.load(sr=22050, mono=True): average the channels, then resample
                let n = a.channels.len() as f32;
                let m: Vec<f32> = (0..a.channels[0].len()).map(|j| a.channels.iter().map(|c| c[j]).sum::<f32>() / n).collect();
                let mono = audio_io::resample(&audio_io::Audio { sample_rate: rate, channels: vec![m] }, sr)?.channels.remove(0);
                let t = Instant::now();
                let post = tr.posteriors(&mono)?;
                // --post: also write the onset and note outputs (frames x 88, f32 little-endian)
                // and the frame times (f64) next to OUT.json, for prototyping post-processing
                if opts.contains_key("post") {
                    let bytes = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
                    std::fs::write(json.with_extension("onset.f32"), bytes(&post.onset))?;
                    std::fs::write(json.with_extension("note.f32"), bytes(&post.note))?;
                    let times = analyze::notes::frame_times(post.frames, tr.meta());
                    std::fs::write(json.with_extension("times.f64"), times.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>())?;
                }
                let mut params = match opts.get("as").map(String::as_str) {
                    Some("guitar") => analyze::NoteParams::guitar(),
                    Some("bass") => analyze::NoteParams::bass(),
                    _ => analyze::NoteParams::default(),
                };
                // for sweeps: --onset, --frame (thresholds), --min-ms, --tolerance (frames)
                if let Some(v) = opts.get("onset") {
                    params.onset_threshold = v.parse()?;
                }
                if let Some(v) = opts.get("frame") {
                    params.frame_threshold = v.parse()?;
                }
                if let Some(v) = opts.get("min-ms") {
                    params.min_note_ms = v.parse()?;
                }
                if let Some(v) = opts.get("tolerance") {
                    params.energy_tolerance = v.parse()?;
                }
                let mut notes = tr.notes(&post, &params);
                if opts.get("as").is_some_and(|a| a == "guitar") {
                    // --no-restrike, --no-power: leave out a step of NoteTranscriber::guitar
                    if !opts.contains_key("no-restrike") {
                        let times = analyze::notes::frame_times(post.frames, tr.meta());
                        notes = analyze::notes::restrikes(notes, &mono, sr, &post.onset, &times);
                    }
                    if !opts.contains_key("no-power") {
                        notes = analyze::notes::power_chords(notes, &mono, sr);
                    }
                } else if opts.get("as").is_some_and(|a| a == "bass") {
                    notes = analyze::notes::monophonic(notes, 0.05);
                }
                work_s += t.elapsed().as_secs_f64();
                audio_s += mono.len() as f64 / sr as f64;
                std::fs::write(json, serde_json::to_string(&notes)?)?;
                analyze::notes::write_midi(&json.with_extension("mid"), &notes, 120.0, 0)?;
                if jobs.len() == 1 {
                    eprintln!("{} notes -> {} (+ .mid)", notes.len(), json.display());
                } else if (i + 1) % 20 == 0 {
                    eprintln!("{}/{}", i + 1, jobs.len());
                }
            }
            eprintln!("{audio_s:.0}s of audio in {work_s:.1}s of transcribing");
        }
        "tab" => {
            let input = PathBuf::from(pos.first().context("tab INPUT OUT.gp5")?);
            let out = PathBuf::from(pos.get(1).context("tab INPUT OUT.gp5")?);
            let parse_as = |s: &str| match s {
                "guitar" => Ok(analyze::Instrument::Guitar),
                "bass" => Ok(analyze::Instrument::Bass),
                other => Err(anyhow::anyhow!("guitar or bass, not {other}")),
            };
            let device = infer::Device::Cpu;
            // beats from --beats-json ({"beats", "downbeats", "perBar"}, e.g. a reference score's), or
            // found in --beats (default INPUT)
            let (beats, downbeats, per_bar): (Vec<f64>, Vec<f64>, Option<u32>) = match opts.get("beats-json") {
                Some(p) => {
                    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(p)?)?;
                    let list = |k: &str| -> Vec<f64> {
                        v[k].as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).collect()).unwrap_or_default()
                    };
                    (list("beats"), list("downbeats"), v["perBar"].as_u64().map(|n| n as u32))
                }
                None => {
                    let beat_model =
                        PathBuf::from(opts.get("beat-model").map_or("models/beat_this.onnx", String::as_str));
                    let mut analyzer = analyze::Analyzer::open(&beat_model, device, None)?;
                    let beats_from = PathBuf::from(opts.get("beats").unwrap_or(&input.to_string_lossy().into_owned()));
                    let m = audio_io::decode(&beats_from)?;
                    let r = m.sample_rate;
                    let a = analyzer.analyze(&m.into_stereo()?, None, r)?;
                    (a.beats, a.downbeats, a.beats_per_bar)
                }
            };

            // (audio, instrument, notes file): INPUT, then each --also PATH:guitar|bass
            let mut parts = vec![(input.clone(), parse_as(opts.get("as").map_or("guitar", String::as_str))?, opts.get("notes").cloned())];
            for item in opts.get("also").map(|s| s.split(',').collect::<Vec<_>>()).unwrap_or_default() {
                let (path, kind) = item.rsplit_once(':').context("--also PATH:guitar|bass,...")?;
                parts.push((PathBuf::from(path), parse_as(kind)?, None));
            }
            let note_model = PathBuf::from(opts.get("note-model").map_or("models/basic_pitch.onnx", String::as_str));
            let mut tr = analyze::NoteTranscriber::open(&note_model, device, None)?;
            let mut all = Vec::new();
            for (path, instrument, notes) in parts {
                let notes: Vec<analyze::Note> = match notes {
                    Some(p) => serde_json::from_slice(&std::fs::read(&p).with_context(|| format!("reading {p}"))?)?,
                    None => {
                        let a = audio_io::decode(&path)?;
                        let rate = a.sample_rate;
                        let mono = analyze::mono_at(&a.into_stereo()?, rate, tr.meta().sample_rate)?;
                        // as note_settings in the app
                        match instrument {
                            analyze::Instrument::Guitar | analyze::Instrument::Drums => {
                                tr.guitar(&mono, &analyze::NoteParams::guitar())?
                            }
                            analyze::Instrument::Bass => analyze::notes::monophonic(
                                tr.transcribe(&mono, &analyze::NoteParams::bass())?,
                                0.05,
                            ),
                        }
                    }
                };
                all.push((path, instrument, notes));
            }
            // --drums HITS.json (as `prisjam drums` writes it): a drum track too
            let hits: Option<Vec<analyze::Hit>> = match opts.get("drums") {
                Some(p) => Some(serde_json::from_slice(&std::fs::read(p).with_context(|| format!("reading {p}"))?)?),
                None => None,
            };
            let until = all.iter().flat_map(|p| p.2.iter().map(|n| n.end)).fold(0.0, f64::max);
            let until = until.max(hits.iter().flatten().map(|h| h.time + 0.1).fold(0.0, f64::max));
            let grid = analyze::Grid::new(&beats, &downbeats, per_bar, until);
            let rhythm = rhythm_cost(&opts)?;
            // one tuning for the band, from the guitars' and the bass's notes together
            let of = |kind: analyze::Instrument| -> Vec<analyze::Note> {
                all.iter().filter(|p| p.1 == kind).flat_map(|p| p.2.iter().cloned()).collect()
            };
            let tuned = analyze::Tuned::detect(&of(analyze::Instrument::Guitar), &of(analyze::Instrument::Bass));
            eprintln!("tuning: {}", tuned.name());
            let mut tabs: Vec<analyze::Tab> = all
                .iter()
                .map(|(_, instrument, notes)| {
                    let tuning = analyze::Tuning::for_stem(notes, *instrument, tuned);
                    analyze::Tab::with_costs(notes, &grid, *instrument, tuning, &Default::default(), &rhythm)
                })
                .collect();
            if let Some(hits) = &hits {
                tabs.push(analyze::Tab::drums(hits, &grid, &rhythm));
            }
            // chords from a .lab as `prisjam chords` writes it (start end Harte), named plainly
            let mut chords = Vec::new();
            if let Some(lab) = opts.get("chords") {
                for line in std::fs::read_to_string(lab)?.lines() {
                    let f: Vec<&str> = line.split_whitespace().collect();
                    if let [start, _, harte] = f[..] {
                        if harte != "N" && harte != "X" {
                            let (root, quality) = harte.split_once(':').unwrap_or((harte, "maj"));
                            let quality = quality.split('/').next().unwrap_or("maj");
                            let suffix = match quality {
                                "maj" => "",
                                "min" => "m",
                                q => q,
                            };
                            chords.push((start.parse()?, format!("{root}{suffix}")));
                        }
                    }
                }
            }
            let title = input.file_stem().unwrap_or_default().to_string_lossy();
            let song = analyze::gp5::Song {
                title: &title,
                artist: "",
                grid: &grid,
                tracks: tabs
                    .iter()
                    .map(|tab| match tab.instrument {
                        analyze::Instrument::Guitar => analyze::gp5::Track { name: "Guitar", tab, program: 27 },
                        analyze::Instrument::Drums => analyze::gp5::Track { name: "Drums", tab, program: 0 },
                        analyze::Instrument::Bass => analyze::gp5::Track { name: "Bass", tab, program: 33 },
                    })
                    .collect(),
                sections: Vec::new(),
                chords,
            };
            analyze::gp5::write(&out, &song)?;
            // --json OUT: the grid and every written note, with its time and place, for comparing scores
            if let Some(dest) = opts.get("json") {
                let tracks: Vec<serde_json::Value> = tabs
                    .iter()
                    .map(|tab| {
                        let events: Vec<serde_json::Value> = tab
                            .events
                            .iter()
                            .map(|e| {
                                let pitches: Vec<u8> = e
                                    .notes
                                    .iter()
                                    // a drum note's fret is its key
                                    .map(|n| tab.tuning.strings.get(n.string as usize - 1).map_or(n.fret, |s| s + n.fret))
                                    .collect();
                                serde_json::json!({
                                    "tick": e.tick, "len": e.len, "time": grid.time(e.tick),
                                    "end": grid.time(e.tick + e.len), "notes": e.notes, "pitches": pitches,
                                })
                            })
                            .collect();
                        serde_json::json!({ "tuning": tab.tuning, "subs": tab.subs, "events": events })
                    })
                    .collect();
                let v = serde_json::json!({
                    "ticksPerBeat": analyze::tab::TICKS_PER_BEAT, "beats": grid.beats, "bars": grid.bars, "tracks": tracks,
                });
                std::fs::write(dest, serde_json::to_string(&v)?)?;
            }
            for ((path, _, notes), tab) in all.iter().zip(&tabs) {
                let triplets = tab.subs.iter().filter(|&&s| s == 3).count();
                eprintln!(
                    "{}: {} notes -> {} chords/notes ({} tuning, {} triplet beats, {} notes left out)",
                    path.display(), notes.len(), tab.events.len(), tab.tuning.name, triplets, tab.dropped
                );
            }
            let mut lens: std::collections::BTreeMap<usize, usize> = Default::default();
            for m in 0..grid.bars.len() {
                *lens.entry(grid.bar(m).len()).or_default() += 1;
            }
            eprintln!(
                "{} bars at {:.0} bpm (beats per bar: {lens:?}), {} chord names -> {}",
                grid.bars.len(),
                grid.bpm(),
                song.chords.len(),
                out.display()
            );
        }
        "rhythm-eval" => {
            // How well the written rhythm matches GuitarSet: onsets on the grid of the take's beats
            // (--beats truth, the default) or of the beats we find in its audio (--beats ours).
            let usage = "rhythm-eval TRUTH_DIR AUDIO_DIR CACHE_DIR [--beats truth|ours] [--only NAME_PART]";
            let truth_dir = PathBuf::from(pos.first().context(usage)?);
            let audio_dir = PathBuf::from(pos.get(1).context(usage)?);
            let cache = PathBuf::from(pos.get(2).context(usage)?);
            std::fs::create_dir_all(&cache)?;
            let ours_beats = opts.get("beats").is_some_and(|b| b == "ours");
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Take {
                notes: Vec<analyze::Note>,
                beats: Vec<f64>,
                downbeats: Vec<f64>,
                beats_per_bar: u32,
            }
            let mut files: Vec<_> = std::fs::read_dir(&truth_dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            if let Some(only) = opts.get("only") {
                // file names starting with any of the comma-separated prefixes
                files.retain(|p| {
                    let n = p.file_name().unwrap().to_string_lossy().into_owned();
                    only.split(',').any(|o| n.starts_with(o))
                });
            }
            let rhythm = rhythm_cost(&opts)?;
            let mut tr: Option<analyze::NoteTranscriber> = None;
            let mut beater: Option<analyze::Analyzer> = None;
            // [comp, solo] x (truth onsets, ours, ticks right, beats written right, beats, onsets
            // within 50 ms before quantising, rests)
            let mut tally = [[0usize; 11]; 2];
            for path in &files {
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                let take: Take = serde_json::from_slice(&std::fs::read(path)?)?;
                let audio = audio_dir.join(format!("{name}_mic.wav"));
                let notes_path = cache.join(format!("{name}.notes.json"));
                let notes: Vec<analyze::Note> = if notes_path.exists() {
                    serde_json::from_slice(&std::fs::read(&notes_path)?)?
                } else {
                    let tr = match &mut tr {
                        Some(t) => t,
                        None => tr.insert(analyze::NoteTranscriber::open(
                            Path::new("models/basic_pitch.onnx"),
                            infer::Device::Cpu,
                            None,
                        )?),
                    };
                    let a = audio_io::decode(&audio)?;
                    let rate = a.sample_rate;
                    let mono = analyze::mono_at(&a.into_stereo()?, rate, tr.meta().sample_rate)?;
                    // as the app does for a guitar stem
                    let n = tr.guitar(&mono, &analyze::NoteParams::guitar())?;
                    std::fs::write(&notes_path, serde_json::to_vec(&n)?)?;
                    n
                };
                let until = notes.iter().chain(&take.notes).map(|n| n.end).fold(0.0, f64::max);
                let grid = if ours_beats {
                    let beats_path = cache.join(format!("{name}.beats.json"));
                    let (beats, downbeats, per_bar): (Vec<f64>, Vec<f64>, Option<u32>) = if beats_path.exists() {
                        serde_json::from_slice(&std::fs::read(&beats_path)?)?
                    } else {
                        let an = match &mut beater {
                            Some(b) => b,
                            None => beater.insert(analyze::Analyzer::open(
                                Path::new("models/beat_this.onnx"),
                                infer::Device::Cpu,
                                None,
                            )?),
                        };
                        let a = audio_io::decode(&audio)?;
                        let r = a.sample_rate;
                        let res = an.analyze(&a.into_stereo()?, None, r)?;
                        let v = (res.beats, res.downbeats, res.beats_per_bar);
                        std::fs::write(&beats_path, serde_json::to_vec(&v)?)?;
                        v
                    };
                    let mut bc = analyze::BarCost::default();
                    for kv in opts.get("bars").map(|s| s.split(',').collect::<Vec<_>>()).unwrap_or_default() {
                        let (k, v) = kv.split_once('=').context("--bars odd=3,miss=1,extra=1")?;
                        let v: f64 = v.parse()?;
                        match k {
                            "odd" => bc.odd = v,
                            "miss" => bc.miss = v,
                            "extra" => bc.extra = v,
                            "per_beat" => bc.per_beat = v,
                            other => bail!("no bar cost {other}"),
                        }
                    }
                    analyze::Grid::with_bar_cost(&beats, &downbeats, per_bar, until, &bc)
                } else {
                    analyze::Grid::new(&take.beats, &take.downbeats, Some(take.beats_per_bar), until)
                };
                let truth_grid = analyze::Grid::new(&take.beats, &take.downbeats, Some(take.beats_per_bar), until);
                let truth = rhythm_truth(&take.notes, &truth_grid);
                let tab = analyze::Tab::with_costs(
                    &notes,
                    &grid,
                    analyze::Instrument::Guitar,
                    analyze::Tuning::guitar(),
                    &analyze::FretCost::default(),
                    &rhythm,
                );
                // our onsets as times on our grid, then as ticks on the truth grid (the same grid
                // unless --beats ours)
                let ours: std::collections::BTreeSet<u64> = tab
                    .events
                    .iter()
                    .filter(|e| !e.notes.is_empty())
                    .map(|e| truth_grid.tick_at(grid.time(e.tick)))
                    .collect();
                let t = &mut tally[name.contains("_solo") as usize];
                t[0] += truth.len();
                t[1] += ours.len();
                t[2] += truth.intersection(&ours).count();
                let per_beat = |s: &std::collections::BTreeSet<u64>, k: u64| -> Vec<u64> {
                    s.range(k * 12..(k + 1) * 12).copied().collect()
                };
                let beats: std::collections::BTreeSet<u64> = truth.iter().chain(&ours).map(|x| x / 12).collect();
                t[3] += beats.iter().filter(|&&k| per_beat(&truth, k) == per_beat(&ours, k)).count();
                t[4] += beats.len();
                let onsets = onset_groups(&take.notes);
                let mine = onset_groups(&notes);
                t[5] += onsets.iter().filter(|&&x| mine.iter().any(|&y| (x - y).abs() <= 0.05)).count();
                t[7] += onsets.len();
                // bar lines: true downbeats with one of ours within 70 ms, and ours
                let lines: Vec<f64> = grid.bars.iter().map(|&k| grid.beats[k]).collect();
                let (first, last) = (take.beats[0] - 0.1, *take.beats.last().unwrap() + 0.1);
                let lines: Vec<f64> = lines.into_iter().filter(|&x| x >= first && x <= last).collect();
                t[8] += take.downbeats.len();
                t[9] += lines.len();
                t[10] += take.downbeats.iter().filter(|&&d| lines.iter().any(|&x| (x - d).abs() <= 0.07)).count();
                t[6] += tab.events.windows(2).filter(|w| w[0].tick + w[0].len < w[1].tick).count();
            }
            eprintln!("{rhythm:?}");
            for (label, t) in ["comp", "solo"].iter().zip(&tally) {
                let (p, r) = (t[2] as f64 / t[1].max(1) as f64, t[2] as f64 / t[0].max(1) as f64);
                println!(
                    "{label}: onsets on the right tick P {:.1} R {:.1} F {:.1} | beats written right {:.1}% | \
                     onsets within 50 ms (unquantised) {:.1}% | rests {} ({} truth onsets) | bar lines P {:.1} R {:.1}",
                    100.0 * p,
                    100.0 * r,
                    200.0 * p * r / (p + r).max(1e-9),
                    100.0 * t[3] as f64 / t[4].max(1) as f64,
                    100.0 * t[5] as f64 / t[7].max(1) as f64,
                    t[6],
                    t[0],
                    100.0 * t[10] as f64 / t[9].max(1) as f64,
                    100.0 * t[10] as f64 / t[8].max(1) as f64,
                );
            }
        }
        "tuning" => {
            // the band's tuning from transcribed notes (`notes` JSON), as the app finds it
            let read = |p: Option<&String>| -> Result<Vec<analyze::Note>> {
                match p {
                    Some(p) => Ok(serde_json::from_slice(&std::fs::read(p).with_context(|| format!("reading {p}"))?)?),
                    None => Ok(Vec::new()),
                }
            };
            let guitar = read(Some(pos.first().context("tuning GUITAR_NOTES.json [BASS_NOTES.json]")?))?;
            let tuned = analyze::Tuned::detect(&guitar, &read(pos.get(1))?);
            println!("{}", tuned.name());
        }
        "tab-eval" => {
            // DIR of takes from guitarset_tabs.py: how often each note gets the string it was played on
            let dir = PathBuf::from(pos.first().context("tab-eval DIR [--cost fret=0.05,shift=0.3,...]")?);
            let mut cost = analyze::FretCost::default();
            for kv in opts.get("cost").map(|s| s.split(',').collect::<Vec<_>>()).unwrap_or_default() {
                let (k, v) = kv.split_once('=').context("--cost name=value,...")?;
                let v: f64 = v.parse()?;
                match k {
                    "fret" => cost.fret = v,
                    "span" => cost.span = v,
                    "skip" => cost.skip = v,
                    "open" => cost.open = v,
                    "shift" => cost.shift = v,
                    "jump" => cost.jump = v,
                    "reach" => cost.reach = v,
                    "rest" => cost.rest = v,
                    "width" => cost.width = v,
                    other => bail!("no cost {other}"),
                }
            }
            #[derive(serde::Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Take {
                notes: Vec<TruthNote>,
                beats: Vec<f64>,
                downbeats: Vec<f64>,
                beats_per_bar: u32,
            }
            #[derive(serde::Deserialize)]
            struct TruthNote {
                start: f64,
                end: f64,
                pitch: u8,
                string: u8,
            }
            let tuning = analyze::Tuning::guitar();
            let mut files: Vec<_> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
            files.sort();
            // [comp, solo] x (notes, right string, lowest-fret baseline right, not found)
            let mut tally = [[0usize; 4]; 2];
            for path in &files {
                let take: Take = serde_json::from_slice(&std::fs::read(path)?)?;
                let notes: Vec<analyze::Note> = take
                    .notes
                    .iter()
                    .map(|n| analyze::Note { start: n.start, end: n.end, pitch: n.pitch, amplitude: 0.5, bends: None })
                    .collect();
                let until = notes.iter().map(|n| n.end).fold(0.0, f64::max);
                let grid = analyze::Grid::new(&take.beats, &take.downbeats, Some(take.beats_per_bar), until);
                let tab = analyze::Tab::with_cost(&notes, &grid, analyze::Instrument::Guitar, tuning.clone(), &cost);
                // (time, pitch, string), by time
                let mut got: Vec<(f64, u8, u8)> = Vec::new();
                for e in &tab.events {
                    for f in &e.notes {
                        got.push((grid.time(e.tick), tuning.strings[f.string as usize - 1] + f.fret, f.string));
                    }
                }
                let t = &mut tally[path.to_string_lossy().contains("_solo") as usize];
                for n in &take.notes {
                    t[0] += 1;
                    let lo = got.partition_point(|g| g.0 < n.start - 0.1);
                    let best = got[lo..]
                        .iter()
                        .take_while(|g| g.0 <= n.start + 0.1)
                        .filter(|g| g.1 == n.pitch)
                        .min_by(|a, b| (a.0 - n.start).abs().total_cmp(&(b.0 - n.start).abs()));
                    match best {
                        Some(g) => t[1] += (g.2 == n.string) as usize,
                        None => t[3] += 1,
                    }
                    let lowest = (1..=6u8).filter(|&s| n.pitch >= tuning.strings[s as usize - 1]).max_by_key(|&s| {
                        // the string with the lowest fret: the highest open string at or below the pitch
                        tuning.strings[s as usize - 1]
                    });
                    t[2] += (lowest == Some(n.string)) as usize;
                }
            }
            let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
            for (name, t) in ["comp", "solo"].iter().zip(&tally) {
                println!(
                    "{name}: {} notes, right string {:.1}% (lowest fret {:.1}%), not found {:.1}%",
                    t[0], pct(t[1], t[0]), pct(t[2], t[0]), pct(t[3], t[0])
                );
            }
            let all: Vec<usize> = (0..4).map(|i| tally[0][i] + tally[1][i]).collect();
            println!("all: right string {:.2}% with {cost:?}", pct(all[1], all[0]));
        }
        "sections" => {
            // IN_DIR BEATS_DIR OUT_DIR: <name>.sections (start end label) from audio + <name>.beats.json
            let input = PathBuf::from(pos.first().context("sections IN_DIR BEATS_DIR OUT_DIR")?);
            let beats_dir = PathBuf::from(pos.get(1).context("sections IN_DIR BEATS_DIR OUT_DIR")?);
            let out = PathBuf::from(pos.get(2).context("sections IN_DIR BEATS_DIR OUT_DIR")?);
            std::fs::create_dir_all(&out)?;
            let mut files: Vec<_> = std::fs::read_dir(&input)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| ["wav", "flac", "mp3"].contains(&x.to_str().unwrap_or(""))))
                .collect();
            files.sort();
            let (mut audio_s, mut work_s) = (0.0, 0.0);
            for (i, path) in files.iter().enumerate() {
                let stem = path.file_stem().unwrap().to_string_lossy().to_string();
                let Ok(b) = std::fs::read_to_string(beats_dir.join(format!("{stem}.beats.json"))) else { continue };
                let b: serde_json::Value = serde_json::from_str(&b)?;
                let list = |k: &str| -> Vec<f64> { b[k].as_array().map(|a| a.iter().filter_map(|v| v.as_f64()).collect()).unwrap_or_default() };
                let a = audio_io::decode(path)?;
                let rate = a.sample_rate;
                let mono = analyze::mono_at(&a.into_stereo()?, rate, analyze::sections::SAMPLE_RATE)?;
                let t = Instant::now();
                let parts = analyze::find_sections(&mono, &list("beats"), &list("downbeats"));
                work_s += t.elapsed().as_secs_f64();
                audio_s += mono.len() as f64 / analyze::sections::SAMPLE_RATE as f64;
                let text: String = parts.iter().map(|p| format!("{:.3}\t{:.3}\t{}\n", p.start, p.end, p.label)).collect();
                std::fs::write(out.join(format!("{stem}.sections")), text)?;
                if (i + 1) % 20 == 0 {
                    eprintln!("{}/{}", i + 1, files.len());
                }
            }
            eprintln!("{audio_s:.0}s of audio, {work_s:.1}s finding sections");
        }
        "beats" => {
            // IN_DIR OUT_DIR: <name>.beats.json ({"beats": [..], "downbeats": [..]}) for every audio file
            let (input, out) = (PathBuf::from(pos.first().context("beats IN_DIR OUT_DIR")?), PathBuf::from(pos.get(1).context("beats IN_DIR OUT_DIR")?));
            let model = PathBuf::from(opts.get("model").map_or("models/beat_this.onnx", String::as_str));
            let mut tracker = analyze::BeatTracker::open(&model, infer::Device::parse(opts.get("device").map_or("cpu", String::as_str))?, None)?;
            let sr = tracker.meta().sample_rate;
            std::fs::create_dir_all(&out)?;
            let mut files: Vec<_> = std::fs::read_dir(&input)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| ["wav", "flac", "mp3"].contains(&x.to_str().unwrap_or(""))))
                .collect();
            files.sort();
            let t = Instant::now();
            for (i, path) in files.iter().enumerate() {
                let dest = out.join(format!("{}.beats.json", path.file_stem().unwrap().to_string_lossy()));
                if dest.exists() {
                    continue;
                }
                let a = audio_io::decode(path)?;
                let rate = a.sample_rate;
                let mono = analyze::mono_at(&a.into_stereo()?, rate, sr)?;
                let mel = tracker.mel(&mono);
                let l = tracker.logits(&mel)?;
                let (beats, downbeats) = analyze::beats::postprocess(&l, tracker.meta().fps as f64);
                std::fs::write(&dest, serde_json::to_string(&serde_json::json!({ "beats": beats, "downbeats": downbeats }))?)?;
                if (i + 1) % 20 == 0 {
                    eprintln!("{}/{} ({:.0}s)", i + 1, files.len(), t.elapsed().as_secs_f32());
                }
            }
        }
        "analyze" => {
            let input = PathBuf::from(pos.first().context("analyze INPUT")?);
            let model = PathBuf::from(opts.get("model").map_or("models/beat_this.onnx", String::as_str));
            let device = infer::Device::parse(opts.get("device").map_or("cpu", String::as_str))?;
            let t = Instant::now();
            let mut tracker = analyze::BeatTracker::open(&model, device, Some(&model.with_extension("coreml-cache")))?;
            let sr = tracker.meta().sample_rate;
            eprintln!("loaded {} on {:?} in {:.2}s", tracker.meta().name, device.resolve(), t.elapsed().as_secs_f32());

            let a = audio_io::decode(&input)?;
            let mono = if a.sample_rate == sr && a.channels.len() == 1 {
                a.channels.into_iter().next().unwrap()
            } else {
                let rate = a.sample_rate;
                analyze::mono_at(&a.into_stereo()?, rate, sr)?
            };
            let t = Instant::now();
            let mel = tracker.mel(&mono);
            let t_mel = t.elapsed();
            let l = tracker.logits(&mel)?;
            let t_model = t.elapsed() - t_mel;
            let (beats, downbeats) = analyze::beats::postprocess(&l, tracker.meta().fps as f64);
            eprintln!(
                "{:.1}s of audio: mel {:.2?}, model {:.2?} -> {} beats, {} downbeats",
                mono.len() as f64 / sr as f64, t_mel, t_model, beats.len(), downbeats.len()
            );
            let t = Instant::now();
            let key_audio = match opts.get("drums") {
                Some(p) => {
                    let p = PathBuf::from(p);
                    // app stems are FLAC stored at -6 dB
                    let drums = if p.extension().is_some_and(|x| x == "flac") { audio_io::read_flac(&p, 0.5)? } else { audio_io::read_wav(&p)? };
                    let drums = audio_io::resample(&drums, 44_100)?.into_stereo()?;
                    let mix = audio_io::load_stereo(&input, 44_100)?;
                    let pitched: [Vec<f32>; 2] =
                        std::array::from_fn(|c| mix[c].iter().zip(drums[c].iter().chain(std::iter::repeat(&0.0))).map(|(m, d)| m - d).collect());
                    analyze::mono_at(&pitched, 44_100, sr)?
                }
                None => mono.clone(),
            };
            let key = analyze::estimate_key(&key_audio, sr, if opts.contains_key("drums") { "stems" } else { "mix" });
            eprintln!("key in {:.2?}", t.elapsed());
            println!("tempo: {:?} BPM, beats per bar: {:?}", analyze::tempo(&beats), analyze::beats_per_bar(&beats, &downbeats));
            let (sb, sd) = analyze::beats::steady(&beats, &downbeats);
            println!(
                "steady (as the app): {} beats, {} downbeats, {:?} BPM, beats per bar: {:?}",
                sb.len(),
                sd.len(),
                analyze::tempo(&sb),
                analyze::beats_per_bar(&sb, &sd)
            );
            if let Some(k) = &key {
                let others: Vec<String> = k.candidates[1..].iter().map(|c| format!("{} {:.3}", c.name(), c.score)).collect();
                println!("key: {} (score {:.3}, margin {:.3}, tuning {:+.0} cents; then {})", k.name, k.candidates[0].score, k.margin, k.tuning_cents, others.join(", "));
            }
            if let Some(dir) = opts.get("dump") {
                let dir = PathBuf::from(dir);
                std::fs::create_dir_all(&dir)?;
                let raw = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
                std::fs::write(dir.join("mel.f32"), raw(&mel))?;
                std::fs::write(dir.join("beat.f32"), raw(&l.beat))?;
                std::fs::write(dir.join("downbeat.f32"), raw(&l.downbeat))?;
                std::fs::write(dir.join("beats.json"), serde_json::to_string(&serde_json::json!({"beats": beats, "downbeats": downbeats, "steadyBeats": sb, "steadyDownbeats": sd}))?)?;
                eprintln!("wrote {}", dir.display());
            }
        }
        "play-check" => {
            let input = PathBuf::from(pos.first().context("play-check INPUT")?);
            let a = audio_io::decode(&input)?;
            let sample_rate = a.sample_rate;
            let player = playback::Player::new()?;
            let (name, rate) = player.device();
            eprintln!("output device: {name} @ {rate} Hz");
            let t = Instant::now();
            player.load(vec![playback::StemInput { name: "mix".into(), channels: a.into_stereo()?, sample_rate }])?;
            eprintln!("loaded {:.1}s (resampled {sample_rate} -> {rate} Hz) in {:.2}s", player.duration_secs(), t.elapsed().as_secs_f32());
            player.set_stem(0, 0.0, false, false)?; // silent
            player.seek(5.0);
            player.play();
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let pos = player.position_secs();
            player.pause();
            eprintln!("after 1.5 s of playback from 5.0 s: position {pos:.2}s, playing={}", player.is_playing());
            anyhow::ensure!((pos - 6.5).abs() < 0.2, "position did not advance in real time");
            eprintln!("play-check OK");
        }
        "split-lead" => {
            let [input, out] = [0, 1].map(|i| pos.get(i).map(PathBuf::from));
            let (input, out) = (input.context("split-lead GUITAR OUT_DIR")?, out.context("split-lead GUITAR OUT_DIR")?);
            let model = PathBuf::from(opts.get("model").map_or("models/guitar_lead.onnx", String::as_str));
            let device = infer::Device::parse(opts.get("device").map_or("auto", String::as_str))?;
            let a = if input.extension().is_some_and(|x| x == "flac") { audio_io::read_flac(&input, 0.5)? } else { audio_io::read_wav(&input)? };
            let guitar = a.into_stereo()?;
            let t = Instant::now();
            let mut r = separate::Roformer::open(&model, device, Some(&model.with_extension("coreml-cache")))?;
            eprintln!("loaded {} on {:?} in {:.2}s", r.meta().name, device.resolve(), t.elapsed().as_secs_f32());
            let t = Instant::now();
            let stems = r.separate(&guitar, |d, n| eprint!("\rsplitting {d}/{n}"), &AtomicBool::new(false))?;
            eprintln!("\nsplit {:.1}s of audio in {:.1}s", guitar[0].len() as f64 / 44_100.0, t.elapsed().as_secs_f32());
            std::fs::create_dir_all(&out)?;
            let lead = &stems[0].channels;
            let rhythm: Vec<Vec<f32>> = (0..2).map(|c| guitar[c].iter().zip(&lead[c]).map(|(g, l)| g - l).collect()).collect();
            audio_io::write_wav(&out.join("guitar-lead.wav"), lead, 44_100)?;
            audio_io::write_wav(&out.join("guitar-rhythm.wav"), &rhythm, 44_100)?;
            eprintln!("wrote {}", out.display());
        }
        "roformer" => {
            // any exported RoFormer on any audio file: each predicted stem, plus "rest" = input - stems
            let input = PathBuf::from(pos.first().context("roformer INPUT OUT_DIR --model M.onnx")?);
            let out = PathBuf::from(pos.get(1).context("roformer INPUT OUT_DIR --model M.onnx")?);
            let model = PathBuf::from(opts.get("model").context("--model M.onnx")?);
            let device = infer::Device::parse(opts.get("device").map_or("auto", String::as_str))?;
            let mix = audio_io::load_stereo(&input, separate::SAMPLE_RATE)?;
            let t = Instant::now();
            let mut r = separate::Roformer::open(&model, device, Some(&model.with_extension("coreml-cache")))?;
            eprintln!("loaded {} on {:?} in {:.2}s", r.meta().name, device.resolve(), t.elapsed().as_secs_f32());
            let t = Instant::now();
            let stems = r.separate(&mix, |d, n| eprint!("\rseparating {d}/{n}"), &AtomicBool::new(false))?;
            eprintln!("\nseparated {:.1}s of audio in {:.1}s", mix[0].len() as f64 / 44_100.0, t.elapsed().as_secs_f32());
            std::fs::create_dir_all(&out)?;
            let mut rest = mix.clone();
            for s in &stems {
                audio_io::write_wav(&out.join(format!("{}.wav", s.name)), &s.channels, 44_100)?;
                for (rc, sc) in rest.iter_mut().zip(&s.channels) {
                    rc.iter_mut().zip(sc).for_each(|(r, x)| *r -= x);
                }
            }
            audio_io::write_wav(&out.join("rest.wav"), &rest, 44_100)?;
            eprintln!("wrote {}", out.display());
        }
        "load-check" => {
            // what the app does when you open a song: read every stem, compute peaks, hand to the player
            let dir = PathBuf::from(pos.first().context("load-check STEMS_DIR")?);
            let t = Instant::now();
            let mut names: Vec<_> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "wav" || x == "flac")).collect();
            names.sort();
            let inputs: Vec<_> = std::thread::scope(|s| {
                let jobs: Vec<_> = names
                    .iter()
                    .map(|p| s.spawn(move || if p.extension().is_some_and(|x| x == "flac") { audio_io::read_flac(p, 0.5) } else { audio_io::read_wav(p) }))
                    .collect();
                jobs.into_iter().map(|j| j.join().unwrap()).collect::<Result<Vec<_>>>()
            })?
            .into_iter()
            .zip(&names)
            .map(|(a, p)| Ok(playback::StemInput { name: p.file_stem().unwrap().to_string_lossy().into(), sample_rate: a.sample_rate, channels: a.into_stereo()? }))
            .collect::<Result<_>>()?;
            let t1 = t.elapsed();
            let n: usize = inputs.iter().map(|s| audio_io::peaks(&s.channels, s.sample_rate, 50).len()).sum();
            let t2 = t.elapsed();
            let player = playback::Player::new()?;
            player.load(inputs)?;
            eprintln!("{} stems: read {:.2?}, peaks {:.2?} ({n}), player {:.2?}", names.len(), t1, t2 - t1, t.elapsed() - t2);
        }
        _ => bail!("usage: prisjam separate INPUT [--out DIR] [--model M] [--device auto|cpu|gpu|ane|dml|cuda] | prisjam decode INPUT OUT.wav"),
    }
    Ok(())
}

/// Onset times, notes starting within 30 ms counted once.
fn onset_groups(notes: &[analyze::Note]) -> Vec<f64> {
    let mut t: Vec<f64> = notes.iter().map(|n| n.start).collect();
    t.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for x in t {
        if out.last().is_none_or(|&l| x - l >= 0.03) {
            out.push(x);
        }
    }
    out
}

/// The rhythm as played, on the grid of the take's beats. The feel is the take's: if many of its
/// beats sit nearer to triplets than to sixteenths it swings, and its beats are in triplets where
/// they fit them better; otherwise it is straight, and a beat is in triplets only with two or more
/// onsets on triplet eighths. (Deciding beat by beat would call a slightly late sixteenth a
/// triplet: 13-19% of the rock, funk and bossa nova beats, nearly all with a single such onset.)
fn rhythm_truth(notes: &[analyze::Note], grid: &analyze::Grid) -> std::collections::BTreeSet<u64> {
    let onsets = onset_groups(notes);
    let mut by_beat: std::collections::BTreeMap<usize, Vec<f64>> = Default::default();
    for &t in &onsets {
        let (k, f) = grid.locate(t);
        by_beat.entry(k).or_default().push(f);
    }
    let err = |fs: &[f64], s: f64| fs.iter().map(|x| (x * s - (x * s).round()).abs() / s).sum::<f64>();
    let nearer_triplets = by_beat.values().filter(|fs| err(fs, 3.0) < err(fs, 4.0)).count();
    let swings = nearer_triplets as f64 > 0.3 * by_beat.len() as f64;
    let mut out = std::collections::BTreeSet::new();
    for (k, fs) in by_beat {
        let on_triplets = fs
            .iter()
            .filter(|&&f| (f * 3.0 - (f * 3.0).round()).abs() < 0.15 && (f * 3.0).round() as i64 % 3 != 0)
            .count();
        let triplet = err(&fs, 3.0) < err(&fs, 4.0) && (swings || on_triplets >= 2);
        let s: u64 = if triplet { 3 } else { 4 };
        for f in fs {
            out.insert(k as u64 * 12 + (f * s as f64).round() as u64 * (12 / s));
        }
    }
    out
}

/// `--rhythm sigma=0.02,eighth=0.5,...` over the defaults.
fn rhythm_cost(opts: &std::collections::HashMap<String, String>) -> Result<analyze::RhythmCost> {
    let mut rhythm = analyze::RhythmCost::default();
    for kv in opts.get("rhythm").map(|s| s.split(',').collect::<Vec<_>>()).unwrap_or_default() {
        let (k, v) = kv.split_once('=').context("--rhythm name=value,...")?;
        let v: f64 = v.parse()?;
        match k {
            "sigma" => rhythm.sigma = v,
            "eighth" => rhythm.eighth = v,
            "sixteenth" => rhythm.sixteenth = v,
            "triplet" => rhythm.triplet = v,
            "legato" => rhythm.legato = v as u64,
            "triplet_beat" => rhythm.triplet_beat = v,
            "feel_beats" => rhythm.feel_beats = v as usize,
            other => bail!("no rhythm cost {other}"),
        }
    }
    Ok(rhythm)
}
