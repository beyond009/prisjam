//! ONNX Runtime sessions with explicit device selection.
//!
//! IMPORTANT: `ort` is built with feature `api-21` (workspace Cargo.toml). With api-22+,
//! `ort`'s `SessionBuilder::new` always sets ONNX Runtime's "MaxEfficiency" device policy,
//! which overrode the execution provider we pick: on an M3 Max the CPU session returned
//! all-zero/NaN outputs for HTDemucs and took 15 s to load. See spikes/demucs-ort/README.md.

use anyhow::{bail, Result};
use ort::ep;
use ort::session::Session;
use std::path::Path;
use std::sync::OnceLock;

pub use ort;

pub mod torch_ckpt;

/// Where a model runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Device {
    /// Best available: CoreML GPU on macOS, CPU elsewhere (for now: DirectML is not yet
    /// checked against the CPU on real Windows GPUs).
    Auto,
    Cpu,
    /// Apple GPU through CoreML (FP32 accumulation).
    CoremlGpu,
    /// Apple Neural Engine through CoreML.
    CoremlAne,
    /// Any DirectX 12 GPU on Windows through DirectML.
    DirectMl,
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
            _ => bail!("unknown device {s:?} (auto | cpu | gpu | ane | dml)"),
        })
    }

    /// Resolves `Auto` for this machine.
    pub fn resolve(self) -> Self {
        match self {
            Self::Auto if cfg!(target_os = "macos") => Self::CoremlGpu,
            Self::Auto => Self::Cpu,
            d => d,
        }
    }
}

fn environment() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<ort::environment::Environment> = OnceLock::new();
    if let Some(env) = ENV.get() {
        return Ok(env);
    }
    let env = ort::init().with_name("prisjam").build()?;
    Ok(ENV.get_or_init(|| env))
}

/// Opens `model` on `device`. CoreML compiles the model on first use (~30 s for HTDemucs)
/// and caches the result in `cache_dir`; later loads take a few seconds.
pub fn session(model: &Path, device: Device, cache_dir: Option<&Path>) -> Result<Session> {
    let dispatch = match device.resolve() {
        Device::Cpu => ep::CPU::default().build(),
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
        #[cfg(windows)]
        Device::DirectMl => ep::DirectML::default().build(),
        #[allow(unreachable_patterns)]
        d @ (Device::CoremlGpu | Device::CoremlAne | Device::DirectMl) => {
            let _ = cache_dir;
            bail!("{d:?} is not available on this system")
        }
        Device::Auto => unreachable!("resolved above"),
    };
    let mut builder = Session::builder(environment()?)?;
    if device.resolve() == Device::DirectMl {
        // DirectML supports neither memory patterns nor parallel execution (ONNX Runtime docs)
        builder = builder
            .with_memory_pattern(false)
            .map_err(ort::Error::<()>::from)?
            .with_parallel_execution(false)
            .map_err(ort::Error::<()>::from)?;
    }
    let session = builder
        .with_execution_providers([dispatch.error_on_failure()])
        .map_err(ort::Error::<()>::from)?
        .commit_from_file(model)?;
    Ok(session)
}
