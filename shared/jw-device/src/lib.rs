//! jw-device: where a just-works tool runs its heavy work, the one way every tool chooses it and says what ran
//! (docs/devices.md).
//!
//! A person or a page asks with a [`Choice`]: every command line takes `--device auto|cpu|gpu` ([`cli::Device`],
//! default `auto`), every WASM binding the same three words.
//!
//! - `auto`: the GPU when there is a real one and the job gains from it, else the CPU on every core. A GPU that fails
//!   to open, or fails part way through a job, hands the job to the CPU ([`Choice::fall_back`]).
//! - `cpu`: the CPU, on every core.
//! - `gpu`: the GPU, or an error saying why there is none.
//!
//! The GPU is wgpu's high-performance adapter ([`gpu`]): Metal, Vulkan or DirectX 12 natively, the browser's own
//! WebGPU in a page, never a software stand-in for one (llvmpipe, lavapipe, SwiftShader, WARP, a browser's fallback
//! adapter), which is slower than the CPU paths. Each tool opens its own device on that adapter, with the features
//! and limits it needs, and takes wgpu from here ([`wgpu`]) so that the repository builds one wgpu.
//!
//! What ran goes into every report as a [`Ran`]: `"device"` in a command's JSON, else a `device: ...` line on
//! standard error.

#[cfg(feature = "cli")]
pub mod cli;

pub use wgpu;

use serde::Serialize;
use std::fmt;
use std::str::FromStr;

/// Where to run a job, as asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "cli", derive(clap::ValueEnum))]
pub enum Choice {
    /// The GPU when there is a real one and the job gains from it, else the CPU.
    #[default]
    Auto,
    /// The CPU, on every core.
    Cpu,
    /// The GPU, or an error saying why there is none.
    Gpu,
}

/// What [`Choice::pick`] found to run on.
#[derive(Debug)]
pub enum Pick {
    /// A real GPU: open a device on it.
    Gpu(wgpu::Adapter),
    /// The CPU, and why (for [`Ran::cpu`]).
    Cpu(String),
}

impl Choice {
    pub const ALL: [Choice; 3] = [Choice::Auto, Choice::Cpu, Choice::Gpu];

    pub fn as_str(self) -> &'static str {
        match self {
            Choice::Auto => "auto",
            Choice::Cpu => "cpu",
            Choice::Gpu => "gpu",
        }
    }

    /// What to run on: for `cpu` the CPU (without looking for a GPU), for `auto` the GPU if there is a real one else
    /// the CPU, for `gpu` the GPU or an error saying why there is none.
    ///
    /// A tool whose measurements show that a job of some size is quicker on the CPU decides that before calling
    /// this, so `auto` doesn't open a GPU it won't use.
    pub async fn pick(self) -> Result<Pick, String> {
        match self {
            Choice::Cpu => Ok(Pick::Cpu("asked for".into())),
            Choice::Auto => Ok(gpu().await.map_or_else(Pick::Cpu, Pick::Gpu)),
            Choice::Gpu => gpu().await.map(Pick::Gpu),
        }
    }

    /// The GPU failed, opening its device or part way through a job: under `auto` the job goes on on the CPU, and
    /// `Ok` is the reason to report; under `gpu` it is the error.
    pub fn fall_back(self, error: impl fmt::Display) -> Result<String, String> {
        let why = format!("the GPU failed: {error}");
        match self {
            Choice::Gpu => Err(why),
            Choice::Auto | Choice::Cpu => Ok(why),
        }
    }
}

impl fmt::Display for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Choice {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        Choice::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| format!("{s:?} is not a device: auto, cpu or gpu"))
    }
}

/// The GPU to open a device on: wgpu's high-performance adapter, unless there is none or it is a software stand-in.
/// The error is a sentence saying why there is no GPU.
///
/// Natively wgpu's own `WGPU_*` variables still apply (`WGPU_BACKEND=vulkan` and the like). In a browser this is the
/// page's WebGPU, and it is `async` because a browser lets nothing wait for the GPU without `await`.
pub async fn gpu() -> Result<wgpu::Adapter, String> {
    // Outside a page and its Workers (in Node, say) wgpu would panic.
    #[cfg(target_arch = "wasm32")]
    if !wgpu::util::is_browser_webgpu_supported().await {
        return Err("no GPU adapter (there is no WebGPU here)".into());
    }
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .map_err(|e| format!("no GPU adapter ({e})"))?;
    let info = adapter.get_info();
    usable(info.device_type, &name(&info))?;
    Ok(adapter)
}

/// Why an adapter is no GPU worth using, if it isn't one. wgpu reports a software stand-in as `DeviceType::Cpu`:
/// Vulkan's and DirectX's own flag for one, and in a browser `GPUAdapterInfo.isFallbackAdapter`.
fn usable(kind: wgpu::DeviceType, name: &str) -> Result<(), String> {
    if kind == wgpu::DeviceType::Cpu {
        return Err(format!(
            "the only GPU adapter, {name}, is a software stand-in running on the CPU, slower than the CPU path"
        ));
    }
    Ok(())
}

/// An adapter's name; browsers often keep it private.
fn name(info: &wgpu::AdapterInfo) -> String {
    match info.name.trim() {
        "" => "GPU".into(),
        name => name.into(),
    }
}

/// What ran a job, for its report. As JSON (`"device"`), `{"kind": "gpu", "name": "Apple M2 Max", "api": "metal"}`
/// or `{"kind": "cpu", "threads": 12, "why": "no GPU adapter (...)"}`; as text, `GPU: Apple M2 Max (metal)` or
/// `CPU: 12 threads (no GPU adapter (...))`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Ran {
    /// A GPU: its name (`GPU` where a browser keeps it private) and the API it ran through (`metal`, `vulkan`,
    /// `dx12`, `webgpu`).
    Gpu { name: String, api: String },
    /// The CPU: how many threads, and why not the GPU (`asked for`, `no GPU adapter (...)`, `the GPU failed: ...`,
    /// or the tool's measured reason, such as a job too small to gain from the GPU).
    Cpu { threads: usize, why: String },
}

impl Ran {
    /// The GPU whose adapter this is.
    pub fn gpu(info: &wgpu::AdapterInfo) -> Ran {
        Ran::Gpu {
            name: name(info),
            api: info.backend.to_str().into(),
        }
    }

    /// The CPU, on `threads` threads, and why not the GPU.
    pub fn cpu(threads: usize, why: impl Into<String>) -> Ran {
        Ran::Cpu {
            threads,
            why: why.into(),
        }
    }
}

impl fmt::Display for Ran {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ran::Gpu { name, api } => write!(f, "GPU: {name} ({api})"),
            Ran::Cpu { threads, why } => {
                let s = if *threads == 1 { "" } else { "s" };
                write!(f, "CPU: {threads} thread{s} ({why})")
            }
        }
    }
}

#[cfg(test)]
mod tests;
