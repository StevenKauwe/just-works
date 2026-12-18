//! Errors reported without silently losing an audio phrase.

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("invalid model: {0}")]
    Model(String),
    #[error(transparent)]
    Gpu(#[from] speechworks_gpu::Error),
    #[error("another transcription is in progress on this model")]
    Busy,
    #[error("invalid audio: {0}")]
    Audio(String),
    #[error("working memory estimate {needed} bytes exceeds configured budget {budget} bytes")]
    MemoryBudget { needed: usize, budget: usize },
}
impl Error {
    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::Gpu(e) if e.is_fatal())
    }
}
pub type Result<T> = std::result::Result<T, Error>;
macro_rules! bail {
    ($($arg:tt)*) => { return Err($crate::Error::Model(format!($($arg)*))) };
}
pub(crate) use bail;
