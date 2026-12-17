//! A guitar rig around the modelled strings (`model`): the guitar, pedals before the amplifier,
//! the amplifier, the speaker cabinet and its microphone, pedals after the amplifier (in its
//! effects loop: modulation, echoes, reverb), then the room.
//!
//! Everything a player turns is a knob from 0 to 1 (0.5 is the middle of its travel; for a tone
//! control, flat; for a level, unity), except an echo's time in milliseconds and an equaliser's
//! bands in decibels.
//!
//! The amplifier and the cabinet can be left to the caller: `Amp::External` hands the signal, at
//! the level of a guitar into an audio interface, to `Hooks::amp` (a neural amp model, say), and
//! `Cab::Ir` plays the impulse response in `Hooks::ir`. Their loudness is matched to the built-in
//! amp's, so a part keeps its place in the mix whichever plays it.

use crate::model::{convolve, oversampled, preamp, strings, Cabinet, Model, ModelInstrument, Pickup, LEVEL};
use crate::sound::{level_kept, mostly_chords, room, Filter, Part};
use crate::*;
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rig {
    pub guitar: Guitar,
    /// Between the guitar and the amplifier, in signal order.
    pub before: Vec<Pedal>,
    pub amp: Amp,
    pub cab: Cab,
    /// After the cabinet (the amplifier's effects loop), in signal order: stereo.
    pub after: Vec<Pedal>,
    /// The room, 0 (dry) .. 1 (large); 0.5 is the room the sampled sounds have.
    pub room: f32,
    /// Whether a part is played twice, a take on each side.
    #[serde(default)]
    pub double: Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Guitar {
    pub instrument: ModelInstrument,
    pub pickup: Pickup,
    /// How the strings are struck, 0 (fingers, soft) .. 1 (a hard pick).
    pub attack: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Double {
    /// Driven rhythm parts (mostly chords through a driven amp or a drive pedal), as players
    /// record them.
    #[default]
    Auto,
    On,
    Off,
}

/// A pedal on the board: switched on or bypassed, and what it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pedal {
    #[serde(default = "on")]
    pub on: bool,
    #[serde(flatten)]
    pub effect: Effect,
}

fn on() -> bool {
    true
}

/// What a pedal does. In JSON a pedal is `{"on": true, "type": "overdrive", "drive": 0.6, ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Effect {
    /// Evens out the picking and lengthens the notes. `sustain`: how hard it squeezes;
    /// `level`: its output.
    Compressor {
        sustain: f32,
        level: f32,
    },
    /// Silences the hiss and the strings between notes. `threshold`: how loud a note must be to
    /// open it.
    Gate {
        threshold: f32,
    },
    /// Clean gain into the next stage, 0 .. +20 dB; `tone` tilts it dark .. bright.
    Boost {
        gain: f32,
        tone: f32,
    },
    /// A mid-humped soft clipper that leaves the lows clean (the green overdrive).
    Overdrive {
        drive: f32,
        tone: f32,
        level: f32,
    },
    /// Hard clipping, more gain, a filter for tone (the rodent).
    Distortion {
        drive: f32,
        tone: f32,
        level: f32,
    },
    /// Saturated almost to a square wave; `tone` blends from dark to scooped and bright.
    Fuzz {
        fuzz: f32,
        tone: f32,
        level: f32,
    },
    /// A wah held still: `position` heel (dark) .. toe (bright).
    Wah {
        position: f32,
    },
    /// A three-band equaliser, -12 .. +12 dB a band.
    Eq {
        bass: f32,
        mid: f32,
        treble: f32,
    },
    Chorus {
        rate: f32,
        depth: f32,
        mix: f32,
    },
    Flanger {
        rate: f32,
        depth: f32,
        feedback: f32,
        mix: f32,
    },
    Phaser {
        rate: f32,
        depth: f32,
        feedback: f32,
    },
    Tremolo {
        rate: f32,
        depth: f32,
    },
    /// Echoes `time_ms` apart, or a note value of the song's tempo when `sync` is set; each
    /// repeat a little darker.
    Delay {
        time_ms: f32,
        sync: Option<Division>,
        feedback: f32,
        mix: f32,
    },
    Reverb {
        size: f32,
        decay: f32,
        mix: f32,
    },
}

/// A note value to time echoes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Division {
    Quarter,
    DottedEighth,
    Eighth,
    EighthTriplet,
    Sixteenth,
}

impl Division {
    fn beats(self) -> f32 {
        match self {
            Division::Quarter => 1.0,
            Division::DottedEighth => 0.75,
            Division::Eighth => 0.5,
            Division::EighthTriplet => 1.0 / 3.0,
            Division::Sixteenth => 0.25,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Amp {
    /// `gain` the preamp; `bass`, `mid`, `treble` its tone stack; `presence` the power amp's top
    /// end; `master` how hard the power amp is pushed. All 0 .. 1.
    Builtin { voicing: Voicing, gain: f32, bass: f32, mid: f32, treble: f32, presence: f32, master: f32 },
    /// Played by the caller (`Hooks::amp`); `id` names what plays it, for the caller. `input`
    /// how hard the guitar drives it: 0 .. 1, 0.5 the level of a guitar into an audio interface,
    /// 12 dB less or more at the ends (a capture's drive depends on what goes in).
    External {
        id: String,
        #[serde(default = "half")]
        input: f32,
    },
    /// No amplifier: the guitar straight into the cabinet (or the desk, with no cabinet).
    None,
}

fn half() -> f32 {
    0.5
}

/// What kind of amplifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Voicing {
    /// American clean: lots of headroom, scooped mids, a bright top that softens as it's pushed.
    Clean,
    /// British crunch: mids forward, breaking up into a rock rhythm sound.
    Crunch,
    /// Modern high gain: two stages, tight lows, for metal.
    HighGain,
    /// A bass amp: clean lows under the drive.
    Bass,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Cab {
    /// `mic` 0 (the cone's centre, bright) .. 1 (its edge, darker).
    Builtin { cabinet: Cabinet, mic: f32 },
    /// The impulse response in `Hooks::ir`; `id` names it, for the caller.
    Ir { id: String },
    /// No cabinet (an amp model that has its own, or a direct sound).
    None,
}

/// What the caller plays in the rig. `amp`: for `Amp::External`, runs over the whole take at
/// once, mono, in place; it gets a guitar at the level of an audio interface's input (peaks
/// about -10 dBFS). `ir`: for `Cab::Ir`, at the render's rate.
/// An amplifier the caller plays: the whole take, mono, in place.
pub type AmpHook<'a> = dyn Fn(&mut [f32]) + Sync + 'a;

#[derive(Default, Clone, Copy)]
pub struct Hooks<'a> {
    pub amp: Option<&'a AmpHook<'a>>,
    pub ir: Option<&'a [f32]>,
}

/// The guitar's level out of `di`: the strings as an audio interface would record them.
pub const DI: f32 = 0.3;

impl Rig {
    /// A model as a rig: no pedals, the crunch amp (for basses too: the model had the one amp) with
    /// its drive and tone stack, the model's cabinet. Sounds as `render_model` always has.
    pub fn from_model(m: &Model) -> Rig {
        let v = |x: f32| 0.5 * (x + 1.0);
        Rig {
            guitar: Guitar { instrument: m.instrument, pickup: m.pickup, attack: m.attack },
            before: Vec::new(),
            amp: Amp::Builtin {
                voicing: Voicing::Crunch,
                gain: m.drive,
                bass: v(m.bass),
                mid: v(m.mid),
                treble: v(m.treble),
                presence: 0.5,
                master: 0.5,
            },
            cab: Cab::Builtin { cabinet: m.cabinet, mic: m.mic },
            after: Vec::new(),
            room: m.room,
            double: Double::Auto,
        }
    }

    /// The rig a track gets unless chosen (`Model::for_track`'s).
    pub fn for_track(track: &Track) -> Rig {
        Rig::from_model(&Model::for_track(track))
    }

    /// The presets: the models' (electric-clean, electric-crunch, electric-lead, bass-finger,
    /// bass-pick) and rigs with pedals (clean-chorus, blues-drive, metal, fuzz-lead, ambient,
    /// bass-drive).
    pub fn presets() -> Vec<(&'static str, Rig)> {
        let mut out: Vec<(&str, Rig)> = Model::presets().iter().map(|(id, m)| (*id, Rig::from_model(m))).collect();
        let p = |effect: Effect| Pedal { on: true, effect };
        let amp = |voicing, gain, [bass, mid, treble]: [f32; 3], presence, master| Amp::Builtin {
            voicing,
            gain,
            bass,
            mid,
            treble,
            presence,
            master,
        };
        let cab = |cabinet, mic| Cab::Builtin { cabinet, mic };
        let electric = |pickup, attack| Guitar { instrument: ModelInstrument::Electric, pickup, attack };
        use Cabinet::*;
        use Effect::*;
        use Pickup::*;
        use Voicing::*;
        let rig =
            |guitar, before, amp, cab, after, room| Rig { guitar, before, amp, cab, after, room, double: Double::Auto };
        out.extend([
            (
                "clean-chorus",
                rig(
                    electric(Middle, 0.55),
                    vec![p(Compressor { sustain: 0.45, level: 0.5 })],
                    amp(Clean, 0.12, [0.5, 0.45, 0.6], 0.55, 0.4),
                    cab(Combo1x12, 0.3),
                    vec![p(Chorus { rate: 0.3, depth: 0.45, mix: 0.5 }), p(Reverb { size: 0.5, decay: 0.4, mix: 0.2 })],
                    0.4,
                ),
            ),
            (
                "blues-drive",
                rig(
                    electric(Neck, 0.65),
                    vec![p(Overdrive { drive: 0.45, tone: 0.7, level: 0.6 })],
                    amp(Crunch, 0.35, [0.55, 0.6, 0.5], 0.5, 0.55),
                    cab(Combo1x12, 0.4),
                    vec![p(Delay { time_ms: 340.0, sync: None, feedback: 0.25, mix: 0.18 })],
                    0.5,
                ),
            ),
            (
                "metal",
                rig(
                    electric(Bridge, 0.85),
                    vec![p(Gate { threshold: 0.45 }), p(Overdrive { drive: 0.05, tone: 0.6, level: 0.65 })],
                    amp(HighGain, 0.75, [0.7, 0.4, 0.6], 0.6, 0.5),
                    cab(Closed4x12, 0.35),
                    vec![],
                    0.35,
                ),
            ),
            (
                "fuzz-lead",
                rig(
                    electric(Neck, 0.7),
                    vec![p(Fuzz { fuzz: 0.7, tone: 0.45, level: 0.5 })],
                    amp(Crunch, 0.3, [0.5, 0.55, 0.5], 0.5, 0.6),
                    cab(Closed4x12, 0.5),
                    vec![
                        p(Delay { time_ms: 380.0, sync: Some(Division::Eighth), feedback: 0.3, mix: 0.22 }),
                        p(Reverb { size: 0.6, decay: 0.5, mix: 0.2 }),
                    ],
                    0.5,
                ),
            ),
            (
                "ambient",
                rig(
                    electric(Middle, 0.5),
                    vec![p(Compressor { sustain: 0.6, level: 0.5 })],
                    amp(Clean, 0.1, [0.45, 0.5, 0.6], 0.55, 0.4),
                    cab(Combo1x12, 0.3),
                    vec![
                        p(Delay { time_ms: 450.0, sync: Some(Division::DottedEighth), feedback: 0.45, mix: 0.3 }),
                        p(Reverb { size: 0.9, decay: 0.8, mix: 0.4 }),
                    ],
                    0.3,
                ),
            ),
            (
                "bass-drive",
                rig(
                    Guitar { instrument: ModelInstrument::Bass, pickup: Bridge, attack: 0.75 },
                    vec![p(Compressor { sustain: 0.5, level: 0.5 })],
                    amp(Bass, 0.5, [0.6, 0.55, 0.55], 0.5, 0.5),
                    cab(Bass4x10, 0.3),
                    vec![],
                    0.3,
                ),
            ),
        ]);
        out
    }

    pub fn preset(id: &str) -> Option<Rig> {
        Rig::presets().into_iter().find(|(k, _)| *k == id).map(|(_, r)| r)
    }

    /// Whether the rig distorts: a driven amp, a drive pedal switched on, or an amp the caller
    /// plays (most captured amps are driven).
    pub fn driven(&self) -> bool {
        let amp = match &self.amp {
            Amp::Builtin { voicing, gain, .. } => *voicing != Voicing::Bass && *gain > 0.3,
            Amp::External { .. } => true,
            Amp::None => false,
        };
        amp || self.before.iter().any(|p| {
            p.on && matches!(p.effect, Effect::Overdrive { .. } | Effect::Distortion { .. } | Effect::Fuzz { .. })
        })
    }
}

/// The part as stereo audio, `frames` long at `rate`, played through `rig`. Drum parts are
/// silent. The takes are played one after another, so a hook may use every core.
pub fn render_rig(score: &Score, part: Part, rig: &Rig, hooks: &Hooks, rate: u32, frames: usize) -> [Vec<f32>; 2] {
    let silent = || [vec![0.0; frames], vec![0.0; frames]];
    let Part::Track(ti) = part else { return silent() };
    let Some(track) = score.tracks.get(ti) else { return silent() };
    let doubled = match rig.double {
        Double::Auto => rig.driven() && mostly_chords(track),
        Double::On => true,
        Double::Off => false,
    };
    let takes: &[(u32, f32)] = if doubled { &[(0, 0.0), (1, 0.06)] } else { &[(0, 0.0)] };
    // the takes at once
    let played: Vec<Vec<f32>> = std::thread::scope(|sc| {
        let jobs: Vec<_> = takes
            .iter()
            .map(|&(take, tune)| {
                sc.spawn(move || {
                    let mut x = di(score, ti, rig, take, tune, rate, frames);
                    amp_and_cab(&mut x, rig, hooks, rate);
                    x
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().expect("a take")).collect()
    });
    finish(played, score, rig, rate)
}

/// One take of the guitar and the pedals before the amplifier, mono, at `DI`'s level.
pub fn di(score: &Score, ti: usize, rig: &Rig, take: u32, tune: f32, rate: u32, frames: usize) -> Vec<f32> {
    let g = rig.guitar;
    let mut x = strings(score, ti, (g.instrument, g.pickup, g.attack), rate, frames, take, tune);
    x.iter_mut().for_each(|v| *v *= DI);
    for p in rig.before.iter().filter(|p| p.on) {
        p.effect.run(&mut [&mut x[..]], rate, score.tempo);
    }
    x
}

/// The amplifier and the cabinet over a take from `di`, in place.
pub fn amp_and_cab(x: &mut [f32], rig: &Rig, hooks: &Hooks, rate: u32) {
    let bass = if rig.guitar.instrument == ModelInstrument::Bass { 1.25 } else { 1.0 };
    // the level the amp sends on: a driven amp sounds as loud as it is pushed
    let push = match &rig.amp {
        Amp::Builtin { gain, .. } => 1.0 + 0.8 * gain.clamp(0.0, 1.0),
        Amp::External { .. } => 1.4,
        Amp::None => 1.0,
    };
    x.iter_mut().for_each(|v| *v *= LEVEL / DI * push * bass);
    let mut dummy: Vec<f32> = Vec::new();
    level_kept(x, &mut dummy, |x, _| {
        match &rig.amp {
            Amp::Builtin { voicing, gain, bass, mid, treble, presence, master } => {
                builtin(x, *voicing, *gain, [*bass, *mid, *treble], *presence, *master, rate)
            }
            Amp::External { input, .. } => {
                if let Some(f) = hooks.amp {
                    // back to the interface's level for the hook, then the input knob
                    let k = DI / (LEVEL * push * bass) * 10f32.powf((input.clamp(0.0, 1.0) - 0.5) * 24.0 / 20.0);
                    x.iter_mut().for_each(|v| *v *= k);
                    f(x);
                }
            }
            Amp::None => {}
        }
        match (&rig.cab, hooks.ir) {
            (Cab::Builtin { cabinet, mic }, _) => cabinet_filters(*cabinet, *mic).iter().for_each(|f| f.run(x, rate)),
            (Cab::Ir { .. }, Some(ir)) => convolve(x, ir),
            _ => {}
        }
    });
}

/// The takes (one, or two to spread left and right) through the pedals after the amplifier and
/// the room.
pub fn finish(takes: Vec<Vec<f32>>, score: &Score, rig: &Rig, rate: u32) -> [Vec<f32>; 2] {
    let mut takes = takes.into_iter();
    let a = takes.next().unwrap_or_default();
    let (mut left, mut right) = match takes.next() {
        Some(b) => {
            let (near, far) = (0.95f32, 0.3f32);
            let l = a.iter().zip(&b).map(|(a, b)| near * a + far * b).collect();
            let r = a.iter().zip(&b).map(|(a, b)| far * a + near * b).collect();
            (l, r)
        }
        None => (a.clone(), a),
    };
    for p in rig.after.iter().filter(|p| p.on) {
        p.effect.run(&mut [&mut left[..], &mut right[..]], rate, score.tempo);
    }
    room(&mut left, &mut right, rate, 2.0 * rig.room);
    [left, right]
}

/// Settings of one voicing of the built-in amplifier.
struct Voice {
    /// The high-pass before the valves, Hz, at no gain and its rise at full gain.
    tight: (f32, f32),
    /// A mid boost into the valves: Hz and dB at full gain.
    push: (f32, f32),
    /// The preamp's gain at full, dB, and in how many stages.
    gain_db: f32,
    stages: u8,
    /// Asymmetry at full gain (even harmonics).
    bias: f32,
    /// Below this gain the preamp stays clean.
    clean_below: f32,
    /// The tone stack: bass shelf Hz, mid Hz and its dB at the middle, treble shelf Hz, range dB.
    stack: (f32, f32, f32, f32, f32),
    /// How much of the clean signal's lows stays under the drive.
    blend: f32,
    /// A bright cap: dB above 1.8 kHz at no gain, gone at full.
    bright: f32,
}

fn voice(v: Voicing) -> Voice {
    match v {
        // the crunch voicing is `Model`'s amplifier exactly
        Voicing::Crunch => Voice {
            tight: (50.0, 30.0),
            push: (800.0, 3.0),
            gain_db: 40.0,
            stages: 1,
            bias: 0.25,
            clean_below: 0.15,
            stack: (120.0, 650.0, -2.0, 2500.0, 9.0),
            blend: 0.0,
            bright: 0.0,
        },
        Voicing::Clean => Voice {
            tight: (40.0, 20.0),
            push: (700.0, 1.0),
            gain_db: 30.0,
            stages: 1,
            bias: 0.1,
            clean_below: 0.15,
            stack: (100.0, 500.0, -4.0, 2000.0, 10.0),
            blend: 0.0,
            bright: 3.0,
        },
        Voicing::HighGain => Voice {
            tight: (70.0, 30.0),
            push: (900.0, 4.0),
            gain_db: 60.0,
            stages: 2,
            bias: 0.15,
            clean_below: 0.05,
            stack: (100.0, 700.0, -3.0, 3000.0, 10.0),
            blend: 0.0,
            bright: 0.0,
        },
        Voicing::Bass => Voice {
            tight: (30.0, 0.0),
            push: (600.0, 0.0),
            gain_db: 30.0,
            stages: 1,
            bias: 0.2,
            clean_below: 0.15,
            stack: (80.0, 500.0, 0.0, 2000.0, 10.0),
            blend: 0.5,
            bright: 0.0,
        },
    }
}

/// The built-in amplifier: the high-pass and mid push players use to tighten a driven amp, the
/// oversampled valve stages, the tone stack, the power stage and its presence control.
fn builtin(x: &mut [f32], voicing: Voicing, gain: f32, tone: [f32; 3], presence: f32, master: f32, rate: u32) {
    use Filter::*;
    let v = voice(voicing);
    let g = gain.clamp(0.0, 1.0);
    let dirty = g > v.clean_below;
    if v.bright != 0.0 {
        HighShelf(1800.0, v.bright * (1.0 - g)).run(x, rate);
    }
    if dirty {
        let clean: Option<Vec<f32>> = (v.blend > 0.0).then(|| {
            let mut c = x.to_vec();
            LowPass(250.0, 0.7).run(&mut c, rate);
            c
        });
        HighPass(v.tight.0 + v.tight.1 * g, 0.7).run(x, rate);
        if v.push.1 != 0.0 {
            Peak(v.push.0, 0.8, v.push.1 * g).run(x, rate);
        }
        let db = g * v.gain_db / v.stages as f32;
        for stage in 0..v.stages {
            if stage > 0 {
                // between the stages the coupling caps take a little more of the lows away
                HighPass(80.0, 0.7).run(x, rate);
            }
            preamp(x, 10f32.powf(db / 20.0), v.bias * g);
        }
        if let Some(c) = clean {
            let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
            let k = v.blend * rms(x) / rms(&c).max(1e-9);
            x.iter_mut().zip(&c).for_each(|(a, b)| *a += k * b);
        }
    }
    let (low_hz, mid_hz, mid0, high_hz, range) = v.stack;
    let t = |k: f32| 2.0 * k.clamp(0.0, 1.0) - 1.0;
    LowShelf(low_hz, range * t(tone[0])).run(x, rate);
    Peak(mid_hz, 0.7, range * t(tone[1]) + mid0).run(x, rate);
    HighShelf(high_hz, range * t(tone[2])).run(x, rate);
    if dirty {
        // the power stage: a gentler squash, harder as the master rises
        let k = 1.5 * 3f32.powf(t(master));
        x.iter_mut().for_each(|v| *v = (k * *v).tanh() / k);
    }
    if presence != 0.5 {
        HighShelf(3500.0, 10.0 * t(presence)).run(x, rate);
    }
}

/// The cabinet as filters: the speaker's low resonance, its cone's presence peaks and the steep
/// fall above about 5 kHz, darker towards the cone's edge.
fn cabinet_filters(cabinet: Cabinet, mic: f32) -> Vec<Filter> {
    use Filter::*;
    let edge = mic.clamp(0.0, 1.0);
    let top = 1.0 - 0.3 * edge;
    match cabinet {
        Cabinet::Combo1x12 => vec![
            HighPass(75.0, 0.7),
            Peak(120.0, 1.2, 3.0),
            LowShelf(160.0, -2.0),
            Peak(2500.0, 1.5, 4.0 - 4.0 * edge),
            LowPass(6500.0 * top, 0.7),
            LowPass(6500.0 * top, 0.9),
        ],
        Cabinet::Closed4x12 => vec![
            HighPass(65.0, 0.7),
            Peak(110.0, 1.0, 8.0),
            Peak(400.0, 0.8, 3.0),
            Peak(2200.0, 1.0, 7.0),
            Peak(3800.0, 2.0, 4.0 - 4.0 * edge),
            LowPass(5000.0 * top, 0.7),
            LowPass(5000.0 * top, 0.9),
        ],
        Cabinet::Bass4x10 => vec![
            HighPass(35.0, 0.7),
            LowShelf(300.0, 12.0),
            Peak(90.0, 0.8, 4.0),
            Peak(2500.0, 1.0, 3.0 - 3.0 * edge),
            LowPass(5000.0 * top, 0.7),
            LowPass(5000.0 * top, 0.9),
        ],
    }
}

/// A knob's level, 0 .. 1 with 0.5 unity, as a gain: -12 .. +12 dB.
fn level(k: f32) -> f32 {
    10f32.powf((k.clamp(0.0, 1.0) - 0.5) * 24.0 / 20.0)
}

/// A modulation rate knob, 0 .. 1, in Hz between `lo` and `hi` (evenly in octaves).
fn rate_hz(k: f32, lo: f32, hi: f32) -> f32 {
    lo * (hi / lo).powf(k.clamp(0.0, 1.0))
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| (v * v) as f64).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
}

/// `f` over `x`, the result as loud as `x` was, then `gain`.
fn kept(x: &mut [f32], gain: f32, f: impl FnOnce(&mut [f32])) {
    let before = rms(x);
    f(x);
    let after = rms(x);
    let k = if before > 0.0 && after > 0.0 { before / after } else { 1.0 };
    x.iter_mut().for_each(|v| *v *= k * gain);
}

/// An envelope follower: rises in `attack`, falls in `release` seconds.
struct Follower {
    a: f32,
    r: f32,
    env: f32,
}

impl Follower {
    fn new(attack: f32, release: f32, rate: u32) -> Follower {
        let c = |t: f32| (-1.0 / (t * rate as f32)).exp();
        Follower { a: c(attack), r: c(release), env: 0.0 }
    }
    fn tick(&mut self, x: f32) -> f32 {
        let x = x.abs();
        let c = if x > self.env { self.a } else { self.r };
        self.env = x + c * (self.env - x);
        self.env
    }
}

/// A delay line read at a fractional distance, linearly.
struct Line {
    buf: Vec<f32>,
    w: usize,
}

impl Line {
    fn new(seconds: f32, rate: u32) -> Line {
        Line { buf: vec![0.0; (seconds * rate as f32) as usize + 4], w: 0 }
    }
    fn push(&mut self, x: f32) {
        self.buf[self.w] = x;
        self.w += 1;
        if self.w == self.buf.len() {
            self.w = 0;
        }
    }
    /// What was pushed `d` samples ago (1 = the last).
    fn read(&self, d: f32) -> f32 {
        let n = self.buf.len();
        let d = d.clamp(1.0, (n - 2) as f32);
        let i = d.floor() as usize;
        let f = d - i as f32;
        let at = |k: usize| self.buf[if self.w >= k { self.w - k } else { self.w + n - k }];
        at(i) * (1.0 - f) + at(i + 1) * f
    }
}

impl Effect {
    /// Over one channel (before the amp) or two (after it), in place.
    fn run(&self, ch: &mut [&mut [f32]], rate: u32, tempo: f32) {
        use Filter::*;
        let sr = rate as f32;
        if let Effect::Reverb { size, decay, mix } = *self {
            return reverb(ch, rate, size, decay, mix);
        }
        for (c, x) in ch.iter_mut().enumerate() {
            let x: &mut [f32] = x;
            // modulation on the right runs a quarter turn behind the left: width
            let phase = c as f32 * PI / 2.0;
            match *self {
                Effect::Compressor { sustain, level: out } => kept(x, level(out), |x| {
                    let s = sustain.clamp(0.0, 1.0);
                    let thr = 10f32.powf((-14.0 - 26.0 * s) / 20.0);
                    let ratio = 2.0 + 8.0 * s;
                    let mut f = Follower::new(0.004, 0.15, rate);
                    for v in x.iter_mut() {
                        let e = f.tick(*v).max(1e-9);
                        if e > thr {
                            *v *= (thr / e).powf(1.0 - 1.0 / ratio);
                        }
                    }
                }),
                Effect::Gate { threshold } => {
                    let thr = 10f32.powf((-80.0 + 50.0 * threshold.clamp(0.0, 1.0)) / 20.0);
                    let mut f = Follower::new(0.001, 0.05, rate);
                    let (open, close) = ((-1.0 / (0.001 * sr)).exp(), (-1.0 / (0.06 * sr)).exp());
                    let hold = (0.02 * sr) as usize;
                    let (mut g, mut since) = (0f32, usize::MAX);
                    for v in x.iter_mut() {
                        let e = f.tick(*v);
                        since = if e > thr { 0 } else { since.saturating_add(1) };
                        // a little lower to close than to open, so it doesn't chatter
                        let target = if since <= hold || e > 0.7 * thr && g > 0.5 { 1.0 } else { 0.0 };
                        let k = if target > g { open } else { close };
                        g = target + k * (g - target);
                        *v *= g;
                    }
                }
                Effect::Boost { gain, tone } => {
                    HighShelf(1500.0, 12.0 * (tone.clamp(0.0, 1.0) - 0.5)).run(x, rate);
                    let k = 10f32.powf(gain.clamp(0.0, 1.0));
                    x.iter_mut().for_each(|v| *v *= k);
                }
                Effect::Overdrive { drive, tone, level: out } => kept(x, level(out), |x| {
                    let mut clip = x.to_vec();
                    HighPass(720.0, 0.7).run(&mut clip, rate);
                    let k = 10f32.powf((12.0 + 33.0 * drive.clamp(0.0, 1.0)) / 20.0);
                    oversampled(&mut clip, |v| (k * v).tanh());
                    // the clean signal stays under the clipped one: the lows don't break up
                    let mix = 0.5 * rms(&clip) / rms(x).max(1e-9);
                    x.iter_mut().zip(&clip).for_each(|(a, b)| *a = mix * *a + b);
                    Peak(720.0, 0.7, 3.0).run(x, rate);
                    LowPass(800.0 * 7f32.powf(tone.clamp(0.0, 1.0)), 0.7).run(x, rate);
                }),
                Effect::Distortion { drive, tone, level: out } => kept(x, level(out), |x| {
                    HighPass(60.0, 0.7).run(x, rate);
                    Peak(1000.0, 0.6, 4.0).run(x, rate);
                    let k = 10f32.powf((20.0 + 40.0 * drive.clamp(0.0, 1.0)) / 20.0);
                    oversampled(x, |v| {
                        let u = k * v;
                        u / (1.0 + u.powi(4)).powf(0.25)
                    });
                    LowPass(1000.0 * 8f32.powf(tone.clamp(0.0, 1.0)), 0.7).run(x, rate);
                }),
                Effect::Fuzz { fuzz, tone, level: out } => kept(x, level(out), |x| {
                    let k = 10f32.powf((30.0 + 40.0 * fuzz.clamp(0.0, 1.0)) / 20.0);
                    oversampled(x, |v| {
                        let u = k * v + 0.3;
                        (u / (1.0 + u.powi(6)).powf(1.0 / 6.0)) - 0.3 / (1.0 + 0.3f32.powi(6)).powf(1.0 / 6.0)
                    });
                    HighPass(40.0, 0.7).run(x, rate);
                    let mut dark = x.to_vec();
                    LowPass(700.0, 0.7).run(&mut dark, rate);
                    HighPass(1200.0, 0.7).run(x, rate);
                    let t = tone.clamp(0.0, 1.0);
                    let (dl, br) = (rms(&dark).max(1e-9), rms(x).max(1e-9));
                    x.iter_mut().zip(&dark).for_each(|(b, d)| *b = (1.0 - t) * d / dl + t * *b / br);
                }),
                Effect::Wah { position } => kept(x, 1.0, |x| {
                    let hz = 350.0 * 7f32.powf(position.clamp(0.0, 1.0));
                    LowShelf(200.0, -6.0).run(x, rate);
                    Peak(hz, 4.0, 15.0).run(x, rate);
                    LowPass(hz * 2.5, 0.7).run(x, rate);
                }),
                Effect::Eq { bass, mid, treble } => {
                    LowShelf(100.0, bass.clamp(-12.0, 12.0)).run(x, rate);
                    Peak(800.0, 0.8, mid.clamp(-12.0, 12.0)).run(x, rate);
                    HighShelf(3000.0, treble.clamp(-12.0, 12.0)).run(x, rate);
                }
                Effect::Chorus { rate: r, depth, mix } => {
                    let f = rate_hz(r, 0.1, 3.0);
                    let mut line = Line::new(0.03, rate);
                    let mix = mix.clamp(0.0, 1.0);
                    for (i, v) in x.iter_mut().enumerate() {
                        line.push(*v);
                        let lfo = 0.5 + 0.5 * (TAU * f * i as f32 / sr + phase).sin();
                        let d = (0.008 + depth.clamp(0.0, 1.0) * 0.006 * lfo) * sr;
                        *v = (1.0 - 0.5 * mix) * *v + 0.5 * mix * line.read(d);
                    }
                }
                Effect::Flanger { rate: r, depth, feedback, mix } => {
                    let f = rate_hz(r, 0.05, 2.0);
                    let mut line = Line::new(0.02, rate);
                    let fb = 0.9 * feedback.clamp(-1.0, 1.0);
                    let mix = mix.clamp(0.0, 1.0);
                    let mut last = 0f32;
                    for (i, v) in x.iter_mut().enumerate() {
                        line.push(*v + fb * last);
                        let lfo = 0.5 + 0.5 * (TAU * f * i as f32 / sr + phase).sin();
                        let d = (0.0005 + depth.clamp(0.0, 1.0) * 0.004 * lfo) * sr;
                        last = line.read(d);
                        *v = (1.0 - 0.5 * mix) * *v + 0.5 * mix * last;
                    }
                }
                Effect::Phaser { rate: r, depth, feedback } => {
                    let f = rate_hz(r, 0.05, 4.0);
                    let mut st = [(0f32, 0f32); 4];
                    let fb = 0.7 * feedback.clamp(0.0, 1.0);
                    let span = depth.clamp(0.0, 1.0);
                    let mut last = 0f32;
                    for (i, v) in x.iter_mut().enumerate() {
                        let lfo = 0.5 + 0.5 * (TAU * f * i as f32 / sr + phase).sin();
                        let hz = 200.0 * (1.0 + 9.0 * span * lfo);
                        let t = (PI * hz / sr).tan();
                        let a = (t - 1.0) / (t + 1.0);
                        let mut y = *v + fb * last;
                        for s in st.iter_mut() {
                            let o = a * y + s.0 - a * s.1;
                            s.0 = y;
                            s.1 = o;
                            y = o;
                        }
                        last = y;
                        *v = 0.5 * (*v + y);
                    }
                }
                Effect::Tremolo { rate: r, depth } => {
                    let f = rate_hz(r, 1.0, 12.0);
                    let d = depth.clamp(0.0, 1.0);
                    for (i, v) in x.iter_mut().enumerate() {
                        *v *= 1.0 - d * (0.5 + 0.5 * (TAU * f * i as f32 / sr).sin());
                    }
                }
                Effect::Delay { time_ms, sync, feedback, mix } => {
                    let secs = match sync {
                        Some(d) if tempo > 0.0 => 60.0 / tempo * d.beats(),
                        _ => time_ms.clamp(10.0, 2000.0) / 1000.0,
                    };
                    let mut line = Line::new(secs + 0.01, rate);
                    let d = secs * sr;
                    let fb = 0.95 * feedback.clamp(0.0, 1.0);
                    let mix = mix.clamp(0.0, 1.0);
                    // each repeat a little darker, as an analogue echo's
                    let k = 1.0 - (-TAU * 3500.0 / sr).exp();
                    let mut lp = 0f32;
                    for v in x.iter_mut() {
                        let echo = line.read(d);
                        lp += k * (echo - lp);
                        line.push(*v + fb * lp);
                        *v += mix * echo;
                    }
                }
                Effect::Reverb { .. } => unreachable!(),
            }
        }
    }
}

/// A plate of a reverb: eight damped combs into four all-passes a side (Freeverb's lengths),
/// `size` scaling the lengths, `decay` 0.3 .. 5 s, `mix` the wet level.
fn reverb(ch: &mut [&mut [f32]], rate: u32, size: f32, decay: f32, mix: f32) {
    let scale = rate as f32 / 44_100.0 * (0.6 + 0.8 * size.clamp(0.0, 1.0));
    let secs = 0.3 + 4.7 * decay.clamp(0.0, 1.0).powi(2);
    let mix = mix.clamp(0.0, 1.0);
    struct Comb {
        buf: Vec<f32>,
        i: usize,
        lp: f32,
        fb: f32,
    }
    struct AllPass {
        buf: Vec<f32>,
        i: usize,
    }
    let comb = |len: usize, spread: usize| {
        let n = (((len + spread) as f32 * scale) as usize).max(1);
        Comb { buf: vec![0.0; n], i: 0, lp: 0.0, fb: 10f32.powf(-3.0 * n as f32 / (secs * rate as f32)) }
    };
    let ap =
        |len: usize, spread: usize| AllPass { buf: vec![0.0; (((len + spread) as f32 * scale) as usize).max(1)], i: 0 };
    const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
    const APS: [usize; 4] = [556, 441, 341, 225];
    let sides = ch.len();
    let mut combs: Vec<Vec<Comb>> = (0..2).map(|s| COMBS.iter().map(|&l| comb(l, 23 * s)).collect()).collect();
    let mut aps: Vec<Vec<AllPass>> = (0..2).map(|s| APS.iter().map(|&l| ap(l, 23 * s)).collect()).collect();
    let n = ch[0].len();
    for i in 0..n {
        let x = ch.iter().map(|c| c[i]).sum::<f32>() / sides as f32;
        let mut wet = [0f32; 2];
        for s in 0..2 {
            let mut y = 0f32;
            for c in combs[s].iter_mut() {
                let o = c.buf[c.i];
                c.lp = 0.6 * o + 0.4 * c.lp;
                c.buf[c.i] = 0.015 * x + c.fb * c.lp;
                c.i += 1;
                if c.i == c.buf.len() {
                    c.i = 0;
                }
                y += o;
            }
            for a in aps[s].iter_mut() {
                let b = a.buf[a.i];
                let o = b - y;
                a.buf[a.i] = y + 0.5 * b;
                a.i += 1;
                if a.i == a.buf.len() {
                    a.i = 0;
                }
                y = o;
            }
            wet[s] = y;
        }
        if sides == 1 {
            ch[0][i] += mix * 0.5 * (wet[0] + wet[1]);
        } else {
            for (s, c) in ch.iter_mut().enumerate() {
                c[i] += mix * wet[s.min(1)];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chords(beats: usize) -> Score {
        let mut bar = MasterBar::new(4, 4);
        bar.times = vec![0.0, 0.5, 1.0, 1.5, 2.0];
        let chord = || vec![Note::new(6, 3), Note::new(5, 5), Note::new(4, 5)];
        Score {
            title: String::new(),
            artist: String::new(),
            tempo: 120.0,
            drums: Vec::new(),
            source: None,
            bars: vec![bar],
            tracks: vec![Track {
                name: "t".into(),
                instrument: Instrument::Guitar,
                stem: None,
                strings: vec![64, 59, 55, 50, 45, 40],
                frets: 22,
                capo: 0,
                program: 29,
                bars: vec![Bar {
                    voice2: Vec::new(),
                    beats: (0..beats)
                        .map(|_| Beat {
                            dur: Duration::plain(beats as u8),
                            notes: chord(),
                            text: None,
                            stroke: None,
                            whammy: None,
                            chord: None,
                        })
                        .collect(),
                }],
            }],
        }
    }

    const RATE: u32 = 44_100;

    fn play(rig: &Rig) -> [Vec<f32>; 2] {
        render_rig(&chords(4), Part::Track(0), rig, &Hooks::default(), RATE, RATE as usize * 3)
    }

    #[test]
    fn a_model_sounds_as_it_did() {
        // the rig of a model plays exactly what its amp did: compared against the crunch voicing
        // done by hand, the old way
        let m = Model::preset("electric-crunch").unwrap();
        let rig = Rig::from_model(&m);
        let s = chords(4);
        let mut x = strings(&s, 0, (m.instrument, m.pickup, m.attack), RATE, 20_000, 0, 0.0);
        let mut old = x.clone();
        old.iter_mut().for_each(|v| *v *= LEVEL * (1.0 + 0.8 * m.drive));
        let mut d: Vec<f32> = Vec::new();
        level_kept(&mut old, &mut d, |x, _| {
            use Filter::*;
            HighPass(50.0 + 30.0 * m.drive, 0.7).run(x, RATE);
            Peak(800.0, 0.8, 3.0 * m.drive).run(x, RATE);
            preamp(x, 10f32.powf(m.drive * 2.0), 0.25 * m.drive);
            LowShelf(120.0, 9.0 * m.bass).run(x, RATE);
            Peak(650.0, 0.7, 9.0 * m.mid - 2.0).run(x, RATE);
            HighShelf(2500.0, 9.0 * m.treble).run(x, RATE);
            x.iter_mut().for_each(|v| *v = (1.5 * *v).tanh() / 1.5);
            cabinet_filters(m.cabinet, m.mic).iter().for_each(|f| f.run(x, RATE));
        });
        x.iter_mut().for_each(|v| *v *= DI);
        amp_and_cab(&mut x, &rig, &Hooks::default(), RATE);
        let err = x.iter().zip(&old).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(err < 1e-4, "{err}");
    }

    #[test]
    fn every_preset_plays_loud_enough_and_never_clips() {
        let clean = rms(&play(&Rig::preset("electric-clean").unwrap())[0]);
        for (id, rig) in Rig::presets() {
            let [l, r] = play(&rig);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{id}");
            let peak = l.iter().chain(&r).fold(0f32, |p, v| p.max(v.abs()));
            let loud = rms(&l).max(rms(&r));
            assert!(peak < 1.0, "{id} peak {peak}");
            // within a factor of 3 of the clean model either way: a part keeps its place
            assert!(loud > clean / 3.0 && loud < clean * 3.0, "{id} {loud} against {clean}");
        }
    }

    #[test]
    fn every_pedal_plays_and_bypasses() {
        let pedals = [
            Effect::Compressor { sustain: 0.7, level: 0.5 },
            Effect::Gate { threshold: 0.5 },
            Effect::Boost { gain: 0.5, tone: 0.5 },
            Effect::Overdrive { drive: 0.6, tone: 0.5, level: 0.5 },
            Effect::Distortion { drive: 0.6, tone: 0.5, level: 0.5 },
            Effect::Fuzz { fuzz: 0.6, tone: 0.5, level: 0.5 },
            Effect::Wah { position: 0.6 },
            Effect::Eq { bass: 3.0, mid: -3.0, treble: 2.0 },
            Effect::Chorus { rate: 0.4, depth: 0.5, mix: 0.5 },
            Effect::Flanger { rate: 0.4, depth: 0.5, feedback: 0.5, mix: 0.5 },
            Effect::Phaser { rate: 0.4, depth: 0.5, feedback: 0.4 },
            Effect::Tremolo { rate: 0.5, depth: 0.6 },
            Effect::Delay { time_ms: 300.0, sync: Some(Division::Eighth), feedback: 0.4, mix: 0.3 },
            Effect::Reverb { size: 0.5, decay: 0.5, mix: 0.3 },
        ];
        let base = Rig::preset("electric-clean").unwrap();
        let dry = play(&base);
        for e in pedals {
            for (before, on) in [(true, true), (false, true), (true, false)] {
                let mut rig = base.clone();
                let p = Pedal { on, effect: e.clone() };
                if before {
                    rig.before.push(p)
                } else {
                    rig.after.push(p)
                }
                let [l, r] = play(&rig);
                assert!(l.iter().chain(&r).all(|v| v.is_finite() && v.abs() < 2.0), "{e:?}");
                let diff = l.iter().zip(&dry[0]).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
                if on {
                    assert!(diff > 1e-4, "{e:?} did nothing");
                } else {
                    assert!(diff == 0.0, "{e:?} bypassed still played");
                }
            }
        }
    }

    #[test]
    fn a_synced_delay_follows_the_tempo() {
        let mut x = vec![0f32; RATE as usize];
        x[0] = 1.0;
        Effect::Delay { time_ms: 999.0, sync: Some(Division::Quarter), feedback: 0.0, mix: 1.0 }.run(
            &mut [&mut x[..]],
            RATE,
            120.0,
        );
        let at = x.iter().enumerate().skip(1).max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
        assert!((at as i64 - (RATE / 2) as i64).abs() <= 2, "{at}");
    }

    #[test]
    fn an_external_amp_gets_the_guitar_and_keeps_the_level() {
        let mut rig = Rig::preset("electric-crunch").unwrap();
        rig.amp = Amp::External { id: "test".into(), input: 0.5 };
        let peak = std::sync::Mutex::new(0f32);
        let hook = |x: &mut [f32]| {
            *peak.lock().unwrap() = x.iter().fold(0f32, |p, v| p.max(v.abs()));
            x.iter_mut().for_each(|v| *v = (8.0 * *v).tanh());
        };
        let hooks = Hooks { amp: Some(&hook), ir: None };
        let [l, _] = render_rig(&chords(4), Part::Track(0), &rig, &hooks, RATE, RATE as usize * 3);
        let p = *peak.lock().unwrap();
        // an interface's level: peaks between -20 and -3 dBFS
        assert!(p > 0.1 && p < 0.7, "into the hook {p}");
        let built = rms(&play(&Rig::preset("electric-crunch").unwrap())[0]);
        assert!((rms(&l) / built - 1.0).abs() < 0.6, "{} {built}", rms(&l));
    }

    #[test]
    fn rigs_round_trip_as_json() {
        for (id, rig) in Rig::presets() {
            let j = serde_json::to_string(&rig).unwrap();
            assert_eq!(serde_json::from_str::<Rig>(&j).unwrap(), rig, "{id}");
        }
        let j = r#"{"type":"delay","timeMs":350,"sync":"dottedEighth","feedback":0.3,"mix":0.2}"#;
        let p: Pedal = serde_json::from_str(j).unwrap();
        assert!(p.on);
        assert_eq!(
            p.effect,
            Effect::Delay { time_ms: 350.0, sync: Some(Division::DottedEighth), feedback: 0.3, mix: 0.2 }
        );
        assert!(serde_json::to_string(&Amp::None).unwrap().contains(r#""type":"none""#));
    }
}
