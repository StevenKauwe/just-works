//! Threaded builds use the CPU even when the browser supports WebGPU.

use crate::fit::Attend;
use crate::model::Model;
use crate::predict::AttendCached;
use crate::store::Bundle;
use crate::wait::Later;
use std::convert::Infallible;
use std::io;
use std::sync::Arc;

/// The threaded build's stand-in for the GPU.
pub struct Gpu {
    never: Infallible,
    /// The threaded build's stand-in for the device report.
    pub ran: jw_device::Ran,
}

/// The threaded build's stand-in for weights on the GPU.
pub struct GpuWeights {
    never: Infallible,
}

/// The threaded build's stand-in for the GPU cache.
pub struct VramTier {
    never: Infallible,
}

/// The threaded build's stand-in for the unsupported-model message.
pub const NOT_TAKEN: &str = "the GPU's shaders are written for TabICL v2's attention heads, which this model does not have";

impl Gpu {
    /// The threaded build's stand-in for opening a GPU selects the CPU unless a GPU is required.
    pub async fn open(device: jw_device::Choice) -> Result<Result<Gpu, String>, String> {
        const WHY: &str = "a threaded build runs on the CPU; WebGPU runs in the single-threaded build";
        match device {
            jw_device::Choice::Cpu => Ok(Err("asked for".into())),
            jw_device::Choice::Auto => Ok(Err(WHY.into())),
            jw_device::Choice::Gpu => Err(WHY.into()),
        }
    }

    /// The threaded build's stand-in for uploading weights.
    pub fn weights(&self, _m: &Model) -> Arc<GpuWeights> {
        match self.never {}
    }
}

/// The threaded build's stand-in for GPU attention.
impl Attend for Gpu {
    /// The threaded build's stand-in for checking model support.
    fn takes(&self, _m: &Model) -> bool {
        match self.never {}
    }

    /// The threaded build's stand-in for computing attention.
    fn attend<'a>(&'a self, _q: &'a [f32], _kv: &'a [f32], _rows: usize, _chunk: usize, _d: usize, _heads: usize) -> Later<'a, io::Result<Vec<f32>>> {
        match self.never {}
    }
}

impl VramTier {
    /// The threaded build's stand-in for loading a bundle into the GPU cache.
    pub fn preload_bundle(&self, _tenant: &str, _model: &str, _bundle: &Bundle, weights: &GpuWeights) -> io::Result<()> {
        match weights.never {}
    }

    /// The threaded build's stand-in for allocating the GPU cache.
    pub fn new(gpu: Arc<Gpu>, _budget: usize, _tenant_budget: usize) -> Arc<VramTier> {
        match gpu.never {}
    }

    /// The threaded build's stand-in for reading a cache error.
    pub fn last_error(&self) -> Option<String> {
        match self.never {}
    }

    /// The threaded build's stand-in for obtaining a cached attention handle.
    pub fn handle(self: &Arc<VramTier>, _tenant: &str, _model: &str, _bundle: Arc<Bundle>, _weights: Arc<GpuWeights>) -> crate::predict::CardAttend {
        match self.never {}
    }
}

/// The threaded build's stand-in for cached GPU attention.
impl AttendCached for VramTier {
    /// The threaded build's stand-in for computing attention from cached tensors.
    fn attend<'a>(&'a self, _prefix: &'a str, _node: usize, _layer: usize, _q: &'a [f32], _d: usize, _heads: usize) -> Later<'a, io::Result<Option<Vec<f32>>>> {
        match self.never {}
    }
}
