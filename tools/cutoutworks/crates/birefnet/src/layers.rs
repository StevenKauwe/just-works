//! What the decoder is made of, for whatever runs it: the CPU ([`crate::picture`]) or the GPU ([`crate::gpu`]).
use std::ops::Range;

/// Side of the squares of pixels that attend to one another in [`Run::attend`].
pub const WINDOW: usize = 16;
/// Numbers of a head in [`Run::attend`].
pub const HEAD: usize = 16;

/// Makes layers from weights in the order PyTorch keeps them.
pub trait Parts {
    /// A picture with some numbers a pixel.
    type Map: Clone;
    type Conv;
    type Depthwise;
    type Norm;

    /// A convolution with a square kernel and zeros around the picture, a result for each pixel. `weights` are channels
    /// out × `channels` in × `side` × `side`.
    fn conv(
        &self,
        weights: &[f32],
        channels: usize,
        side: usize,
        dilation: usize,
        bias: Vec<f32>,
    ) -> Result<Self::Conv, String>;
    /// The same of each channel by itself: `weights` are channels × `side` × `side`.
    fn depthwise(
        &self,
        weights: &[f32],
        side: usize,
        dilation: usize,
        bias: Vec<f32>,
    ) -> Result<Self::Depthwise, String>;
    /// Layer normalisation of each pixel's numbers.
    fn norm(&self, gain: Vec<f32>, bias: Vec<f32>, eps: f32) -> Result<Self::Norm, String>;
}

/// Runs those layers. `rows` are of the result, which holds those alone; what is around them is read too.
pub trait Run<P: Parts> {
    /// Rows and columns.
    fn size(x: &P::Map) -> (usize, usize);

    fn conv_rows(&mut self, conv: &P::Conv, x: &P::Map, rows: Range<usize>) -> P::Map;
    fn depthwise_rows(&mut self, conv: &P::Depthwise, x: &P::Map, rows: Range<usize>) -> P::Map;
    fn conv(&mut self, conv: &P::Conv, x: &P::Map) -> P::Map {
        self.conv_rows(conv, x, 0..Self::size(x).0)
    }
    fn depthwise(&mut self, conv: &P::Depthwise, x: &P::Map) -> P::Map {
        self.depthwise_rows(conv, x, 0..Self::size(x).0)
    }
    fn norm(&mut self, norm: &P::Norm, x: P::Map) -> P::Map;
    fn norm_gelu(&mut self, norm: &P::Norm, x: P::Map) -> P::Map;
    fn gelu(&mut self, x: P::Map) -> P::Map;
    /// Stretched to `height` × `width`, reading between pixels, the corner pixels staying the corners.
    fn resize(&mut self, x: &P::Map, height: usize, width: usize, rows: Range<usize>) -> P::Map;
    /// Some rows alone.
    fn rows(&mut self, x: &P::Map, rows: Range<usize>) -> P::Map;
    /// The numbers of each picture's pixel side by side.
    fn join(&mut self, parts: &[&P::Map]) -> P::Map;
    fn plus(&mut self, x: P::Map, y: &P::Map) -> P::Map;
    fn times(&mut self, x: P::Map, y: &P::Map) -> P::Map;
    /// `x · sigmoid(gate)`.
    fn through(&mut self, x: P::Map, gate: &P::Map) -> P::Map;
    /// `x · (1 + sigmoid(gate))`.
    fn lift(&mut self, x: P::Map, gate: &P::Map) -> P::Map;
    /// `g · a + (1 - g) · b + mix / 10`, where a pixel of `both` is a's numbers, then b's, and g is `sigmoid(gate)`.
    fn fuse(&mut self, mix: P::Map, gate: &P::Map, both: &P::Map) -> P::Map;
    /// The average pixel.
    fn average(&mut self, x: &P::Map) -> P::Map;
    /// Attention, in heads of [`HEAD`], of each pixel of `query` to the pixels of `answer` (keys, then values) in its
    /// square of [`WINDOW`].
    fn attend(&mut self, query: &P::Map, answer: &P::Map) -> P::Map;
    /// Cut into squares of `side` that reach `over` pixels into their neighbours (mirrored at the edges), each a pixel
    /// of the result with all its numbers, colour by colour.
    fn patches(&mut self, x: &P::Map, side: usize, over: usize) -> P::Map;
    /// The next rows of the network's answer, a number a pixel.
    fn show(&mut self, x: P::Map);
}
