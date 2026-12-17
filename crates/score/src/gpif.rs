//! Guitar Pro 6 (.gpx) and 7-8 (.gp) files. Both hold the score as XML ("GPIF"): a .gp is a zip
//! with `Content/score.gpif`; a .gpx is Guitar Pro's own little file system ("BCFS"), usually
//! compressed ("BCFZ"), with `score.gpif` among its files. The XML keeps every kind of thing in its
//! own list (master bars, bars, voices, beats, notes, rhythms) and links them by id; this follows
//! the links into the same `Score` the GP3-5 reader makes: the first two voices, drums apart, grace
//! beats folded into the notes they lead into.
//!
//! The container formats were worked out by others (TuxGuitar, alphaTab); this is our own reading.

use crate::gp::Skipped;
use crate::{
    dynamic_velocity, Bar, Beat, Bend, BendPoint, Chord, Duration, Grace, GraceInto, Harmonic, Instrument, MasterBar,
    Note, Score, Slide, Stroke, Track,
};
use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;
use std::io::Read;

/// True when the bytes look like a GP6-8 file.
pub fn is_gpif(bytes: &[u8]) -> bool {
    bytes.starts_with(b"BCFZ") || bytes.starts_with(b"BCFS") || bytes.starts_with(b"PK\x03\x04")
}

/// Reads a .gpx or .gp file.
pub fn read(bytes: &[u8]) -> Result<(Score, Skipped)> {
    parse(&xml(bytes)?)
}

/// The score XML inside a .gpx or .gp file.
pub fn xml(bytes: &[u8]) -> Result<String> {
    let xml = if bytes.starts_with(b"PK") { from_zip(bytes)? } else { from_gpx(bytes)? };
    Ok(String::from_utf8_lossy(&xml).trim_start_matches('\u{feff}').to_string())
}

fn from_zip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("not a Guitar Pro 7 file")?;
    let name = (0..z.len())
        .filter_map(|i| z.name_for_index(i).map(str::to_string))
        .find(|n| n.ends_with("score.gpif"))
        .context("no score.gpif in the file")?;
    let mut f = z.by_name(&name)?;
    let mut out = Vec::new();
    f.read_to_end(&mut out)?;
    Ok(out)
}

fn from_gpx(bytes: &[u8]) -> Result<Vec<u8>> {
    let fs = if bytes.starts_with(b"BCFZ") {
        decompress(&bytes[4..])?
    } else if bytes.starts_with(b"BCFS") {
        bytes.to_vec()
    } else {
        bail!("not a Guitar Pro 6 file");
    };
    ensure!(fs.starts_with(b"BCFS"), "not a Guitar Pro 6 file (bad container)");
    let files = bcfs_files(&fs[4..]);
    files.into_iter().find(|(n, _)| n == "score.gpif").map(|(_, d)| d).context("no score.gpif in the file")
}

/// Bits of a byte string, highest bit of each byte first.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Result<u32> {
        let byte = *self.data.get(self.pos / 8).context("the file ends early")?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(b as u32)
    }
    /// `n` bits, first read = highest.
    fn bits(&mut self, n: u32) -> Result<u32> {
        let mut v = 0;
        for i in (0..n).rev() {
            v |= self.bit()? << i;
        }
        Ok(v)
    }
    /// `n` bits, first read = lowest.
    fn bits_reversed(&mut self, n: u32) -> Result<u32> {
        let mut v = 0;
        for i in 0..n {
            v |= self.bit()? << i;
        }
        Ok(v)
    }
}

/// BCFZ: a little-endian length, then runs of literal bytes and copies of earlier output.
fn decompress(data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() >= 4, "the file ends early");
    let len = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    ensure!(len <= 256 << 20, "the file is too large");
    let mut out: Vec<u8> = Vec::with_capacity(len);
    let mut r = Bits { data: &data[4..], pos: 0 };
    // Files often stop partway through their last run: what came before is all there is.
    while out.len() < len && step(&mut r, &mut out).is_ok() {}
    out.truncate(len);
    Ok(out)
}

fn step(r: &mut Bits, out: &mut Vec<u8>) -> Result<()> {
    {
        if r.bit()? == 1 {
            let word = r.bits(4)?;
            let offset = r.bits_reversed(word)? as usize;
            let size = r.bits_reversed(word)? as usize;
            ensure!(offset > 0 && offset <= out.len(), "the file is damaged");
            let from = out.len() - offset;
            for k in 0..size.min(offset) {
                out.push(out[from + k]);
            }
        } else {
            let size = r.bits_reversed(2)?;
            for _ in 0..size {
                out.push(r.bits(8)? as u8);
            }
        }
    }
    Ok(())
}

/// BCFS: sectors of 4 KiB; a file's entry names it, gives its size and lists its sectors.
fn bcfs_files(data: &[u8]) -> Vec<(String, Vec<u8>)> {
    const SECTOR: usize = 0x1000;
    let int = |at: usize| -> Option<usize> {
        data.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let mut out = Vec::new();
    let mut at = SECTOR;
    while at + 4 <= data.len() {
        if int(at) == Some(2) {
            let name_bytes = &data[(at + 4).min(data.len())..(at + 4 + 127).min(data.len())];
            let end = name_bytes.iter().position(|&b| b == 0).unwrap_or(name_bytes.len());
            let name = String::from_utf8_lossy(&name_bytes[..end]).into_owned();
            let size = int(at + 0x8c).unwrap_or(0);
            let mut file = Vec::with_capacity(size);
            let mut k = 0;
            while let Some(block) = int(at + 0x94 + 4 * k) {
                if block == 0 || file.len() >= size {
                    break;
                }
                let start = block * SECTOR;
                if start >= data.len() {
                    break;
                }
                file.extend_from_slice(&data[start..(start + SECTOR).min(data.len())]);
                k += 1;
            }
            file.truncate(size);
            out.push((name, file));
        }
        at += SECTOR;
    }
    out
}

type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}
fn text<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(n, name).and_then(|c| c.text()).map(str::trim)
}
fn ids(s: Option<&str>) -> Vec<i64> {
    s.map(|s| s.split_whitespace().filter_map(|x| x.parse().ok()).collect()).unwrap_or_default()
}
/// The `<Property name="NAME">` of a `<Properties>` list.
fn property<'a, 'i>(props: Option<Node<'a, 'i>>, name: &str) -> Option<Node<'a, 'i>> {
    props?.children().find(|p| p.has_tag_name("Property") && p.attribute("name") == Some(name))
}
fn prop_text<'a>(props: Option<Node<'a, '_>>, name: &str, inner: &str) -> Option<&'a str> {
    property(props, name).and_then(|p| text(p, inner))
}
fn prop_on(props: Option<Node<'_, '_>>, name: &str) -> bool {
    property(props, name).is_some_and(|p| child(p, "Enable").is_some())
}
/// Elements with an `id` attribute in the list `list` under the root, by id.
fn by_id<'a, 'i>(root: Node<'a, 'i>, list: &str) -> HashMap<i64, Node<'a, 'i>> {
    child(root, list)
        .map(|l| {
            l.children()
                .filter(|c| c.is_element())
                .filter_map(|c| Some((c.attribute("id")?.parse().ok()?, c)))
                .collect()
        })
        .unwrap_or_default()
}

fn parse(xml: &str) -> Result<(Score, Skipped)> {
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() },
    )
    .context("the score inside the file can't be read")?;
    let root = doc.root_element();
    ensure!(root.has_tag_name("GPIF"), "not a Guitar Pro score");
    let mut skipped = Skipped::default();

    let head = child(root, "Score");
    let title = head.and_then(|h| text(h, "Title")).unwrap_or("").to_string();
    let artist = head.and_then(|h| text(h, "Artist")).unwrap_or("").to_string();

    let tracks_xml = by_id(root, "Tracks");
    let bars_xml = by_id(root, "Bars");
    let voices_xml = by_id(root, "Voices");
    let beats_xml = by_id(root, "Beats");
    let notes_xml = by_id(root, "Notes");
    let rhythms_xml = by_id(root, "Rhythms");
    let rhythms: HashMap<i64, Duration> = rhythms_xml.iter().map(|(&id, &r)| (id, rhythm(r))).collect();

    // master bars
    let master = child(root, "MasterBars").context("the score has no bars")?;
    let mut bars: Vec<MasterBar> = Vec::new();
    let mut bar_ids: Vec<Vec<i64>> = Vec::new();
    for mb in master.children().filter(|c| c.has_tag_name("MasterBar")) {
        let (num, den) = text(mb, "Time")
            .and_then(|t| t.split_once('/'))
            .and_then(|(a, b)| Some((a.trim().parse::<u8>().ok()?, b.trim().parse::<u8>().ok()?)))
            .unwrap_or((4, 4));
        let mut b = MasterBar::new(num.max(1), den.max(1));
        if let Some(r) = child(mb, "Repeat") {
            b.repeat_open = r.attribute("start") == Some("true");
            if r.attribute("end") == Some("true") {
                // GPIF counts the times played
                b.repeat_close = r.attribute("count").and_then(|c| c.parse::<u8>().ok()).unwrap_or(2).max(2);
            }
        }
        for e in ids(text(mb, "AlternateEndings")) {
            if (1..=8).contains(&e) {
                b.alternate |= 1 << (e - 1);
            }
        }
        if let Some(s) = child(mb, "Section") {
            let name = text(s, "Text").filter(|t| !t.is_empty()).or_else(|| text(s, "Letter")).unwrap_or("");
            b.section = Some(name.to_string()).filter(|n| !n.is_empty());
        }
        b.triplet_feel = text(mb, "TripletFeel").is_some_and(|t| t.starts_with("Triplet"));
        bars.push(b);
        bar_ids.push(ids(text(mb, "Bars")));
    }
    ensure!(!bars.is_empty(), "the score has no bars");

    // tempo: automations on the master track
    let mut tempo = 120.0f32;
    if let Some(autos) = child(root, "MasterTrack").and_then(|m| child(m, "Automations")) {
        for a in autos.children().filter(|c| c.has_tag_name("Automation")) {
            if text(a, "Type") != Some("Tempo") {
                continue;
            }
            let bpm = text(a, "Value").and_then(|v| v.split_whitespace().next()).and_then(|v| v.parse::<f32>().ok());
            let bar: usize = text(a, "Bar").and_then(|v| v.parse().ok()).unwrap_or(0);
            let (Some(bpm), true) = (bpm, bar < bars.len()) else { continue };
            let bpm = bpm.clamp(20.0, 400.0);
            if bar == 0 && bars[0].tempo.is_none() {
                tempo = bpm;
            }
            if bars[bar].tempo.is_none() {
                bars[bar].tempo = Some(bpm);
            }
        }
    }
    if bars[0].tempo == Some(tempo) {
        bars[0].tempo = None;
    }

    // tracks, in the master track's order
    let order: Vec<i64> = {
        let o = ids(child(root, "MasterTrack").and_then(|m| text(m, "Tracks")));
        if o.is_empty() {
            let mut k: Vec<i64> = tracks_xml.keys().copied().collect();
            k.sort();
            k
        } else {
            o
        }
    };
    let mut tracks = Vec::new();
    let mut drums = Vec::new();
    for (index, tid) in order.iter().enumerate() {
        let Some(&tx) = tracks_xml.get(tid) else { continue };
        let kit = drum_kit(tx);
        let Some(mut track) = track_head(tx).or_else(|| kit.as_ref().map(|_| drum_head(tx))) else { continue };
        let chords = diagrams(tx, track.strings.len());
        for (m, of_bar) in bar_ids.iter().enumerate() {
            let mut bar = Bar::default();
            if let Some(bx) = of_bar.get(index).and_then(|id| bars_xml.get(id)) {
                let voices = ids_of(text(*bx, "Voices"));
                for (k, vid) in voices.iter().enumerate() {
                    let Some(vx) = voices_xml.get(vid) else { continue };
                    let beat_ids = ids(text(*vx, "Beats"));
                    if k > 1 {
                        skipped.more_voice_beats += beat_ids.len();
                        continue;
                    }
                    let mut out = Vec::new();
                    // grace beats, waiting for the beat they lead into
                    let mut graces: Vec<(Note, Grace)> = Vec::new();
                    for bid in beat_ids {
                        let Some(&bx) = beats_xml.get(&bid) else { continue };
                        if let Some(when) = text(bx, "GraceNotes") {
                            let b = beat(bx, &rhythms, &notes_xml, &track);
                            if kit.is_some() || b.notes.is_empty() {
                                skipped.grace_notes += b.notes.len().max(1);
                                continue;
                            }
                            graces.extend(b.notes.iter().map(|n| (n.clone(), grace_of(n, b.dur, when))));
                            continue;
                        }
                        let mut b = match &kit {
                            Some(kit) => drum_beat(bx, &rhythms, &notes_xml, kit),
                            None => beat(bx, &rhythms, &notes_xml, &track),
                        };
                        // the chord named over the beat, with its diagram
                        if let Some((name, c)) = text(bx, "Chord").and_then(|id| chords.get(id.trim())) {
                            b.text = Some(name.clone());
                            b.chord = c.clone();
                        }
                        for (gn, g) in graces.drain(..) {
                            match b.notes.iter_mut().find(|n| n.string == gn.string && n.grace.is_none()) {
                                Some(n) => n.grace = Some(g),
                                None => skipped.grace_notes += 1,
                            }
                        }
                        out.push(b);
                    }
                    skipped.grace_notes += graces.len();
                    if k == 0 {
                        bar.beats = out;
                    } else if out.iter().any(|b| !b.is_rest()) {
                        // a second voice with something in it; one of rests alone is left out
                        bar.voice2 = out;
                    }
                }
            }
            if bar.beats.is_empty() {
                bar.beats = crate::edit::fill(bars[m].ticks()).into_iter().map(Beat::rest).collect();
            }
            track.bars.push(bar);
        }
        if kit.is_some() {
            drums.push(track);
        } else {
            crate::gp::fill_ties(&mut track);
            tracks.push(track);
        }
    }
    let score = Score { title, artist, tempo, bars, tracks, drums, source: None };
    Ok((score, skipped))
}

/// Voice ids of a bar; -1 marks an unused voice.
fn ids_of(s: Option<&str>) -> Vec<i64> {
    ids(s).into_iter().filter(|&v| v >= 0).collect()
}

/// How a drum track's notes name what they strike: GP7 by an index into the track's own list
/// of articulations (each with its MIDI key), GP6 by element and variation.
enum Kit {
    Articulations(Vec<u8>),
    Gp6,
}

fn is_drums(tx: Node) -> bool {
    let kind = child(tx, "InstrumentSet").and_then(|s| text(s, "Type")).unwrap_or("");
    let gp6_ref = child(tx, "Instrument").and_then(|i| i.attribute("ref")).unwrap_or("");
    // GP6 names its kits by short refs: "drmkt", "prc…"
    kind.contains("drum")
        || kind.contains("percussion")
        || gp6_ref.contains("drum")
        || gp6_ref.contains("perc")
        || gp6_ref.starts_with("drm")
        || gp6_ref.starts_with("prc")
}

fn drum_kit(tx: Node) -> Option<Kit> {
    if !is_drums(tx) {
        return None;
    }
    let keys: Vec<u8> = child(tx, "InstrumentSet")
        .and_then(|s| child(s, "Elements"))
        .map(|els| {
            els.descendants()
                .filter(|n| n.has_tag_name("Articulation"))
                .map(|a| text(a, "OutputMidiNumber").and_then(|v| v.parse::<u8>().ok()).unwrap_or(38))
                .collect()
        })
        .unwrap_or_default();
    Some(if keys.is_empty() { Kit::Gp6 } else { Kit::Articulations(keys) })
}

fn drum_head(tx: Node) -> Track {
    Track {
        name: text(tx, "Name").unwrap_or("").trim().to_string(),
        instrument: Instrument::Drums,
        stem: None,
        strings: Vec::new(),
        frets: 0,
        capo: 0,
        program: 0,
        bars: Vec::new(),
    }
}

/// GP6 drum notes: (element, variation) to the MIDI key. Elements as in alphaTab's
/// PercussionMapper; the keys of the toms and crashes checked against the same tab saved as GP4
/// and as GP6 (Enter Sandman: every count matched once toms sat a step lower and the crashes
/// swapped).
const GP6_KIT: [[u8; 3]; 17] = [
    [35, 35, 35], // kick
    [38, 38, 37], // snare: hit, rim shot, side stick
    [56, 56, 56], // cowbell low
    [56, 56, 56], // cowbell medium
    [56, 56, 56], // cowbell high
    [41, 41, 41], // tom very low
    [43, 43, 43], // tom low
    [45, 45, 45], // tom medium
    [47, 47, 47], // tom high
    [48, 48, 48], // tom very high
    [42, 46, 46], // hi-hat: closed, half, open
    [44, 44, 44], // pedal hi-hat
    [49, 49, 49], // crash
    [57, 57, 57], // crash 2
    [55, 55, 55], // splash
    [51, 51, 53], // ride: middle, edge, bell
    [52, 52, 52], // china
];

/// The beat's dynamic as a velocity (`<Dynamic>MF</Dynamic>`); `None` for forte or unmarked.
fn beat_velocity(bx: Node) -> Option<u8> {
    let level = match text(bx, "Dynamic")?.trim() {
        "PPP" => 1,
        "PP" => 2,
        "P" => 3,
        "MP" => 4,
        "MF" => 5,
        "F" => 6,
        "FF" => 7,
        "FFF" => 8,
        _ => return None,
    };
    dynamic_velocity(level)
}

fn drum_beat(bx: Node, rhythms: &HashMap<i64, Duration>, notes: &HashMap<i64, Node>, kit: &Kit) -> Beat {
    let dur = child(bx, "Rhythm")
        .and_then(|r| r.attribute("ref"))
        .and_then(|r| r.parse::<i64>().ok())
        .and_then(|r| rhythms.get(&r).copied())
        .unwrap_or(Duration::plain(4));
    let mut b = Beat::rest(dur);
    for nid in ids(text(bx, "Notes")) {
        let Some(&nx) = notes.get(&nid) else { continue };
        let props = child(nx, "Properties");
        let key = match kit {
            Kit::Articulations(keys) => text(nx, "InstrumentArticulation")
                .and_then(|v| v.parse::<usize>().ok())
                .and_then(|i| keys.get(i).copied()),
            Kit::Gp6 => {
                let e = prop_text(props, "Element", "Element").and_then(|v| v.parse::<usize>().ok());
                let v = prop_text(props, "Variation", "Variation").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
                e.and_then(|e| GP6_KIT.get(e)).map(|row| row[v.min(2)])
            }
        };
        let Some(key) = key else { continue };
        if b.notes.iter().any(|n| n.fret == key) || b.notes.len() >= 8 {
            continue;
        }
        let mut n = Note::new(b.notes.len() as u8 + 1, key);
        n.velocity = beat_velocity(bx);
        n.ghost = child(nx, "AntiAccent").is_some();
        let accent: u32 = text(nx, "Accent").and_then(|a| a.parse().ok()).unwrap_or(0);
        n.accent = accent & 0x0c != 0;
        b.notes.push(n);
    }
    b
}

/// A track's chords by id: their names and diagrams (in the track's properties, or from Guitar
/// Pro 7 on its staff's). A diagram's frets count from its base fret; its string 0 is the lowest,
/// as for notes; strings with no fret aren't played.
fn diagrams(tx: Node, n_strings: usize) -> HashMap<String, (String, Option<Chord>)> {
    let mut out = HashMap::new();
    let staff_props = child(tx, "Staves").and_then(|s| child(s, "Staff")).and_then(|s| child(s, "Properties"));
    for props in [child(tx, "Properties"), staff_props] {
        for kind in ["DiagramCollection", "ChordCollection"] {
            let Some(items) = property(props, kind).and_then(|p| child(p, "Items")) else { continue };
            for item in items.children().filter(|i| i.has_tag_name("Item")) {
                let (Some(id), Some(name)) = (item.attribute("id"), item.attribute("name")) else { continue };
                let name = name.trim();
                if name.is_empty() || out.contains_key(id) {
                    continue;
                }
                let chord = child(item, "Diagram").and_then(|d| {
                    let count: usize = d.attribute("stringCount").and_then(|v| v.parse().ok()).unwrap_or(n_strings);
                    let base: i64 = d.attribute("baseFret").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let mut frets = vec![-1i8; n_strings];
                    for f in d.children().filter(|f| f.has_tag_name("Fret")) {
                        let string: Option<usize> = f.attribute("string").and_then(|v| v.parse().ok());
                        let fret: i64 = f.attribute("fret").and_then(|v| v.parse().ok()).unwrap_or(0);
                        // our string 1 is the highest
                        let Some(k) = string.filter(|&s| s < count && count == n_strings).map(|s| n_strings - 1 - s)
                        else {
                            continue;
                        };
                        if (0..=36).contains(&(base + fret)) {
                            frets[k] = (base + fret) as i8;
                        }
                    }
                    frets.iter().any(|&f| f >= 0).then_some(Chord { frets })
                });
                out.insert(id.to_string(), (name.to_string(), chord));
            }
        }
    }
    out
}

/// The track without its bars; `None` for drums and other unpitched or stringless tracks.
fn track_head(tx: Node) -> Option<Track> {
    let name = text(tx, "Name").unwrap_or("").to_string();
    // GP7 keeps tuning and capo on the staff; GP6 on the track.
    let staff_props = child(tx, "Staves").and_then(|s| child(s, "Staff")).and_then(|s| child(s, "Properties"));
    let props = child(tx, "Properties");
    let tuning = prop_text(staff_props, "Tuning", "Pitches").or_else(|| prop_text(props, "Tuning", "Pitches"));
    let kind = child(tx, "InstrumentSet").and_then(|s| text(s, "Type")).unwrap_or("");
    let gp6_ref = child(tx, "Instrument").and_then(|i| i.attribute("ref")).unwrap_or("");
    let drums = kind.contains("drum")
        || kind.contains("percussion")
        || gp6_ref.contains("drum")
        || gp6_ref.contains("perc")
        || child(tx, "InstrumentSet").and_then(|s| text(s, "LineCount")).is_some_and(|l| l == "5" && tuning.is_none());
    let mut pitches: Vec<u8> = ids(tuning).into_iter().filter_map(|p| u8::try_from(p).ok()).collect();
    if drums || pitches.is_empty() || pitches.len() > 8 {
        return None;
    }
    // GPIF lists strings from the lowest; ours start at the highest.
    pitches.reverse();
    let capo = prop_text(staff_props, "CapoFret", "Fret")
        .or_else(|| prop_text(props, "CapoFret", "Fret"))
        .and_then(|f| f.parse::<u8>().ok())
        .unwrap_or(0)
        .min(24);
    let frets = prop_text(staff_props, "FretCount", "Number")
        .or_else(|| prop_text(props, "FretCount", "Number"))
        .and_then(|f| f.parse::<u8>().ok())
        .unwrap_or(24)
        .clamp(12, 36);
    let program = child(tx, "Sounds")
        .and_then(|s| child(s, "Sound"))
        .and_then(|s| child(s, "MIDI"))
        .and_then(|m| text(m, "Program"))
        .or_else(|| child(tx, "GeneralMidi").and_then(|g| text(g, "Program")))
        .and_then(|p| p.parse::<u8>().ok())
        .unwrap_or(if kind.contains("ass") || gp6_ref.contains("bass") { 33 } else { 27 })
        .min(127);
    let bass = kind.contains("ass")
        || gp6_ref.contains("bass")
        || (32..40).contains(&program)
        || (pitches.len() <= 5 && pitches.last().is_some_and(|&p| p < 36));
    Some(Track {
        name: name.trim().to_string(),
        instrument: if bass { Instrument::Bass } else { Instrument::Guitar },
        stem: None,
        strings: pitches,
        frets,
        capo,
        program,
        bars: Vec::new(),
    })
}

fn rhythm(r: Node) -> Duration {
    let value = match text(r, "NoteValue").unwrap_or("Quarter") {
        "Whole" => 1,
        "Half" => 2,
        "Quarter" => 4,
        "Eighth" => 8,
        "16th" => 16,
        "32nd" => 32,
        "64th" => 64,
        "128th" => 128,
        _ => 4,
    };
    let dots = child(r, "AugmentationDot")
        .and_then(|d| d.attribute("count"))
        .and_then(|c| c.parse::<u8>().ok())
        .unwrap_or(0)
        .min(2);
    let tuplet = child(r, "PrimaryTuplet").and_then(|t| {
        let n: u8 = t.attribute("num")?.parse().ok()?;
        let m: u8 = t.attribute("den")?.parse().ok()?;
        (n > 1 && m > 0 && n != m).then_some([n, m])
    });
    Duration { value, dots, tuplet }
}

fn beat(bx: Node, rhythms: &HashMap<i64, Duration>, notes: &HashMap<i64, Node>, track: &Track) -> Beat {
    let dur = child(bx, "Rhythm")
        .and_then(|r| r.attribute("ref"))
        .and_then(|r| r.parse::<i64>().ok())
        .and_then(|r| rhythms.get(&r).copied())
        .unwrap_or(Duration::plain(4));
    let mut b = Beat::rest(dur);
    b.text = text(bx, "FreeText").filter(|t| !t.is_empty()).map(str::to_string);
    let n_strings = track.strings.len() as i64;
    for nid in ids(text(bx, "Notes")) {
        let Some(&nx) = notes.get(&nid) else { continue };
        if let Some(mut n) = note(nx, n_strings) {
            n.velocity = beat_velocity(bx);
            if !b.notes.iter().any(|m| m.string == n.string) {
                b.notes.push(n);
            }
        }
    }
    // each stroke's length: Guitar Pro writes 1/2 for eighths, 1/4 for sixteenths, 1/8 for 32nds
    let tremolo = match text(bx, "Tremolo") {
        Some("1/2") => Some(8),
        Some("1/4") => Some(16),
        Some("1/8") => Some(32),
        _ => None,
    };
    for n in &mut b.notes {
        n.tremolo = tremolo;
    }
    // a strum (a "brush", its speed left to the player), or a slower rolled chord (an arpeggio)
    let brush = prop_text(child(bx, "Properties"), "Brush", "Direction").map(|d| (d, 16));
    b.stroke = brush.or(text(bx, "Arpeggio").map(|d| (d, 8))).map(|(d, value)| Stroke { up: d == "Up", value });
    // the whammy bar: as properties (Guitar Pro 7 on), or as a <Whammy> element's attributes (6)
    let bprops = child(bx, "Properties");
    if prop_on(bprops, "WhammyBar") {
        b.whammy = curve(|name| prop_text(bprops, &format!("WhammyBar{name}"), "Float").and_then(|v| v.parse().ok()));
    } else if let Some(wx) = child(bx, "Whammy") {
        b.whammy = curve(|name| wx.attribute(format!("bar{name}").as_str()).and_then(|v| v.parse().ok()));
    }
    if b.notes.is_empty() {
        b.stroke = None;
        b.whammy = None;
    }
    b.notes.sort_by_key(|n| n.string);
    b
}

/// A bend or whammy bar from its origin, middle and destination: `value("OriginValue")`,
/// `value("MiddleOffset1")` … with values where 100 is a whole tone and offsets in percent of the
/// note. `None` when it never leaves the pitch.
fn curve(value: impl Fn(&str) -> Option<f32>) -> Option<Bend> {
    let semis = |v: f32| v / 50.0;
    let origin = value("OriginValue").unwrap_or(0.0);
    let dest = value("DestinationValue").unwrap_or(origin);
    let mut points = vec![BendPoint { at: value("OriginOffset").unwrap_or(0.0) / 100.0, semitones: semis(origin) }];
    if let Some(mid) = value("MiddleValue") {
        let a = value("MiddleOffset1").unwrap_or(30.0) / 100.0;
        let b = value("MiddleOffset2").unwrap_or(60.0) / 100.0;
        points.push(BendPoint { at: a, semitones: semis(mid) });
        points.push(BendPoint { at: b.max(a), semitones: semis(mid) });
    }
    points.push(BendPoint { at: value("DestinationOffset").unwrap_or(100.0) / 100.0, semitones: semis(dest) });
    for p in &mut points {
        p.at = p.at.clamp(0.0, 1.0);
    }
    points.sort_by(|a, b| a.at.total_cmp(&b.at));
    points.iter().any(|p| p.semitones.abs() > 0.01).then_some(Bend { points })
}

/// A note of a grace beat, as the grace of the note it leads into.
fn grace_of(n: &Note, dur: Duration, when: &str) -> Grace {
    Grace {
        fret: n.fret,
        dead: n.dead,
        on_beat: when == "OnBeat",
        value: dur.value.clamp(16, 64),
        into: if n.hammer {
            GraceInto::Hammer
        } else if n.slide.is_some() {
            GraceInto::Slide
        } else if n.bend.is_some() {
            GraceInto::Bend
        } else {
            GraceInto::None
        },
    }
}

fn note(nx: Node, n_strings: i64) -> Option<Note> {
    let props = child(nx, "Properties");
    let string: i64 = prop_text(props, "String", "String")?.parse().ok()?;
    let fret: i64 = prop_text(props, "Fret", "Fret").and_then(|f| f.parse().ok()).unwrap_or(0);
    if !(0..n_strings).contains(&string) {
        return None;
    }
    let mut n = Note::new((n_strings - string) as u8, fret.clamp(0, 36) as u8);
    n.tie = child(nx, "Tie").is_some_and(|t| t.attribute("destination") == Some("true"));
    n.dead = prop_on(props, "Muted");
    n.palm_mute = prop_on(props, "PalmMuted");
    n.let_ring = child(nx, "LetRing").is_some();
    n.vibrato = child(nx, "Vibrato").is_some();
    n.ghost = child(nx, "AntiAccent").is_some();
    let accent: u32 = text(nx, "Accent").and_then(|a| a.parse().ok()).unwrap_or(0);
    n.staccato = accent & 0x01 != 0;
    n.accent = accent & 0x0c != 0;
    n.hammer = prop_on(props, "HopoOrigin");
    if let Some(f) = prop_text(props, "Slide", "Flags").and_then(|f| f.parse::<u32>().ok()) {
        n.slide = if f & 0x02 != 0 {
            Some(Slide::Legato)
        } else if f & 0x01 != 0 {
            Some(Slide::Shift)
        } else if f & 0x04 != 0 {
            Some(Slide::OutDown)
        } else if f & 0x08 != 0 {
            Some(Slide::OutUp)
        } else if f & 0x10 != 0 {
            Some(Slide::InFromBelow)
        } else if f & 0x20 != 0 {
            Some(Slide::InFromAbove)
        } else {
            None
        };
    }
    if prop_on(props, "Bended") {
        n.bend = curve(|name| prop_text(props, &format!("Bend{name}"), "Float").and_then(|v| v.parse().ok()));
    }
    if let Some(h) = prop_text(props, "HarmonicType", "HType") {
        n.harmonic = match h {
            "Natural" => Some(Harmonic::Natural),
            "Artificial" => Some(Harmonic::Artificial),
            "Pinch" => Some(Harmonic::Pinch),
            "Tap" => Some(Harmonic::Tapped),
            "Semi" => Some(Harmonic::Semi),
            _ => None,
        };
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<GPIF>
 <Score><Title><![CDATA[Song]]></Title><Artist><![CDATA[Band]]></Artist></Score>
 <MasterTrack><Tracks>0 1</Tracks>
  <Automations><Automation><Type>Tempo</Type><Bar>0</Bar><Position>0</Position><Value>96 2</Value></Automation>
   <Automation><Type>Tempo</Type><Bar>1</Bar><Position>0</Position><Value>100 2</Value></Automation></Automations>
 </MasterTrack>
 <Tracks>
  <Track id="0"><Name><![CDATA[Lead]]></Name>
   <InstrumentSet><Type>electricGuitar</Type></InstrumentSet>
   <Staves><Staff><Properties>
    <Property name="Tuning"><Pitches>40 45 50 55 59 64</Pitches></Property>
    <Property name="CapoFret"><Fret>2</Fret></Property>
    <Property name="DiagramCollection"><Items><Item id="0" name="A5"><Diagram stringCount="6" fretCount="5" baseFret="4">
     <Fret string="0" fret="1"/><Fret string="1" fret="3"/><Fret string="2" fret="3"/></Diagram></Item></Items></Property>
   </Properties></Staff></Staves>
   <Sounds><Sound><MIDI><Program>29</Program></MIDI></Sound></Sounds>
  </Track>
  <Track id="1"><Name>Drums</Name><InstrumentSet><Type>drumKit</Type></InstrumentSet></Track>
 </Tracks>
 <MasterBars>
  <MasterBar><Time>4/4</Time><Bars>0 2</Bars><Repeat start="true" end="false" count="0"/>
   <Section><Letter>A</Letter><Text>Intro</Text></Section></MasterBar>
  <MasterBar><Time>3/4</Time><Bars>1 3</Bars><Repeat start="false" end="true" count="3"/><AlternateEndings>1 2</AlternateEndings></MasterBar>
 </MasterBars>
 <Bars>
  <Bar id="0"><Voices>0 -1 -1 -1</Voices></Bar>
  <Bar id="1"><Voices>1 2 -1 -1</Voices></Bar>
 </Bars>
 <Voices>
  <Voice id="0"><Beats>0 1 5 2</Beats></Voice>
  <Voice id="1"><Beats>3</Beats></Voice>
  <Voice id="2"><Beats>4</Beats></Voice>
 </Voices>
 <Beats>
  <Beat id="0"><Rhythm ref="0"/><Notes>0 1</Notes><FreeText>riff</FreeText><Properties><Property name="Brush"><Direction>Up</Direction></Property><Property name="WhammyBar"><Enable/></Property><Property name="WhammyBarDestinationValue"><Float>-100</Float></Property></Properties></Beat>
  <Beat id="1"><Rhythm ref="1"/><Notes>2</Notes><Chord>0</Chord></Beat>
  <Beat id="2"><Rhythm ref="2"/><Notes>3</Notes><Tremolo>1/4</Tremolo></Beat>
  <Beat id="3"><Rhythm ref="3"/></Beat>
  <Beat id="4"><Rhythm ref="3"/><Notes>5</Notes></Beat>
  <Beat id="5"><GraceNotes>BeforeBeat</GraceNotes><Rhythm ref="4"/><Notes>4</Notes></Beat>
 </Beats>
 <Notes>
  <Note id="0"><Properties><Property name="String"><String>0</String></Property><Property name="Fret"><Fret>3</Fret></Property>
   <Property name="PalmMuted"><Enable/></Property><Property name="HopoOrigin"><Enable/></Property></Properties></Note>
  <Note id="1"><Accent>8</Accent><Properties><Property name="String"><String>5</String></Property><Property name="Fret"><Fret>0</Fret></Property>
   <Property name="Bended"><Enable/></Property><Property name="BendDestinationValue"><Float>100</Float></Property>
   <Property name="BendDestinationOffset"><Float>50</Float></Property></Properties></Note>
  <Note id="2"><Tie origin="false" destination="true"/><Properties><Property name="String"><String>0</String></Property><Property name="Fret"><Fret>0</Fret></Property></Properties></Note>
  <Note id="3"><Vibrato>Slight</Vibrato><Properties><Property name="String"><String>1</String></Property><Property name="Fret"><Fret>5</Fret></Property>
   <Property name="Slide"><Flags>2</Flags></Property><Property name="HarmonicType"><HType>Natural</HType></Property></Properties></Note>
  <Note id="4"><Properties><Property name="String"><String>1</String></Property><Property name="Fret"><Fret>3</Fret></Property>
   <Property name="HopoOrigin"><Enable/></Property></Properties></Note>
  <Note id="5"><Properties><Property name="String"><String>3</String></Property><Property name="Fret"><Fret>2</Fret></Property></Properties></Note>
 </Notes>
 <Rhythms>
  <Rhythm id="0"><NoteValue>Quarter</NoteValue></Rhythm>
  <Rhythm id="1"><NoteValue>Half</NoteValue></Rhythm>
  <Rhythm id="2"><NoteValue>Eighth</NoteValue><AugmentationDot count="1"/></Rhythm>
  <Rhythm id="3"><NoteValue>Half</NoteValue><AugmentationDot count="1"/></Rhythm>
  <Rhythm id="4"><NoteValue>16th</NoteValue></Rhythm>
 </Rhythms>
</GPIF>"#;

    #[test]
    fn reads_gpif() {
        let (s, skipped) = parse(XML).unwrap();
        assert_eq!((s.title.as_str(), s.artist.as_str(), s.tempo), ("Song", "Band", 96.0));
        assert_eq!(s.drums.len(), 1);
        assert_eq!(skipped.more_voice_beats, 0);
        // the second voice of bar 2: a dotted half on the D string (GPIF string 3, from the low E)
        let v2 = &s.tracks[0].bars[1].voice2;
        assert_eq!(v2.len(), 1);
        assert_eq!(
            (v2[0].notes[0].string, v2[0].notes[0].fret, v2[0].dur),
            (3, 2, Duration { value: 2, dots: 1, tuplet: None })
        );
        assert!(s.tracks[0].bars[0].voice2.is_empty());
        assert_eq!(s.bars.len(), 2);
        assert!(s.bars[0].repeat_open);
        assert_eq!(s.bars[0].section.as_deref(), Some("Intro"));
        assert_eq!((s.bars[1].num, s.bars[1].den, s.bars[1].repeat_close, s.bars[1].alternate), (3, 4, 3, 0b11));
        assert_eq!(s.bars[1].tempo, Some(100.0));
        let t = &s.tracks[0];
        assert_eq!((t.name.as_str(), t.capo, t.program, t.instrument), ("Lead", 2, 29, Instrument::Guitar));
        assert_eq!(t.strings, vec![64, 59, 55, 50, 45, 40]);
        let b0 = &t.bars[0].beats;
        assert_eq!(b0.len(), 3);
        assert_eq!(b0[0].text.as_deref(), Some("riff"));
        assert_eq!((b0[0].stroke, b0[1].stroke), (Some(Stroke::up()), None));
        let dive = Bend { points: vec![BendPoint { at: 0.0, semitones: 0.0 }, BendPoint { at: 1.0, semitones: -2.0 }] };
        assert_eq!((b0[0].whammy.clone(), b0[1].whammy.clone()), (Some(dive), None));
        // the power chord at the fifth fret, from the low E up; the rest not played
        assert_eq!(b0[1].text.as_deref(), Some("A5"));
        assert_eq!(b0[1].chord, Some(Chord { frets: vec![-1, -1, -1, 7, 7, 5] }));
        // GPIF string 0 is the low E: our string 6
        let low = b0[0].notes.iter().find(|n| n.string == 6).unwrap();
        assert!(low.palm_mute && low.hammer && low.fret == 3);
        let high = b0[0].notes.iter().find(|n| n.string == 1).unwrap();
        assert!(high.accent);
        assert_eq!(high.bend.as_ref().unwrap().peak(), 2.0);
        // the tie takes the fret it holds
        assert!(b0[1].notes[0].tie && b0[1].notes[0].fret == 3);
        assert_eq!(b0[2].dur, Duration::dotted(8));
        let n = &b0[2].notes[0];
        assert_eq!(
            (n.string, n.fret, n.slide, n.harmonic, n.vibrato),
            (5, 5, Some(Slide::Legato), Some(Harmonic::Natural), true)
        );
        // the grace beat before it is folded into it, taking no time of its own
        assert_eq!(n.grace, Some(Grace { into: GraceInto::Hammer, value: 16, ..Grace::new(3) }));
        assert_eq!((n.tremolo, skipped.grace_notes), (Some(16), 0));
        assert_eq!(t.bars[1].beats[0].dur, Duration::dotted(2));
    }

    #[test]
    fn decompresses_bcfz() {
        // Literals "abc" (00 + size 3 reversed = 11, then 8 bits each), then a copy: flag 1, word
        // size 2 (0010), offset 3 reversed (11), size 3 reversed (11).
        let mut bits = String::new();
        bits += "0";
        bits += "11";
        for c in b"abc" {
            bits += &format!("{c:08b}");
        }
        bits += "1";
        bits += "0010";
        bits += "11";
        bits += "11";
        while !bits.len().is_multiple_of(8) {
            bits.push('0');
        }
        let mut data = 6u32.to_le_bytes().to_vec();
        data.extend(bits.as_bytes().chunks(8).map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap()));
        assert_eq!(decompress(&data).unwrap(), b"abcabc");
    }
}
