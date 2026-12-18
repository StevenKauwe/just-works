use crate::{Kernels, Result};
use jw_device::wgpu;
use speechworks_gpu::Gpu;
pub enum Target {
    Gpu(wgpu::Adapter),
    Cpu,
}
#[expect(
    clippy::large_enum_variant,
    reason = "one per loaded model, never moved in a hot path"
)]
pub enum Runtime<G, C> {
    Gpu((Gpu, G)),
    Cpu(C),
}
impl<G, C> Runtime<G, C> {
    pub async fn new(
        target: Target,
        gpu: impl FnOnce(&Gpu) -> Result<G>,
        cpu: impl FnOnce() -> Result<C>,
    ) -> Result<Self> {
        match target {
            Target::Cpu => cpu().map(Self::Cpu),
            Target::Gpu(adapter) => {
                let device = Gpu::new(adapter).await?;
                let model = gpu(&device)?;
                Ok(Self::Gpu((device, model)))
            }
        }
    }
    pub fn kernels(&self) -> Kernels {
        match self {
            Self::Gpu((gpu, _)) => gpu.tier(),
            Self::Cpu(_) => Kernels::Cpu,
        }
    }
}
