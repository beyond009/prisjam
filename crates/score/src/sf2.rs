//! SoundFont 2 files taken apart, so one sound can be had without the rest: the preset table
//! (`pdta`, small, at the end of the file) lists every sound and the samples it plays; a subset
//! file is built from that table and just those samples. With HTTP range requests this downloads
//! one drum kit or guitar out of a large font. The same as tools/soundfont/subset.py.

use anyhow::{bail, ensure, Context, Result};

/// Where the parts of a font file are, from its first few kilobytes.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Layout {
    /// The INFO list's payload (after "INFO").
    pub info: Vec<u8>,
    /// Byte offset and length of the sample data (the `smpl` chunk's payload).
    pub smpl: (u64, u64),
    /// Byte offset and length of the preset table (the pdta list's payload, after "pdta").
    pub pdta: (u64, u64),
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

impl Layout {
    /// Reads the layout from the start of the file: `head` must reach past the sample chunk's
    /// header (a few kilobytes do).
    pub fn read(head: &[u8]) -> Result<Layout> {
        ensure!(head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"sfbk", "not a SoundFont");
        let mut at = 12usize;
        let mut info = None;
        loop {
            ensure!(at + 12 <= head.len(), "the start of the font is too short to find its parts");
            let id = &head[at..at + 4];
            let size = u32_at(head, at + 4) as usize;
            ensure!(id == b"LIST", "unexpected chunk in the font");
            let kind = &head[at + 8..at + 12];
            if kind == b"INFO" {
                ensure!(at + 8 + size <= head.len(), "the start of the font is too short for its INFO");
                info = Some(head[at + 12..at + 8 + size].to_vec());
            } else if kind == b"sdta" {
                // the sample chunk comes first in the list
                ensure!(at + 20 <= head.len() && &head[at + 12..at + 16] == b"smpl", "no samples in the font");
                let smpl = ((at + 20) as u64, u32_at(head, at + 16) as u64);
                let pdta_list = (at + 8 + size + (size & 1)) as u64;
                let info = info.context("the font has no INFO before its samples")?;
                // the preset table's own length is in its header, which the caller fetches with it
                return Ok(Layout { info, smpl, pdta: (pdta_list + 12, 0) });
            }
            at += 8 + size + (size & 1);
        }
    }
}

const PHDR: usize = 38;
const BAG: usize = 4;
const MOD: usize = 10;
const GEN: usize = 4;
const INST: usize = 22;
const SHDR: usize = 46;
/// Generators: the instrument of a preset zone, the sample of an instrument zone.
const GEN_INSTRUMENT: u16 = 41;
const GEN_SAMPLE: u16 = 53;

/// The preset table, split into its records.
#[derive(Debug, Clone)]
pub struct Table {
    phdr: Vec<u8>,
    pbag: Vec<u8>,
    pmod: Vec<u8>,
    pgen: Vec<u8>,
    inst: Vec<u8>,
    ibag: Vec<u8>,
    imod: Vec<u8>,
    igen: Vec<u8>,
    shdr: Vec<u8>,
}

/// A sound of the font, and how many bytes of samples it needs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sound {
    pub bank: u16,
    pub preset: u8,
    pub name: String,
    pub bytes: u64,
}

fn name(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    b[..end].iter().map(|&c| c as char).collect::<String>().trim().to_string()
}

impl Table {
    /// The preset table from the pdta list's payload (after "pdta").
    pub fn read(pdta: &[u8]) -> Result<Table> {
        let mut parts: [Option<Vec<u8>>; 9] = Default::default();
        let ids = [b"phdr", b"pbag", b"pmod", b"pgen", b"inst", b"ibag", b"imod", b"igen", b"shdr"];
        let mut at = 0;
        while at + 8 <= pdta.len() {
            let size = u32_at(pdta, at + 4) as usize;
            ensure!(at + 8 + size <= pdta.len(), "the preset table is cut short");
            if let Some(k) = ids.iter().position(|id| &pdta[at..at + 4] == *id) {
                parts[k] = Some(pdta[at + 8..at + 8 + size].to_vec());
            }
            at += 8 + size + (size & 1);
        }
        let mut get = |k: usize| {
            parts[k].take().with_context(|| format!("the preset table has no {}", String::from_utf8_lossy(ids[k])))
        };
        let t = Table {
            phdr: get(0)?,
            pbag: get(1)?,
            pmod: get(2)?,
            pgen: get(3)?,
            inst: get(4)?,
            ibag: get(5)?,
            imod: get(6)?,
            igen: get(7)?,
            shdr: get(8)?,
        };
        for (b, size) in [(&t.phdr, PHDR), (&t.pbag, BAG), (&t.inst, INST), (&t.ibag, BAG), (&t.shdr, SHDR)] {
            ensure!(b.len() >= 2 * size && b.len() % size == 0, "the preset table is malformed");
        }
        Ok(t)
    }

    fn n_presets(&self) -> usize {
        self.phdr.len() / PHDR - 1
    }
    fn preset_bags(&self, p: usize) -> std::ops::Range<usize> {
        u16_at(&self.phdr, p * PHDR + 24) as usize..u16_at(&self.phdr, (p + 1) * PHDR + 24) as usize
    }
    fn inst_bags(&self, i: usize) -> std::ops::Range<usize> {
        u16_at(&self.inst, i * INST + 20) as usize..u16_at(&self.inst, (i + 1) * INST + 20) as usize
    }
    fn gens(bags: &[u8], b: usize) -> std::ops::Range<usize> {
        u16_at(bags, b * BAG) as usize..u16_at(bags, (b + 1) * BAG) as usize
    }
    fn mods(bags: &[u8], b: usize) -> std::ops::Range<usize> {
        u16_at(bags, b * BAG + 2) as usize..u16_at(bags, (b + 1) * BAG + 2) as usize
    }
    fn gen(gens: &[u8], g: usize) -> (u16, u16) {
        (u16_at(gens, g * GEN), u16_at(gens, g * GEN + 2))
    }
    /// A sample's (start, end) in sample frames, its link and type.
    fn sample(&self, s: usize) -> (u32, u32, u16, u16) {
        let r = s * SHDR;
        (u32_at(&self.shdr, r + 20), u32_at(&self.shdr, r + 24), u16_at(&self.shdr, r + 42), u16_at(&self.shdr, r + 44))
    }

    fn find(&self, bank: u16, preset: u8) -> Option<usize> {
        (0..self.n_presets())
            .find(|&p| u16_at(&self.phdr, p * PHDR + 22) == bank && u16_at(&self.phdr, p * PHDR + 20) == preset as u16)
    }

    /// The instruments and samples a preset uses (with stereo partners), in first use order.
    fn uses(&self, p: usize) -> (Vec<usize>, Vec<usize>) {
        let mut insts = Vec::new();
        for b in self.preset_bags(p) {
            for g in Self::gens(&self.pbag, b) {
                let (op, amt) = Self::gen(&self.pgen, g);
                if op == GEN_INSTRUMENT && !insts.contains(&(amt as usize)) {
                    insts.push(amt as usize);
                }
            }
        }
        let n_samples = self.shdr.len() / SHDR - 1;
        let mut samples = Vec::new();
        for &i in &insts {
            for b in self.inst_bags(i) {
                for g in Self::gens(&self.ibag, b) {
                    let (op, amt) = Self::gen(&self.igen, g);
                    if op == GEN_SAMPLE && (amt as usize) < n_samples && !samples.contains(&(amt as usize)) {
                        samples.push(amt as usize);
                    }
                }
            }
        }
        let mut k = 0;
        while k < samples.len() {
            let (_, _, link, kind) = self.sample(samples[k]);
            // right, left: their partner plays with them
            if matches!(kind, 2 | 4) && (link as usize) < n_samples && !samples.contains(&(link as usize)) {
                samples.push(link as usize);
            }
            k += 1;
        }
        (insts, samples)
    }

    /// Every sound in the font, drum kits (bank 128) last.
    pub fn sounds(&self) -> Vec<Sound> {
        let mut out: Vec<Sound> = (0..self.n_presets())
            .map(|p| {
                let (_, samples) = self.uses(p);
                let bytes =
                    samples.iter().map(|&s| self.sample(s)).map(|(a, b, _, _)| 2 * (b.saturating_sub(a)) as u64).sum();
                Sound {
                    bank: u16_at(&self.phdr, p * PHDR + 22),
                    preset: u16_at(&self.phdr, p * PHDR + 20) as u8,
                    name: name(&self.phdr[p * PHDR..p * PHDR + 20]),
                    bytes,
                }
            })
            .collect();
        out.sort_by_key(|s| (s.bank, s.preset));
        out
    }

    /// The byte ranges of the sample data (relative to its start) that these presets need,
    /// sorted and merged where they touch.
    pub fn ranges(&self, presets: &[(u16, u8)]) -> Result<Vec<(u64, u64)>> {
        let mut r: Vec<(u64, u64)> = Vec::new();
        for &(bank, preset) in presets {
            let p = self.find(bank, preset).with_context(|| format!("no sound {bank}:{preset} in the font"))?;
            for s in self.uses(p).1 {
                let (a, b, _, _) = self.sample(s);
                r.push((2 * a as u64, 2 * b as u64));
            }
        }
        r.sort();
        let mut merged: Vec<(u64, u64)> = Vec::new();
        for (a, b) in r {
            match merged.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        Ok(merged)
    }

    /// A font of just these presets. `data(start, end)` gives the bytes of the sample data in
    /// that range; it is asked only for ranges inside those `ranges` returned.
    pub fn subset(
        &self,
        info: &[u8],
        presets: &[(u16, u8)],
        mut data: impl FnMut(u64, u64) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let found: Vec<usize> = presets
            .iter()
            .map(|&(b, p)| self.find(b, p).with_context(|| format!("no sound {b}:{p} in the font")))
            .collect::<Result<_>>()?;
        let mut insts: Vec<usize> = Vec::new();
        let mut samples: Vec<usize> = Vec::new();
        for &p in &found {
            let (i, s) = self.uses(p);
            insts.extend(i.into_iter().filter(|x| !insts.contains(x)).collect::<Vec<_>>());
            samples.extend(s.into_iter().filter(|x| !samples.contains(x)).collect::<Vec<_>>());
        }
        let inst_map = |old: usize| insts.iter().position(|&x| x == old).unwrap();
        let smp_map = |old: usize| samples.iter().position(|&x| x == old);

        // samples, each followed by 46 zero frames as the format asks
        let mut smpl = Vec::new();
        let mut shdr = Vec::new();
        for &s in &samples {
            let r = &self.shdr[s * SHDR..(s + 1) * SHDR];
            let (start, end, link, _) = self.sample(s);
            let bytes = data(2 * start as u64, 2 * end as u64)?;
            ensure!(bytes.len() as u64 == 2 * (end - start) as u64, "a sample arrived incomplete");
            let base = (smpl.len() / 2) as u32;
            smpl.extend_from_slice(&bytes);
            smpl.extend_from_slice(&[0u8; 92]);
            let mut rec = r.to_vec();
            let loop_s = u32_at(r, 28).saturating_sub(start);
            let loop_e = u32_at(r, 32).saturating_sub(start);
            rec[20..24].copy_from_slice(&base.to_le_bytes());
            rec[24..28].copy_from_slice(&(base + end - start).to_le_bytes());
            rec[28..32].copy_from_slice(&(base + loop_s).to_le_bytes());
            rec[32..36].copy_from_slice(&(base + loop_e).to_le_bytes());
            rec[42..44].copy_from_slice(&(smp_map(link as usize).unwrap_or(0) as u16).to_le_bytes());
            shdr.extend(rec);
        }
        let mut eos = vec![0u8; SHDR];
        eos[..3].copy_from_slice(b"EOS");
        shdr.extend(eos);

        // instruments and their zones
        let (mut inst, mut ibag, mut imod, mut igen) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for &i in &insts {
            inst.extend_from_slice(&self.inst[i * INST..i * INST + 20]);
            inst.extend_from_slice(&((ibag.len() / BAG) as u16).to_le_bytes());
            for b in self.inst_bags(i) {
                ibag.extend_from_slice(&((igen.len() / GEN) as u16).to_le_bytes());
                ibag.extend_from_slice(&((imod.len() / MOD) as u16).to_le_bytes());
                for m in Self::mods(&self.ibag, b) {
                    imod.extend_from_slice(&self.imod[m * MOD..(m + 1) * MOD]);
                }
                for g in Self::gens(&self.ibag, b) {
                    let (op, amt) = Self::gen(&self.igen, g);
                    let amt = if op == GEN_SAMPLE { smp_map(amt as usize).unwrap_or(0) as u16 } else { amt };
                    igen.extend_from_slice(&op.to_le_bytes());
                    igen.extend_from_slice(&amt.to_le_bytes());
                }
            }
        }
        let mut eoi = vec![0u8; 20];
        eoi[..3].copy_from_slice(b"EOI");
        inst.extend(eoi);
        inst.extend_from_slice(&((ibag.len() / BAG) as u16).to_le_bytes());
        ibag.extend_from_slice(&((igen.len() / GEN) as u16).to_le_bytes());
        ibag.extend_from_slice(&((imod.len() / MOD) as u16).to_le_bytes());
        imod.extend([0u8; MOD]);
        igen.extend([0u8; GEN]);

        // presets and their zones
        let (mut phdr, mut pbag, mut pmod, mut pgen) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for &p in &found {
            let r = &self.phdr[p * PHDR..(p + 1) * PHDR];
            phdr.extend_from_slice(&r[..24]);
            phdr.extend_from_slice(&((pbag.len() / BAG) as u16).to_le_bytes());
            phdr.extend_from_slice(&r[26..]);
            for b in self.preset_bags(p) {
                pbag.extend_from_slice(&((pgen.len() / GEN) as u16).to_le_bytes());
                pbag.extend_from_slice(&((pmod.len() / MOD) as u16).to_le_bytes());
                for m in Self::mods(&self.pbag, b) {
                    pmod.extend_from_slice(&self.pmod[m * MOD..(m + 1) * MOD]);
                }
                for g in Self::gens(&self.pbag, b) {
                    let (op, amt) = Self::gen(&self.pgen, g);
                    let amt = if op == GEN_INSTRUMENT { inst_map(amt as usize) as u16 } else { amt };
                    pgen.extend_from_slice(&op.to_le_bytes());
                    pgen.extend_from_slice(&amt.to_le_bytes());
                }
            }
        }
        let mut eop = vec![0u8; PHDR];
        eop[..3].copy_from_slice(b"EOP");
        eop[24..26].copy_from_slice(&((pbag.len() / BAG) as u16).to_le_bytes());
        phdr.extend(eop);
        pbag.extend_from_slice(&((pgen.len() / GEN) as u16).to_le_bytes());
        pbag.extend_from_slice(&((pmod.len() / MOD) as u16).to_le_bytes());
        pmod.extend([0u8; MOD]);
        pgen.extend([0u8; GEN]);

        fn chunk(out: &mut Vec<u8>, id: &[u8], payload: &[u8]) {
            out.extend_from_slice(id);
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(payload);
            if payload.len() & 1 == 1 {
                out.push(0);
            }
        }
        let mut pdta = b"pdta".to_vec();
        for (id, p) in [
            (b"phdr", &phdr),
            (b"pbag", &pbag),
            (b"pmod", &pmod),
            (b"pgen", &pgen),
            (b"inst", &inst),
            (b"ibag", &ibag),
            (b"imod", &imod),
            (b"igen", &igen),
            (b"shdr", &shdr),
        ] {
            chunk(&mut pdta, id, p);
        }
        let mut sdta = b"sdta".to_vec();
        chunk(&mut sdta, b"smpl", &smpl);
        let mut info_list = b"INFO".to_vec();
        info_list.extend_from_slice(info);
        let mut body = b"sfbk".to_vec();
        chunk(&mut body, b"LIST", &info_list);
        chunk(&mut body, b"LIST", &sdta);
        chunk(&mut body, b"LIST", &pdta);
        let mut out = Vec::with_capacity(body.len() + 8);
        chunk(&mut out, b"RIFF", &body);
        Ok(out)
    }
}

/// The whole font in memory taken apart: its layout and preset table.
pub fn open(bytes: &[u8]) -> Result<(Layout, Table)> {
    let mut l = Layout::read(bytes)?;
    let at = l.pdta.0 as usize;
    if at < 12 || at > bytes.len() {
        bail!("the font is cut short");
    }
    let size = u32_at(bytes, at - 8) as usize;
    ensure!(&bytes[at - 4..at] == b"pdta" && at - 4 + size <= bytes.len(), "the font's preset table is cut short");
    l.pdta.1 = size as u64 - 4;
    let t = Table::read(&bytes[at..at - 4 + size])?;
    Ok((l, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built_in() -> Option<Vec<u8>> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/sounds/basic.sf2")).ok()
    }

    #[test]
    fn one_sound_cut_out_of_a_font_plays() {
        let Some(bytes) = built_in() else { return };
        let (layout, table) = open(&bytes).unwrap();
        let sounds = table.sounds();
        assert!(sounds.iter().any(|s| s.bank == 128 && s.preset == 0 && s.bytes > 100_000), "{sounds:?}");
        // the start of the file is enough to find the parts
        assert_eq!(Layout::read(&bytes[..4096]).unwrap().smpl, layout.smpl);

        let ranges = table.ranges(&[(0, 33)]).unwrap();
        let smpl = layout.smpl.0 as usize;
        let mut asked = 0u64;
        let out = table
            .subset(&layout.info, &[(0, 33)], |a, b| {
                assert!(ranges.iter().any(|&(x, y)| x <= a && b <= y), "asked outside the ranges");
                asked += b - a;
                Ok(bytes[smpl + a as usize..smpl + b as usize].to_vec())
            })
            .unwrap();
        assert!(out.len() < bytes.len() / 4, "{} of {}", out.len(), bytes.len());
        let (_, small) = open(&out).unwrap();
        assert_eq!(small.sounds().iter().map(|s| (s.bank, s.preset)).collect::<Vec<_>>(), [(0, 33)]);
        assert_eq!(small.sounds()[0].bytes, asked);

        // and rustysynth plays it
        let font = crate::sound::load(&out).unwrap();
        assert_eq!(crate::sound::presets(&font).len(), 1);
    }
}
