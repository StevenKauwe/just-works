//! Long-form text to speech in Rust, natively and in the browser.

#[cfg(target_os = "macos")]
extern crate blas_src;

pub mod g2p;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod gpu;
pub mod kokoro;
mod nn;
pub mod speak;
pub mod torch;
pub mod wav;

pub use kokoro::{Kokoro, Noise, Voice};

/// What can go wrong.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The GPU failed or can't hold the chunk.
    #[error("GPU: {0}")]
    Gpu(#[from] speechworks_gpu::Error),
    /// A checkpoint or voice file is not what Kokoro publishes.
    #[error("weights: {0}")]
    Weights(String),
    /// The request cannot be spoken as given.
    #[error("{0}")]
    Input(String),
}

impl From<ndarray::ShapeError> for Error {
    fn from(e: ndarray::ShapeError) -> Self {
        Error::Weights(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
