//! Reads every Guitar Pro file (GP3-5, .gpx, .gp) under $PRISJAM_GP_DIR (default data/rock/tabs, not in git) and
//! writes it back as GP5: each must read, and the GP5 copy must read back to the same score.

#[test]
#[ignore]
fn corpus() {
    let dir = std::env::var("PRISJAM_GP_DIR")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/rock/tabs").into());
    let mut paths: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    let (mut ok, mut failed) = (0, Vec::new());
    // per track: file, track name, notes, fret sum, ticks of voice 1 (to compare with another reader)
    let mut summary = String::new();
    for p in paths {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !["gp3", "gp4", "gp5", "gpx", "gp"].contains(&ext.as_str()) {
            continue;
        }
        let bytes = std::fs::read(&p).unwrap();
        match score::read(&bytes) {
            Ok((s, skipped)) => {
                let notes: usize =
                    s.tracks.iter().flat_map(|t| &t.bars).flat_map(|b| &b.beats).map(|b| b.notes.len()).sum();
                for t in &s.tracks {
                    let beats = t.bars.iter().flat_map(|b| &b.beats);
                    let notes: Vec<_> = beats.clone().flat_map(|b| &b.notes).collect();
                    let frets: u32 = notes.iter().map(|n| n.fret as u32).sum();
                    let ticks: u32 = beats.map(|b| b.dur.ticks()).sum();
                    summary += &format!(
                        "{}\t{}\t{}\t{}\t{}\n",
                        p.file_name().unwrap().to_string_lossy(),
                        t.name,
                        notes.len(),
                        frets,
                        ticks
                    );
                }
                let (back, _) = score::gp::read(&score::gp::write(&s)).unwrap();
                // GP5 keeps text in Latin-1: a section named in another script comes back renamed
                let foreign =
                    |b: &score::MasterBar| b.section.as_ref().is_some_and(|n| n.chars().any(|c| c as u32 > 0xff));
                let same = back.bars.len() == s.bars.len()
                    && s.bars.iter().zip(&back.bars).all(|(a, b)| {
                        if foreign(a) {
                            score::MasterBar { section: None, ..a.clone() }
                                == score::MasterBar { section: None, ..b.clone() }
                        } else {
                            a == b
                        }
                    })
                    && back.tracks.len() == s.tracks.len();
                println!(
                    "ok   {:<60} bars {:4} tracks {} notes {:5} {:?}{}",
                    p.file_name().unwrap().to_string_lossy(),
                    s.bars.len(),
                    s.tracks.len(),
                    notes,
                    skipped,
                    if same { "" } else { "  ROUND TRIP DIFFERS" }
                );
                if !same {
                    for (m, (a, b)) in s.bars.iter().zip(&back.bars).enumerate().filter(|(_, (a, b))| a != b).take(2) {
                        println!("     bar {}: {a:?}\n     back: {b:?}", m + 1);
                    }
                    failed.push(p.clone());
                }
                ok += 1;
            }
            Err(e) => {
                println!("FAIL {:<60} {e:#}", p.file_name().unwrap().to_string_lossy());
                failed.push(p);
            }
        }
    }
    if let Ok(out) = std::env::var("PRISJAM_GP_SUMMARY") {
        std::fs::write(out, summary).unwrap();
    }
    println!("{ok} read, {} failed", failed.len());
    assert!(failed.is_empty());
}
