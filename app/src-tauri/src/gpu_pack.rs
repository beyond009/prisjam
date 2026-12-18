//! The CUDA pack: what it takes to run models on an NVIDIA GPU on Windows, downloaded on request
//! because it is about 1 GB (the installer has only DirectML, which works on any DirectX 12 GPU).
//!
//! It holds ONNX Runtime's CUDA provider, from the same pyke build of ONNX Runtime that `ort`
//! links into the app (so the two always match), and NVIDIA's CUDA 13 runtime, cuBLAS, cuFFT and
//! cuDNN 9, from NVIDIA's own wheels on PyPI. Every file is checked against a pinned SHA-256.
//!
//! NVIDIA's libraries stay in `<local app data>/cuda` (not the roaming profile); infer::set_cuda_libraries points at them. The
//! provider is copied next to the executable as well, the only place ONNX Runtime looks for it.
//! Updating `ort` changes the provider: update ORT_ARCHIVE from ort-sys's build/download/dist.tsv
//! and bump VERSION, and an installed pack then shows as outdated.

use crate::models::{self, Source};
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The pack's progress events and cancel key use this id, like a model's.
pub const ID: &str = "cuda-pack";

/// Written to pack.json once everything is in place.
const VERSION: &str = "ort-1.31.0+cuda-13.5+cudnn-9.29";

struct Part {
    /// The file name, and the path under https://files.pythonhosted.org/packages/ for a wheel.
    name: &'static str,
    path: &'static str,
    size: u64,
    sha256: &'static str,
}

/// pyke's ONNX Runtime 1.31 for x86_64 Windows with CUDA 13 and DirectML (ort-sys 2.0.0-rc.15).
const ORT_ARCHIVE: Part = Part {
    name: "x86_64-pc-windows-msvc+cuda13,tensorrt,nvrtx,directml.tar.lzma2",
    path: "https://cdn.pyke.io/0/pyke:ort-rs/ms@1.31.0/x86_64-pc-windows-msvc+cuda13,tensorrt,nvrtx,directml.tar.lzma2",
    size: 89_325_556,
    sha256: "3a0095001aa415a0cb7a56f847bd85764fccd8f20147abedc18994893a49776d",
};

/// From the archive: the CUDA provider and the bridge it loads through.
const ORT_DLLS: [&str; 2] = ["onnxruntime_providers_shared.dll", "onnxruntime_providers_cuda.dll"];

const WHEELS: [Part; 4] = [
    Part {
        name: "nvidia_cuda_runtime-13.5.76-py3-none-win_amd64.whl",
        path: "37/8c/a1a67a5279c74ee8c81645b7525f20fe9a7470015d5af6c6a0146a9b6977",
        size: 2_799_982,
        sha256: "424d690b162ede9cfca058fb9f48a195d34cd67a424040a75fceb467b5caf9c8",
    },
    Part {
        name: "nvidia_cublas-13.11.0.59-py3-none-win_amd64.whl",
        path: "a9/c8/1cffcc871945b15f841dc38b0667cc9c47581e355765f6a334e5718bdf5f",
        size: 382_714_188,
        sha256: "d588500dea1bbb55139862456cfb9d869c984ffd408a28f04351a47f19eec3b0",
    },
    Part {
        name: "nvidia_cufft-12.5.0.65-py3-none-win_amd64.whl",
        path: "29/cc/bcf51cdb1086e551c63af58ec0cd2d2bdf97c1e7319f7f751ef7cd028375",
        size: 165_610_015,
        sha256: "4c14de5c90208d5d50c1e2edaa2be6777d9bc7938974a55add94606c0ce20ef7",
    },
    Part {
        name: "nvidia_cudnn_cu13-9.29.0.40-py3-none-win_amd64.whl",
        path: "72/1f/be49a32a69014d8fb1d11542928deb9bb23c187c8164a3b4d091d33986a4",
        size: 408_467_699,
        sha256: "62d58751d449331dd064c94935a8c89b39c8812b27c10b793e1c457f7a87b0c5",
    },
];

/// DLLs in the wheels the CUDA provider never loads.
const UNNEEDED: [&str; 2] = ["nvblas64_13.dll", "cufftw64_12.dll"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PackState {
    Missing,
    Installed,
    /// Installed for another version of the app: download it again.
    Outdated,
    /// Removed, but its files were in use: they go at the next start.
    Removing,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuStatus {
    /// Windows with an NVIDIA driver: the pack can be offered.
    pub nvidia: bool,
    pub pack: PackState,
    /// What a download fetches, in bytes.
    pub size: u64,
    /// Where `Auto` runs models now, and the accelerators that failed in this run of the app.
    pub auto_device: infer::Device,
    pub failed: Vec<infer::Device>,
    /// A download is running (set by the command, which knows).
    pub downloading: bool,
}

/// The pack's folder in the app's data.
pub fn dir(data: &Path) -> PathBuf {
    data.join("cuda")
}

fn exe_dir() -> Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().context("the app has no folder")?.to_path_buf())
}

/// An NVIDIA display driver is installed (it brings nvcuda.dll).
fn nvidia_driver() -> bool {
    cfg!(windows)
        && std::env::var_os("SystemRoot").is_some_and(|r| Path::new(&r).join("System32").join("nvcuda.dll").is_file())
}

fn state(dir: &Path) -> PackState {
    if dir.join("removing").exists() {
        return PackState::Removing;
    }
    match std::fs::read_to_string(dir.join("pack.json")) {
        Err(_) => PackState::Missing,
        Ok(s) if serde_json::from_str::<serde_json::Value>(&s).is_ok_and(|v| v["version"] == VERSION) => {
            PackState::Installed
        }
        Ok(_) => PackState::Outdated,
    }
}

pub fn status(data: &Path) -> GpuStatus {
    let failed = [infer::Device::Cuda, infer::Device::DirectMl, infer::Device::CoremlGpu]
        .into_iter()
        .filter(|d| infer::is_broken(*d))
        .collect();
    GpuStatus {
        nvidia: nvidia_driver(),
        pack: state(&dir(data)),
        size: ORT_ARCHIVE.size + WHEELS.iter().map(|w| w.size).sum::<u64>(),
        auto_device: infer::Device::Auto.resolve(),
        failed,
        downloading: false,
    }
}

/// At start: finishes a removal, and makes an installed pack available to infer. The provider is
/// copied next to the executable again if it is missing there (the app was reinstalled elsewhere).
pub fn activate(data: &Path) {
    let dir = dir(data);
    if dir.join("removing").exists() {
        let _ = std::fs::remove_dir_all(&dir);
        if let Ok(exe) = exe_dir() {
            for f in ORT_DLLS {
                let _ = std::fs::remove_file(exe.join(f));
            }
        }
        return;
    }
    if !cfg!(windows) || state(&dir) != PackState::Installed {
        return;
    }
    match place_provider(&dir) {
        Ok(()) => infer::set_cuda_libraries(Some(dir.join("lib"))),
        Err(e) => eprintln!("CUDA pack not used: {e:#}"),
    }
}

/// Copies the provider from the pack next to the executable, unless the same file is there.
fn place_provider(dir: &Path) -> Result<()> {
    let exe = exe_dir()?;
    for f in ORT_DLLS {
        let (src, dst) = (dir.join("ort").join(f), exe.join(f));
        let same = || -> Result<bool> {
            Ok(dst.is_file()
                && std::fs::metadata(&src)?.len() == std::fs::metadata(&dst)?.len()
                && models::sha256_file(&src)? == models::sha256_file(&dst)?)
        };
        if same()? {
            continue;
        }
        let part = exe.join(format!("{f}.part"));
        std::fs::copy(&src, &part).and_then(|_| std::fs::rename(&part, &dst)).with_context(|| {
            let _ = std::fs::remove_file(&part);
            format!(
                "Prisjam can't add files to {}, where it is installed. To use the CUDA pack, install Prisjam with its setup .exe, which installs it for you alone",
                exe.display()
            )
        })?;
    }
    Ok(())
}

/// Addresses for a part, in the order to try them. The wheels have PyPI's mirrors; pyke's archive
/// has one address. A custom source serves every part by file name.
fn urls(part: &Part, wheel: bool, source: &Source) -> Vec<String> {
    if let Source::Custom { url } = source {
        return vec![format!("{}/{}", url.trim().trim_end_matches('/'), part.name)];
    }
    if !wheel {
        return vec![part.path.to_string()];
    }
    let at = |base: &str| format!("{base}/{}/{}", part.path, part.name);
    let pypi = at("https://files.pythonhosted.org/packages");
    let tuna = at("https://pypi.tuna.tsinghua.edu.cn/packages");
    let aliyun = at("https://mirrors.aliyun.com/pypi/packages");
    match source {
        Source::HuggingFace => vec![pypi],
        Source::Mirror => vec![tuna, aliyun, pypi],
        _ => vec![pypi, tuna, aliyun],
    }
}

/// Downloads, checks and installs the pack, then makes it available to infer.
/// `progress(done, total)` in bytes: the downloads, then a last step for unpacking.
pub fn download(data: &Path, source: &Source, mut progress: impl FnMut(u64, u64), cancel: &AtomicBool) -> Result<()> {
    ensure!(cfg!(windows), "the CUDA pack is for Windows");
    let dir = dir(data);
    ensure!(!dir.join("removing").exists(), "restart Prisjam to finish removing the old CUDA pack first");
    let downloads = dir.join("downloads");
    std::fs::create_dir_all(&downloads)?;
    let parts: Vec<(&Part, bool)> =
        std::iter::once((&ORT_ARCHIVE, false)).chain(WHEELS.iter().map(|w| (w, true))).collect();
    let fetched: u64 = parts.iter().map(|(p, _)| p.size).sum();
    // unpacking is slow enough to show: count it as a tenth of the bar
    let total = fetched + fetched / 10;
    let agent = models::agent();
    let mut done = 0;
    progress(0, total);
    for (part, wheel) in &parts {
        let dest = downloads.join(part.name);
        // a part fetched before an earlier attempt was cancelled is kept
        if !(dest.is_file() && models::sha256_file(&dest)? == part.sha256) {
            let urls = urls(part, *wheel, source);
            models::fetch(
                &agent,
                &urls,
                part.name,
                part.size,
                part.sha256,
                &dest,
                |got| progress(done + got, total),
                cancel,
            )?;
        }
        done += part.size;
        progress(done, total);
    }

    // into a fresh folder, swapped in at the end, so a failure leaves the old pack as it was
    let staging = dir.join("staging");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(staging.join("lib"))?;
    std::fs::create_dir_all(staging.join("ort"))?;
    let mut unpacked = 0;
    let mut step = |n: u64| {
        unpacked += n;
        progress(fetched + (unpacked * (total - fetched) / fetched.max(1)).min(total - fetched), total);
    };
    unpack_ort(&downloads.join(ORT_ARCHIVE.name), &staging.join("ort"), cancel)?;
    step(ORT_ARCHIVE.size);
    for w in &WHEELS {
        unpack_wheel(&downloads.join(w.name), &staging.join("lib"), cancel)?;
        step(w.size);
    }
    for f in ["cudart64_13.dll", "cublas64_13.dll", "cublasLt64_13.dll", "cufft64_12.dll", "cudnn64_9.dll"] {
        ensure!(staging.join("lib").join(f).is_file(), "the downloaded libraries have no {f}");
    }

    // NVIDIA's libraries may be loaded (an outdated pack in use): then they can't be replaced now
    infer::set_cuda_libraries(None);
    for sub in ["lib", "ort"] {
        let (old, new) = (dir.join(sub), staging.join(sub));
        if old.exists() {
            std::fs::remove_dir_all(&old)
                .context("the old CUDA pack is in use. Restart Prisjam and download it again")?;
        }
        std::fs::rename(&new, &old)?;
    }
    let _ = std::fs::remove_dir_all(&staging);
    place_provider(&dir)?;
    std::fs::write(dir.join("pack.json"), serde_json::json!({ "version": VERSION }).to_string())?;
    let _ = std::fs::remove_dir_all(&downloads);
    infer::set_cuda_libraries(Some(dir.join("lib")));
    progress(total, total);
    Ok(())
}

/// Deletes the pack. Libraries the app has loaded can't be deleted while it runs: then the pack
/// is marked and goes at the next start. Returns true when it is gone now.
pub fn remove(data: &Path) -> Result<bool> {
    let dir = dir(data);
    infer::set_cuda_libraries(None);
    let exe = exe_dir()?;
    let mut gone = ORT_DLLS.iter().all(|f| {
        let p = exe.join(f);
        !p.exists() || std::fs::remove_file(&p).is_ok()
    });
    if dir.exists() && std::fs::remove_dir_all(&dir).is_err() {
        gone = false;
    }
    if !gone {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("removing"), "")?;
    }
    Ok(gone)
}

/// The DLLs in a wheel (a zip), flat into `out`.
fn unpack_wheel(wheel: &Path, out: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(wheel)?)
        .with_context(|| format!("{} is not a valid wheel", wheel.display()))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(name) = entry.enclosed_name().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".dll") || UNNEEDED.contains(&name.as_str()) {
            continue;
        }
        write_file(&mut entry, &out.join(&name), cancel)?;
    }
    Ok(())
}

/// The provider DLLs from pyke's archive: a tar compressed as a raw LZMA2 stream.
fn unpack_ort(archive: &Path, out: &Path, cancel: &AtomicBool) -> Result<()> {
    let file = std::io::BufReader::new(std::fs::File::open(archive)?);
    let mut tar = lzma_rust2::Lzma2Reader::new(file, 1 << 26, None);
    let mut found = 0;
    let mut header = [0u8; 512];
    while found < ORT_DLLS.len() {
        tar.read_exact(&mut header).context("the ONNX Runtime archive ended early")?;
        ensure!(header.iter().any(|&b| b != 0), "the ONNX Runtime archive has no {}", ORT_DLLS.join(" or "));
        let field = |at: usize, len: usize| {
            let f = &header[at..at + len];
            String::from_utf8_lossy(&f[..f.iter().position(|&b| b == 0).unwrap_or(len)]).trim().to_string()
        };
        let name = field(0, 100);
        let size = u64::from_str_radix(&field(124, 12), 8).context("a damaged entry in the ONNX Runtime archive")?;
        let mut body = (&mut tar).take(size);
        let base = name.rsplit('/').next().unwrap_or("");
        if header[156] == b'0' && ORT_DLLS.contains(&base) {
            write_file(&mut body, &out.join(base), cancel)?;
            found += 1;
        } else {
            std::io::copy(&mut body, &mut std::io::sink())?;
        }
        ensure!(body.limit() == 0, "the ONNX Runtime archive ended early");
        let pad = (512 - size % 512) % 512;
        std::io::copy(&mut (&mut tar).take(pad), &mut std::io::sink())?;
    }
    Ok(())
}

fn write_file(src: &mut impl Read, dest: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut out = std::io::BufWriter::new(std::fs::File::create(dest)?);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheels_come_from_pypi_or_its_mirrors() {
        let u = urls(&WHEELS[0], true, &Source::Auto);
        assert_eq!(
            u[0],
            "https://files.pythonhosted.org/packages/37/8c/a1a67a5279c74ee8c81645b7525f20fe9a7470015d5af6c6a0146a9b6977/nvidia_cuda_runtime-13.5.76-py3-none-win_amd64.whl"
        );
        assert!(
            urls(&WHEELS[0], true, &Source::Mirror)[0].starts_with("https://pypi.tuna.tsinghua.edu.cn/packages/37/8c/")
        );
        assert_eq!(urls(&ORT_ARCHIVE, false, &Source::Mirror), vec![ORT_ARCHIVE.path.to_string()]);
        let custom = Source::Custom { url: "https://example.com/pack/".into() };
        assert_eq!(urls(&WHEELS[1], true, &custom), vec![format!("https://example.com/pack/{}", WHEELS[1].name)]);
    }

    /// Unpacks the real downloads from $PRISJAM_CUDA_DOWNLOADS (a folder with the archive and the
    /// wheels under their names), checking each first.
    #[test]
    #[ignore = "needs the downloaded pack (about 1 GB)"]
    fn unpacks_the_real_pack() {
        let src = PathBuf::from(std::env::var("PRISJAM_CUDA_DOWNLOADS").expect("PRISJAM_CUDA_DOWNLOADS"));
        let out = std::env::temp_dir().join(format!("pj-cuda-{}", std::process::id()));
        std::fs::create_dir_all(out.join("lib")).unwrap();
        std::fs::create_dir_all(out.join("ort")).unwrap();
        let cancel = AtomicBool::new(false);
        for p in std::iter::once(&ORT_ARCHIVE).chain(&WHEELS) {
            assert_eq!(models::sha256_file(&src.join(p.name)).unwrap(), p.sha256, "{}", p.name);
        }
        unpack_ort(&src.join(ORT_ARCHIVE.name), &out.join("ort"), &cancel).unwrap();
        for w in &WHEELS {
            unpack_wheel(&src.join(w.name), &out.join("lib"), &cancel).unwrap();
        }
        let size = |p: PathBuf| std::fs::metadata(&p).unwrap_or_else(|_| panic!("{} missing", p.display())).len();
        assert_eq!(size(out.join("ort/onnxruntime_providers_cuda.dll")), 93_791_744);
        assert_eq!(size(out.join("ort/onnxruntime_providers_shared.dll")), 10_752);
        assert_eq!(size(out.join("lib/cublasLt64_13.dll")), 462_043_760);
        assert_eq!(size(out.join("lib/cudnn_engines_precompiled64_9.dll")), 220_987_504);
        assert!(!out.join("lib/nvblas64_13.dll").exists());
        let mut names: Vec<_> = std::fs::read_dir(out.join("lib"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        eprintln!("{names:?}");
        assert_eq!(names.len(), 14);
        std::fs::remove_dir_all(&out).unwrap();
    }
}
