use jw_device::wgpu;
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("invalid model: {0}")]
    Shape(String),
    #[error("GPU device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("GPU readback: {0}")]
    Readback(#[from] wgpu::BufferAsyncError),
    #[error("GPU mapping: {0}")]
    Map(#[from] wgpu::MapRangeError),
    #[error("GPU polling: {0}")]
    Poll(#[from] wgpu::PollError),
    #[error("GPU: {0}")]
    Gpu(String),
    #[error("the GPU is running another call")]
    Busy,
}
impl Error {
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            Self::Device(_) | Self::Readback(_) | Self::Map(_) | Self::Poll(_) | Self::Gpu(_)
        )
    }
}
pub type Result<T> = std::result::Result<T, Error>;
macro_rules! bail {
    ($($arg:tt)*) => { return Err($crate::Error::Shape(format!($($arg)*))) };
}
pub(crate) use bail;
