//! ONNX Runtime sessions with explicit device selection.
//!
//! IMPORTANT: `ort` is built with feature `api-21` (workspace Cargo.toml). With api-22+,
//! `ort`'s `SessionBuilder::new` always sets ONNX Runtime's "MaxEfficiency" device policy,
//! which overrode the execution provider we pick: on an M3 Max the CPU session returned
//! all-zero/NaN outputs for HTDemucs and took 15 s to load. See spikes/demucs-ort/README.md.

#[cfg(windows)]
use anyhow::{anyhow, ensure, Context};
use anyhow::{bail, Result};
use ort::ep;
use ort::session::Session;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub use ort;

pub mod torch_ckpt;

/// Where a model runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Device {
    /// Best available, falling back to the next when one fails: CoreML GPU on macOS; CUDA (when
    /// the CUDA pack is installed, see [`set_cuda_libraries`]) then DirectML on Windows; the CPU last.
    Auto,
    Cpu,
    /// Apple GPU through CoreML (FP32 accumulation).
    CoremlGpu,
    /// Apple Neural Engine through CoreML.
    CoremlAne,
    /// Any DirectX 12 GPU on Windows through DirectML.
    DirectMl,
    /// NVIDIA GPUs on Windows through CUDA. Needs NVIDIA's libraries, which are not shipped with
    /// the app (about 1 GB): see [`set_cuda_libraries`].
    Cuda,
}

impl Device {
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "auto" => Self::Auto,
            "cpu" => Self::Cpu,
            "gpu" if cfg!(windows) => Self::DirectMl,
            "gpu" | "coreml" | "coreml-gpu" => Self::CoremlGpu,
            "ane" | "coreml-ane" => Self::CoremlAne,
            "dml" | "directml" => Self::DirectMl,
            "cuda" => Self::Cuda,
            _ => bail!("unknown device {s:?} (auto | cpu | gpu | ane | dml | cuda)"),
        })
    }

    /// The devices to try, best first. `Auto` lists this machine's accelerators that have not
    /// failed in this process, then the CPU; any other device is tried alone, with no fallback.
    pub fn candidates(self) -> Vec<Self> {
        if self != Self::Auto {
            return vec![self];
        }
        let mut v = Vec::new();
        if cfg!(target_os = "macos") {
            v.push(Self::CoremlGpu);
        }
        if cfg!(windows) {
            if cuda_libraries().is_some() {
                v.push(Self::Cuda);
            }
            v.push(Self::DirectMl);
        }
        let broken = broken().lock().unwrap();
        v.retain(|d| !broken.contains(d));
        v.push(Self::Cpu);
        v
    }

    /// What `Auto` would open now: the first of [`Self::candidates`].
    pub fn resolve(self) -> Self {
        self.candidates()[0]
    }
}

/// Accelerators that failed in this process: `Auto` skips them until the app restarts.
fn broken() -> &'static Mutex<HashSet<Device>> {
    static B: OnceLock<Mutex<HashSet<Device>>> = OnceLock::new();
    B.get_or_init(Default::default)
}

/// Records that `device` failed (it would not load a model, or a run on it went wrong), so
/// `Auto` falls back to the next device from now on. The CPU is never marked.
pub fn mark_broken(device: Device) {
    if device != Device::Cpu && device != Device::Auto {
        broken().lock().unwrap().insert(device);
    }
}

/// True when `Auto` would no longer use `device` after it failed.
pub fn is_broken(device: Device) -> bool {
    broken().lock().unwrap().contains(&device)
}

fn cuda_dir() -> &'static Mutex<Option<PathBuf>> {
    static D: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(std::env::var_os("PRISJAM_CUDA_DIR").map(PathBuf::from)))
}

/// The folder holding NVIDIA's CUDA and cuDNN libraries (cudart, cuBLAS, cuFFT, cuDNN), or None
/// when they are not installed. `$PRISJAM_CUDA_DIR` sets it at start (for the CLI). Setting it
/// gives CUDA another chance if it had failed. ONNX Runtime's own CUDA provider,
/// `onnxruntime_providers_cuda.dll`, must be next to the executable: ONNX Runtime looks for it
/// nowhere else.
pub fn set_cuda_libraries(dir: Option<PathBuf>) {
    *cuda_dir().lock().unwrap() = dir;
    broken().lock().unwrap().remove(&Device::Cuda);
}

pub fn cuda_libraries() -> Option<PathBuf> {
    cuda_dir().lock().unwrap().clone()
}

/// NVIDIA's libraries in load order: dependencies before what needs them. Every other DLL in the
/// folder (more of cuDNN, which loads its parts itself) is loaded after these.
#[cfg(windows)]
const CUDA_DLLS: &[&str] = &[
    "cudart64_13.dll",
    "cublasLt64_13.dll",
    "cublas64_13.dll",
    "cufft64_12.dll",
    "cudnn_graph64_9.dll",
    "cudnn64_9.dll",
];

/// Makes NVIDIA's libraries findable by ONNX Runtime's CUDA provider: the folder joins the DLL
/// search path and each library is loaded up front, so a missing or broken one is reported here
/// rather than as a vague provider error. Once per folder.
#[cfg(windows)]
fn prepare_cuda() -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    static DONE: Mutex<Option<PathBuf>> = Mutex::new(None);
    let dir = cuda_libraries().context("the CUDA libraries are not installed")?;
    let mut done = DONE.lock().unwrap();
    if done.as_deref() == Some(dir.as_path()) {
        return Ok(());
    }
    let exe_dir = std::env::current_exe()?.parent().map(Path::to_path_buf).unwrap_or_default();
    for f in ["onnxruntime_providers_shared.dll", "onnxruntime_providers_cuda.dll"] {
        ensure!(exe_dir.join(f).is_file(), "{f} is missing from {}", exe_dir.display());
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn SetDllDirectoryW(path: *const u16) -> i32;
    }
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated wide string that outlives the call
    ensure!(unsafe { SetDllDirectoryW(wide.as_ptr()) } != 0, "could not add {} to the DLL search path", dir.display());
    let mut rest: Vec<PathBuf> = std::fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll")))
        .filter(|p| !CUDA_DLLS.iter().any(|n| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(n))))
        .collect();
    rest.sort();
    for p in CUDA_DLLS.iter().map(|n| dir.join(n)).chain(rest) {
        ort::util::preload_dylib(&p).map_err(|e| anyhow!("could not load {}: {e}", p.display()))?;
    }
    *done = Some(dir);
    Ok(())
}

fn environment() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<ort::environment::Environment> = OnceLock::new();
    if let Some(env) = ENV.get() {
        return Ok(env);
    }
    let env = ort::init().with_name("prisjam").build()?;
    Ok(ENV.get_or_init(|| env))
}

/// The CPU provider without ONNX Runtime's memory arena. With the arena, memory a run used is
/// kept by the session until it is dropped: the guitar RoFormer's ~10 GB peak would stay with
/// the app. Without it, each run's buffers go back to the system when the run ends.
fn cpu_ep() -> ep::ExecutionProviderDispatch {
    ep::CPU::default().with_arena_allocator(false).build()
}

/// Opens `model` on `device`. CoreML compiles the model on first use (~30 s for HTDemucs)
/// and caches the result in `cache_dir`; later loads take a few seconds.
pub fn session(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Session> {
    Ok(open(model, device, cache_dir)?.0)
}

/// Opens `model` on the first of `device`'s [candidates](Device::candidates) that loads it, and
/// says which that was. An accelerator `Auto` could not use is marked broken (see [`mark_broken`]).
pub fn open(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<(Session, Device)> {
    let mut tried = Vec::new();
    for d in device.candidates() {
        match open_on(model, d, cache_dir) {
            Ok(s) => {
                if !tried.is_empty() {
                    eprintln!("{} runs on {d:?}: {}", model.display(), tried.join("; "));
                }
                return Ok((s, d));
            }
            Err(e) if device == Device::Auto && d != Device::Cpu => {
                mark_broken(d);
                tried.push(format!("{d:?} failed: {e:#}"));
            }
            Err(e) => return Err(e.context(format!("could not load {} on {d:?}", model.display()))),
        }
    }
    unreachable!("the CPU is always a candidate of Auto")
}

fn open_on(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Session> {
    let dispatch = match device {
        Device::Cpu => cpu_ep(),
        #[cfg(target_os = "macos")]
        d @ (Device::CoremlGpu | Device::CoremlAne) => {
            use ep::coreml::{ComputeUnits, ModelFormat};
            let units = if d == Device::CoremlAne { ComputeUnits::CPUAndNeuralEngine } else { ComputeUnits::CPUAndGPU };
            let mut coreml = ep::CoreML::default()
                .with_model_format(ModelFormat::MLProgram)
                .with_compute_units(units)
                .with_low_precision_accumulation_on_gpu(false)
                .with_static_input_shapes(true);
            if let Some(dir) = cache_dir {
                std::fs::create_dir_all(dir)?;
                coreml = coreml.with_model_cache_dir(dir.display());
            }
            coreml.build()
        }
        // the discrete GPU of a laptop that also has an integrated one
        #[cfg(windows)]
        Device::DirectMl => ep::DirectML::default()
            .with_performance_preference(ep::directml::PerformancePreference::HighPerformance)
            .build(),
        #[cfg(windows)]
        Device::Cuda => {
            prepare_cuda()?;
            // FP32 throughout, like the CoreML path: TF32 would round the matmuls to 10-bit mantissas
            ep::CUDA::default().with_tf32(false).build()
        }
        #[allow(unreachable_patterns)]
        d @ (Device::CoremlGpu | Device::CoremlAne | Device::DirectMl | Device::Cuda) => {
            let _ = cache_dir;
            bail!("{d:?} is not available on this system")
        }
        Device::Auto => bail!("Auto is not a device: open() picks one"),
    };
    // CPU after an accelerator: it runs whatever the accelerator does not
    let mut providers = vec![dispatch.error_on_failure()];
    if device != Device::Cpu {
        providers.push(cpu_ep());
    }
    // No preplanned memory pattern either: it allocates the run's whole plan in one block, which
    // measured larger (becruily on CPU: 11 GB with it, 6.3 GB without; the same speed).
    let mut builder = Session::builder(environment()?)?.with_memory_pattern(false).map_err(ort::Error::<()>::from)?;
    if device == Device::DirectMl {
        // DirectML supports neither memory patterns (off above) nor parallel execution (ONNX Runtime docs)
        builder = builder.with_parallel_execution(false).map_err(ort::Error::<()>::from)?;
    }
    let session =
        builder.with_execution_providers(providers).map_err(ort::Error::<()>::from)?.commit_from_file(model)?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_falls_back_to_the_cpu_and_named_devices_do_not() {
        assert_eq!(*Device::Auto.candidates().last().unwrap(), Device::Cpu);
        assert_eq!(Device::DirectMl.candidates(), vec![Device::DirectMl]);
        assert_eq!(Device::Cpu.resolve(), Device::Cpu);
        mark_broken(Device::Cpu);
        assert!(Device::Auto.candidates().contains(&Device::Cpu), "the CPU is never marked broken");
        if cfg!(target_os = "macos") {
            assert_eq!(Device::Auto.resolve(), Device::CoremlGpu);
        }
    }
}
