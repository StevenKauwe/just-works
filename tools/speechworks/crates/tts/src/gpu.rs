//! Native comparisons with Kokoro's channel-major CPU operations.
use crate::{
    kokoro::{Stft, adain_apply},
    nn::{Conv1d, ConvTranspose1d, DepthwiseUp, leaky_relu, upsample2},
};
use ndarray::{Array1, Array2, Array3, Axis, Slice};
use pollster::block_on;
use speechworks_gpu::{Activation, Buffer, F32Weight, Gpu, Pass, adain_stats_len};

fn gpu() -> Option<Gpu> {
    let result = block_on(jw_device::gpu())
        .and_then(|adapter| block_on(Gpu::new(adapter)).map_err(|e| e.to_string()));
    match result {
        Ok(g) => Some(g),
        Err(why) => {
            eprintln!("no GPU here: {why}");
            None
        }
    }
}

fn seeded() -> impl FnMut() -> f32 {
    let mut x = 0x12345678u32;
    move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        2. * (x as f32 / u32::MAX as f32) - 1.
    }
}
/// `x` `[ch][t]` as a time-major storage buffer the tests can also read back (`Gpu::upload`'s
/// buffers are for weights and inputs only).
fn upload(g: &Gpu, x: &Array2<f32>) -> Buffer {
    let b = g.buffer(x.len());
    g.write(&b, &x.t().iter().copied().collect::<Vec<_>>());
    b
}
fn run(g: &Gpu, y: &Buffer, n: usize, record: impl FnOnce(&mut Pass)) -> Vec<f32> {
    block_on(g.run(&mut vec![], y, &g.readback(n), n, record)).unwrap()
}
fn read(g: &Gpu, y: &Buffer, shape: (usize, usize), record: impl FnOnce(&mut Pass)) -> Array2<f32> {
    let (ch, t) = shape;
    Array2::from_shape_vec((t, ch), run(g, y, ch * t, record))
        .unwrap()
        .reversed_axes()
}
/// Asserts `max_abs <= bar[0]` and `rel_l2 <= bar[1]`, printing both.
fn measure(op: &str, cpu: &Array2<f32>, gpu: &Array2<f32>, bar: [f64; 2]) {
    assert_eq!(cpu.dim(), gpu.dim());
    let (mut max_abs, mut diff, mut norm) = (0f64, 0., 0.);
    for (&x, &y) in cpu.iter().zip(gpu) {
        let d = f64::from(x) - f64::from(y);
        max_abs = max_abs.max(d.abs());
        diff += d * d;
        norm += f64::from(x).powi(2);
    }
    let rel_l2 = (diff / norm).sqrt();
    println!("measured {op} max_abs={max_abs:e} rel_l2={rel_l2:e}");
    assert!(max_abs <= bar[0] && rel_l2 <= bar[1], "{op}");
}

#[test]
fn conv1d() {
    // [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 4.7e-4, 1.4e-4.
    const BAR: [f64; 2] = [2e-3, 6e-4];
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    for (ch, out, t, conv, leaky) in [
        (128, 128, 3001, [11, 1, 25, 5], None),
        (512, 512, 901, [3, 1, 1, 1], None),
        (22, 128, 7001, [12, 6, 3, 1], None),
        (128, 22, 3001, [7, 1, 3, 1], Some(0.01)),
    ] {
        let [k, stride, pad, dilation] = conv;
        let mut x = Array2::from_shape_fn((ch, t), |_| rand());
        let input = upload(&g, &x);
        if let Some(s) = leaky {
            leaky_relu(&mut x, s);
        }
        let w = Array3::from_shape_fn((out, ch, k), |_| rand() / ((ch * k) as f32).sqrt());
        let b = Array1::from_shape_fn(out, |_| rand());
        let l = g
            .linear_compact(
                &[&F32Weight {
                    dims: vec![k, ch, out],
                    data: w.as_slice().unwrap(),
                }],
                b.as_slice().unwrap(),
            )
            .unwrap();
        let cpu = Conv1d::new(w, Some(b), stride, pad, dilation).forward(x.view());
        let block = g.conv_block(ch, k, out).min(213);
        let col = g.buffer(block * (ch * k).next_multiple_of(32));
        let tmp = g.buffer(block * out);
        for accumulate in [false, true] {
            let initial = Array2::from_shape_fn(cpu.dim(), |_| rand());
            let y = upload(&g, &initial);
            let actual = read(&g, &y, cpu.dim(), |p| {
                p.conv1d(
                    &input, &l, &y, t, ch, conv, leaky, accumulate, &col, &tmp, block,
                )
            });
            let expected = if accumulate {
                &cpu + initial
            } else {
                cpu.clone()
            };
            measure(
                &format!("conv1d {ch}->{out} k={k} accumulate={accumulate}"),
                &expected,
                &actual,
                BAR,
            );
        }
    }
}

#[test]
fn adain() {
    // [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 3.1e-5, 2.3e-6.
    const BAR: [f64; 2] = [1.3e-4, 1e-5];
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    for (ch, t) in [(128, 50_001), (512, 301)] {
        let x = Array2::from_shape_fn((ch, t), |_| rand());
        let h = Array1::from_shape_fn(2 * ch, |_| rand());
        let alpha = Array1::from_shape_fn(ch, |_| 2. + rand());
        let input = upload(&g, &x);
        let style = g.upload(h.as_slice().unwrap()).unwrap();
        let a = g.upload(alpha.as_slice().unwrap()).unwrap();
        let stats = g.buffer(adain_stats_len(t, ch));
        let y = g.buffer(t * ch);
        for (name, act) in [
            ("none", Activation::None),
            ("leaky", Activation::LeakyRelu(0.2)),
            ("snake", Activation::Snake(&a)),
        ] {
            let snake = matches!(act, Activation::Snake(_));
            let mut cpu = adain_apply(&x, h.view(), snake.then_some(&alpha));
            if let Activation::LeakyRelu(s) = act {
                leaky_relu(&mut cpu, s);
            }
            let actual = read(&g, &y, x.dim(), |p| {
                p.adain(&input, &style, act, &y, t, ch, &stats)
            });
            measure(&format!("adain {name} ch={ch}"), &cpu, &actual, BAR);
        }
    }
}

// [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 7.0e-4, 1.8e-4.
const TRANSPOSE_GATHER_BAR: [f64; 2] = [3e-3, 8e-4];

#[test]
fn transpose_gather() {
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    for (ch, out, taps, stride, pad, t) in [(512, 256, 20, 10, 5, 401), (256, 128, 12, 6, 3, 4001)]
    {
        check_transpose(&g, &mut rand, (ch, out, taps, stride, pad, t));
    }
}

fn check_transpose(
    g: &Gpu,
    rand: &mut impl FnMut() -> f32,
    shape: (usize, usize, usize, usize, usize, usize),
) {
    let (ch, out, taps, stride, pad, t) = shape;
    let x = Array2::from_shape_fn((ch, t), |_| rand());
    let input = upload(g, &x);
    let w = Array3::from_shape_fn((ch, out, taps), |_| rand() / (ch as f32).sqrt());
    let b = Array1::from_shape_fn(out, |_| rand());
    let bias = g.upload(b.as_slice().unwrap()).unwrap();
    let rows = out * taps;
    let wt = w
        .view()
        .permuted_axes([2, 1, 0])
        .iter()
        .copied()
        .collect::<Vec<_>>();
    let l = g
        .linear_compact(
            &[&F32Weight {
                dims: vec![ch, rows],
                data: &wt,
            }],
            &vec![0.; rows],
        )
        .unwrap();
    let cpu = ConvTranspose1d::new(w, b, stride, pad)
        .unwrap()
        .forward(x.view());
    let z = g.buffer(t * rows);
    let y = g.buffer(cpu.len());
    let actual = read(g, &y, cpu.dim(), |p| {
        p.gemm(&input, &l, &z, t, speechworks_gpu::Epilogue::Bias);
        p.transpose_gather(&z, &y, t, out, taps, stride, pad, &bias);
    });
    measure(
        &format!("transpose_gather {ch}->{out}"),
        &cpu,
        &actual,
        TRANSPOSE_GATHER_BAR,
    );
}

#[test]
fn depthwise_up() {
    // [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 2.4e-7, 3.8e-8.
    const BAR: [f64; 2] = [1e-6, 2e-7];
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    let (ch, t) = (1090, 301);
    let x = Array2::from_shape_fn((ch, t), |_| rand());
    let w = Array2::from_shape_fn((ch, 3), |_| rand());
    let b = Array1::from_shape_fn(ch, |_| rand());
    let input = upload(&g, &x);
    let weight = g.upload(w.as_slice().unwrap()).unwrap();
    let bias = g.upload(b.as_slice().unwrap()).unwrap();
    let cpu = DepthwiseUp::new(w, b).forward(x.view());
    let y = g.buffer(cpu.len());
    let actual = read(&g, &y, cpu.dim(), |p| {
        p.depthwise_up(&input, &weight, &bias, &y, t, ch)
    });
    measure("depthwise_up", &cpu, &actual, BAR);
}

#[test]
fn istft() {
    // [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 1.4e-6, 2.3e-7.
    const BAR: [f64; 2] = [6e-6, 1e-6];
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    let frames = 20_001;
    let spec = Array2::from_shape_fn((22, frames), |_| 3. * rand());
    let input = upload(&g, &spec);
    let stft = Stft::new();
    let tables = g
        .upload(&[stft.window, stft.cos, stft.sin].concat())
        .unwrap();
    let mag = spec.slice_axis(Axis(0), Slice::from(..11)).mapv(f32::exp);
    let phase = spec.slice_axis(Axis(0), Slice::from(11..)).mapv(f32::sin);
    let cpu = Array1::from(stft.istft(mag.view(), phase.view())).insert_axis(ndarray::Axis(0));
    let y = g.buffer(cpu.len());
    let actual = read(&g, &y, cpu.dim(), |p| p.istft(&input, &tables, &y, frames));
    measure("istft", &cpu, &actual, BAR);
}

#[test]
fn upsample2_small() {
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    let (ch, t) = (17, 37);
    let x = Array2::from_shape_fn((ch, t), |_| rand());
    let input = upload(&g, &x);
    let cpu = upsample2(x.view());
    let y = g.buffer(cpu.len());
    let actual = read(&g, &y, cpu.dim(), |p| p.upsample2(&input, &y, t, ch));
    measure("upsample2", &cpu, &actual, [0.0, 0.0]);
    assert_eq!(cpu, actual);
}

#[test]
fn put_columns_small() {
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    let (ch, t) = (17, 37);
    let x = Array2::from_shape_fn((ch, t), |_| rand());
    let input = upload(&g, &x);
    let mut cpu = Array2::from_shape_fn((ch + 7, t), |_| rand());
    let y = upload(&g, &cpu);
    cpu.slice_axis_mut(Axis(0), Slice::from(3..3 + ch))
        .assign(&x);
    let actual = read(&g, &y, cpu.dim(), |p| {
        p.put_columns(&input, &y, t, ch, ch + 7, 3)
    });
    measure("put_columns", &cpu, &actual, [0.0, 0.0]);
    assert_eq!(cpu, actual);
}

#[test]
fn move_rows_small() {
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    let (ch, t) = (17, 37);
    let x = Array2::from_shape_fn((ch, t), |_| rand());
    let input = upload(&g, &x);
    // [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 0, 0: one f32 add, as on the CPU.
    const BAR: [f64; 2] = [0.0, 0.0];
    let mut cpu = Array2::from_shape_fn(x.dim(), |_| rand());
    let y = upload(&g, &cpu);
    let src = x.slice_axis(Axis(1), Slice::from(1..t - 4));
    cpu.slice_axis_mut(Axis(1), Slice::from(3..t - 2))
        .assign(&src);
    let actual = read(&g, &y, cpu.dim(), |p| {
        p.move_rows(&input, &y, 1, 3, t - 5, ch, false)
    });
    measure("move_rows", &cpu, &actual, [0.0, 0.0]);
    assert_eq!(cpu, actual);
    cpu.slice_axis_mut(Axis(1), Slice::from(3..t - 2))
        .scaled_add(1., &src);
    measure(
        "move_rows accumulate",
        &cpu,
        &read(&g, &y, cpu.dim(), |p| {
            p.move_rows(&input, &y, 1, 3, t - 5, ch, true)
        }),
        BAR,
    );
}

// [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 6.0e-8, 3.3e-8.
const AXPBY_BAR: [f64; 2] = [3e-7, 2e-7];

#[test]
fn axpby_small() {
    let Some(g) = gpu() else { return };
    check_axpby(&g, 17, 37);
}

#[test]
fn flat_kernels_past_the_dispatch_limit() {
    let Some(g) = gpu() else { return };
    check_axpby(&g, 1, 16_776_960 + 1_000);
    check_transpose(&g, &mut seeded(), (256, 128, 12, 6, 3, 24_000));
}

fn check_axpby(g: &Gpu, ch: usize, t: usize) {
    let mut rand = seeded();
    let x = Array2::from_shape_fn((ch, t), |_| rand());
    let input = upload(g, &x);
    let dst = Array2::from_shape_fn(x.dim(), |_| rand());
    let y = upload(g, &dst);
    let cpu = dst * 0.7 + &x * (-0.3);
    measure(
        "axpby",
        &cpu,
        &read(g, &y, x.dim(), |p| p.axpby(&y, &input, x.len(), 0.7, -0.3)),
        AXPBY_BAR,
    );
}

#[test]
fn leaky_small() {
    let Some(g) = gpu() else { return };
    let mut rand = seeded();
    let (ch, t) = (17, 37);
    let x = Array2::from_shape_fn((ch, t), |_| rand());
    let input = upload(&g, &x);
    // [max_abs, rel_l2]: 4x the worst measured on an M2 Max (Metal), 0, 0: one f32 product, as on the CPU.
    const BAR: [f64; 2] = [0.0, 0.0];
    let mut cpu = x;
    leaky_relu(&mut cpu, 0.2);
    measure(
        "leaky",
        &cpu,
        &read(&g, &input, cpu.dim(), |p| p.leaky(&input, cpu.len(), 0.2)),
        BAR,
    );
}
