//! birefnet: [BiRefNet-V2](https://github.com/ZhengPeng7/BiRefNet-V2), the network that says where a picture's subject
//! is, on an engine written for it: no runtime underneath, natively and in WebAssembly.
//!
//! Its backbone, a DINOv3 ViT-L, is 97 of each 100 of its 312 million weights. They are held at 4 bits ([`fp4`]) and
//! multiplied as whole numbers, which is both a fourth of the size and faster than floating point.
pub mod backbone;
pub mod decoder;
pub mod fp4;
pub mod gpu;
pub mod kernel;
pub mod layers;
pub mod picture;
pub mod product;
pub mod simd;
pub mod tensors;

use picture::{Cpu, Map};
pub use tensors::Packer;
use tensors::Tensors;

/// The network, loaded once.
pub struct Network {
    backbone: backbone::Backbone,
    decoder: decoder::Decoder<Cpu>,
}

impl Network {
    /// Load the network from the file a [`Packer`] made.
    pub fn load(file: &[u8]) -> Result<Self, String> {
        let tensors = Tensors::read(file)?;
        Ok(Self {
            backbone: backbone::Backbone::load(&tensors)?,
            decoder: decoder::Decoder::load(&tensors, &Cpu::default())?,
        })
    }

    /// The logit of each pixel being the subject. `picture` is `height` × `width` × 3 numbers, each colour less its
    /// average in ImageNet and divided by its spread. Both sides are multiples of 512; the network was trained at 1024.
    pub fn run(&self, picture: Vec<f32>, height: usize, width: usize) -> Vec<f32> {
        check_size(&picture, height, width);
        let picture = Map::new(height, width, 3, picture);
        let seen = self.backbone.run(&picture);
        let mut cpu = Cpu::default();
        self.decoder.run(&mut cpu, &picture, seen);
        cpu.shown
    }
}

fn check_size(picture: &[f32], height: usize, width: usize) {
    assert!(
        height.is_multiple_of(512) && width.is_multiple_of(512),
        "sides are multiples of 512"
    );
    assert_eq!(picture.len(), 3 * height * width);
}
