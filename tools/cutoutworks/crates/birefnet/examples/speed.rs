//! How long the network takes on every core and on the GPU, and how far the two answers
//! are apart:
//! `cargo run --release -p birefnet --example speed -- birefnet-v2-fp4.safetensors [cpu|gpu] [side] [input.f32]`
//!
//! The picture is a drawn ball unless a file is given: side × side × 3 raw 32-bit floats, as the network takes them.
use std::time::Instant;

const TIMES: usize = 4;

/// A lit ball on a plain wall, as the network takes it.
fn ball(side: usize) -> Vec<f32> {
    let mut picture = Vec::with_capacity(side * side * 3);
    for i in 0..side * side {
        let at = |v: usize, middle: f32| (v as f32 / side as f32 - middle) / 0.3;
        let (x, y) = (at(i % side, 0.42), at(i / side, 0.45));
        let out = x * x + y * y;
        let light = 0.25 + 0.75 * (0.6 * (1. - out).max(0.).sqrt() - 0.45 * x - 0.6 * y).max(0.);
        let colour = if out < 1. {
            [0.95, 0.42, 0.1].map(|c| c * light)
        } else {
            [0.45, 0.55, 0.62]
        };
        for (c, (mean, spread)) in
            colour
                .iter()
                .zip([(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)])
        {
            picture.push((c - mean) / spread);
        }
    }
    picture
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(file) = args.first() else {
        return Err("which weights file?".into());
    };
    let device = args.get(1).map_or("both", String::as_str);
    let side = args
        .get(2)
        .map_or(1024, |s| s.parse().expect("a side in pixels"));
    let weights = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let picture = match args.get(3) {
        Some(file) => {
            let bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect()
        }
        None => ball(side),
    };
    let mut answers = Vec::new();
    if device != "gpu" {
        let started = Instant::now();
        let network = birefnet::Network::load(&weights)?;
        println!(
            "CPU, {} threads: loaded in {:.2?}",
            rayon::current_num_threads(),
            started.elapsed()
        );
        for time in 0..TIMES {
            let started = Instant::now();
            let answer = network.run(picture.clone(), side, side);
            println!("  {:.3?}", started.elapsed());
            if time == 0 {
                answers.push(answer);
            }
        }
    }
    if device != "cpu" {
        let adapter = pollster::block_on(jw_device::gpu())?;
        let name = adapter.get_info().name;
        let started = Instant::now();
        let network = pollster::block_on(birefnet::gpu::Network::load(adapter, &weights))?;
        println!("{name}: loaded in {:.2?}", started.elapsed());
        for time in 0..TIMES {
            let started = Instant::now();
            let answer = pollster::block_on(network.run(&picture, side, side))?;
            println!("  {:.3?}", started.elapsed());
            if time == 0 {
                answers.push(answer);
            }
        }
    }
    if let [a, b] = answers.as_slice() {
        let share = |v: &f32| 1. / (1. + (-v).exp());
        let off = a
            .iter()
            .zip(b)
            .map(|(a, b)| f64::from((share(a) - share(b)).abs()))
            .sum::<f64>();
        let both = a
            .iter()
            .zip(b)
            .filter(|(a, b)| **a > 0. && **b > 0.)
            .count();
        let any = a
            .iter()
            .zip(b)
            .filter(|(a, b)| **a > 0. || **b > 0.)
            .count();
        println!(
            "the masks are {:.2e} apart, overlap {:.4}",
            off / a.len() as f64,
            both as f64 / any as f64
        );
    }
    Ok(())
}
