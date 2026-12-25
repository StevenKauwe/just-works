//! DINOv3 ViT-L/16: the picture in squares of 16 pixels, each a row of 1,024 numbers, through 24 blocks of attention.
use crate::picture::{Map, Norm};
use crate::product::{Dense, Fp4, attention};
use crate::simd;
use crate::tensors::Tensors;
use rayon::prelude::*;

pub const WIDTH: usize = 1024;
pub const HEADS: usize = 16;
pub const HEAD: usize = WIDTH / HEADS;
pub const DEPTH: usize = 24;
/// The blocks whose results the decoder reads.
pub const READ: [usize; 4] = [5, 11, 17, 23];
/// Pixels to a side of a square.
pub const PATCH: usize = 16;
/// Tokens before the picture's: one for the class, four registers.
pub const EXTRA: usize = 5;

pub struct Backbone {
    embed: Dense,
    pub extra: Vec<f32>,
    pub blocks: Vec<Block>,
}

pub struct Block {
    pub norm1: Norm,
    pub qkv: Fp4,
    pub proj: Fp4,
    pub gamma1: Vec<f32>,
    pub norm2: Norm,
    pub fc1: Fp4,
    pub fc2: Fp4,
    pub gamma2: Vec<f32>,
}

/// The weights of the layer that turns a square of pixels into a token, and what it adds.
pub fn embed(tensors: &Tensors) -> Result<(Vec<f32>, Vec<f32>), String> {
    let get = |name: &str, shape: &[usize]| {
        tensors.floats(&format!("bb.model.patch_embed.proj.{name}"), shape)
    };
    Ok((
        get("weight", &[WIDTH, 3, PATCH, PATCH])?,
        get("bias", &[WIDTH])?,
    ))
}

impl Backbone {
    pub fn load(tensors: &Tensors) -> Result<Self, String> {
        let get = |name: &str, shape: &[usize]| tensors.floats(&format!("bb.model.{name}"), shape);
        let (weights, bias) = embed(tensors)?;
        let embed = Dense::new(&weights, 3 * PATCH * PATCH, Some(bias));
        let mut extra = get("cls_token", &[1, 1, WIDTH])?;
        extra.extend(get("reg_token", &[1, EXTRA - 1, WIDTH])?);
        let blocks = (0..DEPTH)
            .map(|i| {
                let vector = |name: &str| get(&format!("blocks.{i}.{name}"), &[WIDTH]);
                let norm = |name: &str| {
                    let (gain, bias) = (
                        vector(&format!("{name}.weight"))?,
                        vector(&format!("{name}.bias"))?,
                    );
                    Ok::<_, String>(Norm {
                        gain,
                        bias,
                        eps: 1e-5,
                    })
                };
                let fp4 = |name: &str, outputs: usize, inputs: usize, bias: bool| {
                    let name = format!("bb.model.blocks.{i}.{name}");
                    let codes = tensors.bytes(
                        &format!("{name}.weight.codes"),
                        crate::fp4::size(outputs, inputs),
                    )?;
                    let scales = tensors.floats(&format!("{name}.weight.scales"), &[outputs])?;
                    let bias = bias
                        .then(|| tensors.floats(&format!("{name}.bias"), &[outputs]))
                        .transpose()?;
                    // Of the four layers, what this one is given gains the most from more bits.
                    let fine = name.ends_with("qkv");
                    Ok::<_, String>(Fp4::new(codes, scales, inputs, bias, fine))
                };
                Ok(Block {
                    norm1: norm("norm1")?,
                    qkv: fp4("attn.qkv", 3 * WIDTH, WIDTH, false)?,
                    proj: fp4("attn.proj", WIDTH, WIDTH, true)?,
                    gamma1: vector("gamma_1")?,
                    norm2: norm("norm2")?,
                    fc1: fp4("mlp.fc1", 4 * WIDTH, WIDTH, true)?,
                    fc2: fp4("mlp.fc2", WIDTH, 4 * WIDTH, true)?,
                    gamma2: vector("gamma_2")?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self {
            embed,
            extra,
            blocks,
        })
    }

    /// The four pictures the decoder reads, a pixel for each square of `x`, from the earliest block to the last.
    pub fn run(&self, x: &Map) -> Vec<Map> {
        let squares = x.patches(PATCH, 0);
        let (h, w) = (squares.height, squares.width);
        let turns = turns(h, w);
        let mut tokens = self.extra.clone();
        tokens.extend(self.embed.run(&squares.data));
        let mut read = Vec::new();
        for (i, block) in self.blocks.iter().enumerate() {
            block.run(&mut tokens, &turns);
            if READ.contains(&i) {
                read.push(Map::new(h, w, WIDTH, tokens[EXTRA * WIDTH..].to_vec()));
            }
        }
        read
    }
}

impl Block {
    fn run(&self, tokens: &mut [f32], turns: &[f32]) {
        let mut qkv = self.qkv.run(&normal(&self.norm1, tokens));
        qkv.par_chunks_exact_mut(3 * WIDTH)
            .skip(EXTRA)
            .zip(turns.par_chunks_exact(HEAD))
            .for_each(|(row, turns)| {
                for head in row[..2 * WIDTH].as_chunks_mut::<HEAD>().0 {
                    turn(head, turns);
                }
            });
        let seen = attention(&qkv, HEADS, HEAD);
        drop(qkv);
        add(tokens, &self.proj.run(&seen), &self.gamma1);
        let mut wide = self.fc1.run(&normal(&self.norm2, tokens));
        wide.par_chunks_mut(4 * WIDTH).for_each(simd::gelu);
        add(tokens, &self.fc2.run(&wide), &self.gamma2);
    }
}

fn normal(norm: &Norm, tokens: &[f32]) -> Vec<f32> {
    let mut out = tokens.to_vec();
    out.par_chunks_exact_mut(WIDTH)
        .for_each(|row| norm.run(row));
    out
}

fn add(tokens: &mut [f32], change: &[f32], by: &[f32]) {
    tokens
        .par_chunks_exact_mut(WIDTH)
        .zip(change.par_chunks_exact(WIDTH))
        .for_each(|(row, change)| simd::add_scaled(row, change, by));
}

/// For each square of an `h` × `w` picture the cosines, then the sines, of the angles its queries and keys are turned
/// by: 16 for how far down it is, 16 for how far along, from -1 to 1.
pub fn turns(h: usize, w: usize) -> Vec<f32> {
    let quarter = HEAD / 4;
    let angles = |at: usize, size: usize| {
        let place = 2. * (at as f32 + 0.5) / size as f32 - 1.;
        (0..quarter)
            .map(move |i| std::f32::consts::TAU * place / 100f32.powf(i as f32 / quarter as f32))
    };
    let mut out = Vec::with_capacity(h * w * HEAD);
    for y in 0..h {
        for x in 0..w {
            let both: Vec<f32> = angles(y, h).chain(angles(x, w)).collect();
            out.extend(both.iter().map(|a| a.cos()));
            out.extend(both.iter().map(|a| a.sin()));
        }
    }
    out
}

/// Turn number i of a head with number i + 32.
fn turn(head: &mut [f32], turns: &[f32]) {
    let (cos, sin) = turns.split_at(HEAD / 2);
    let (a, b) = head.split_at_mut(HEAD / 2);
    for (((a, b), cos), sin) in a.iter_mut().zip(b).zip(cos).zip(sin) {
        (*a, *b) = (*a * cos - *b * sin, *b * cos + *a * sin);
    }
}
