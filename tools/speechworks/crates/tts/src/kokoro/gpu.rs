//! Kokoro vocoder recorded in a single GPU pass.
use super::{
    AdainResBlock, BINS, Conv1d, ConvTranspose1d, Decoder, HOP, Noise, SAMPLES_PER_FRAME,
    SnakeBlock,
};
use crate::{Error, Result};
use ndarray::{ArrayView1, ArrayView2};
use speechworks_gpu::{
    Activation, Buffer, Epilogue, F32Weight, Gpu, Groups, Linear, Pass, adain_stats_len,
};
use std::sync::Mutex;

struct Conv {
    l: Linear,
    conv: [usize; 4],
    ch: usize,
    out: usize,
}
impl Conv {
    fn new(g: &Gpu, c: &Conv1d) -> Result<Self> {
        let (k, out, ch) = c.w.dim();
        let data: Vec<_> =
            c.w.view()
                .permuted_axes([1, 2, 0])
                .iter()
                .copied()
                .collect();
        let bias = c.b.as_ref().map_or_else(|| vec![0.; out], |b| b.to_vec());
        let l = g.linear_compact(
            &[&F32Weight {
                dims: vec![k, ch, out],
                data: &data,
            }],
            &bias,
        )?;
        Ok(Self {
            l,
            conv: [k, c.stride, c.pad, c.dilation],
            ch,
            out,
        })
    }
}

struct Up {
    l: Linear,
    bias: Buffer,
    ch: usize,
    out: usize,
    taps: usize,
    stride: usize,
    pad: usize,
}
impl Up {
    fn new(g: &Gpu, u: &ConvTranspose1d) -> Result<Self> {
        let (rows, ch) = u.wt.dim();
        let out = u.b.len();
        let l = g.linear_compact(
            &[&F32Weight {
                dims: vec![ch, rows],
                data: u.wt.as_slice().unwrap(),
            }],
            &vec![0.; rows],
        )?;
        Ok(Self {
            l,
            bias: g.upload(&u.b.to_vec())?,
            ch,
            out,
            taps: rows / out,
            stride: u.stride,
            pad: u.pad,
        })
    }
}

struct Block {
    h1: Buffer,
    h2: Buffer,
    conv1: Conv,
    conv2: Conv,
    pool: Option<(Buffer, Buffer)>,
    shortcut: Option<Conv>,
}
impl Block {
    fn new(g: &Gpu, b: &AdainResBlock) -> Result<Self> {
        let conv1 = Conv::new(g, &b.conv1)?;
        let conv2 = Conv::new(g, &b.conv2)?;
        Ok(Self {
            h1: g.buffer(2 * conv1.ch),
            h2: g.buffer(2 * conv2.ch),
            conv1,
            conv2,
            pool: if let Some(u) = &b.pool {
                Some((
                    g.upload(&u.w.iter().copied().collect::<Vec<_>>())?,
                    g.upload(&u.b.to_vec())?,
                ))
            } else {
                None
            },
            shortcut: b.shortcut.as_ref().map(|c| Conv::new(g, c)).transpose()?,
        })
    }
}

struct SnakeLayer {
    h: Buffer,
    alpha: Buffer,
    conv: Conv,
}
struct Snake(Vec<[SnakeLayer; 2]>);
impl Snake {
    fn new(g: &Gpu, b: &SnakeBlock) -> Result<Self> {
        let layer = |c: &Conv1d, alpha: &ndarray::Array1<f32>| -> Result<SnakeLayer> {
            let conv = Conv::new(g, c)?;
            Ok(SnakeLayer {
                h: g.buffer(2 * conv.ch),
                alpha: g.upload(&alpha.to_vec())?,
                conv,
            })
        };
        Ok(Self(
            (0..3)
                .map(|i| {
                    Ok([
                        layer(&b.convs1[i], &b.alpha1[i])?,
                        layer(&b.convs2[i], &b.alpha2[i])?,
                    ])
                })
                .collect::<Result<_>>()?,
        ))
    }
}

pub(crate) struct GpuDecoder {
    gpu: Gpu,
    arena: Mutex<Option<Arena>>,
    f0: Conv,
    n: Conv,
    asr_res: Conv,
    blocks: Vec<Block>,
    noise_convs: Vec<Conv>,
    noise_res: Vec<Snake>,
    ups: Vec<Up>,
    resblocks: Vec<Snake>,
    post: Conv,
    tables: Buffer,
}

struct Sizes {
    samples: usize,
    t: [usize; 3],
    z: usize,
    stage: usize,
    stats: usize,
    input: usize,
    work: usize,
    spec: usize,
}

struct Arena {
    frames: usize,
    groups: Groups,
    read: Buffer,
    wave: Buffer,
    buffers: Buffers,
}
struct Buffers {
    asr: Buffer,
    curve: Buffer,
    noise: Buffer,
    har: Buffer,
    f0: Buffer,
    n: Buffer,
    res: Buffer,
    input: Buffer,
    x: Buffer,
    a: Buffer,
    b: Buffer,
    stage: Buffer,
    stack: Buffer,
    sources: [Buffer; 2],
    z: Buffer,
    spec: Buffer,
    col: Buffer,
    block_out: Buffer,
    stats: Buffer,
}

impl GpuDecoder {
    pub(crate) fn new(gpu: Gpu, d: &Decoder) -> Result<Self> {
        let g = &gpu;
        let generator = &d.generator;
        let st = &generator.stft;
        Ok(Self {
            f0: Conv::new(g, &d.f0_conv)?,
            n: Conv::new(g, &d.n_conv)?,
            asr_res: Conv::new(g, &d.asr_res)?,
            blocks: std::iter::once(&d.encode)
                .chain(&d.decode)
                .map(|b| Block::new(g, b))
                .collect::<Result<_>>()?,
            noise_convs: generator
                .noise_convs
                .iter()
                .map(|c| Conv::new(g, c))
                .collect::<Result<_>>()?,
            noise_res: generator
                .noise_res
                .iter()
                .map(|b| Snake::new(g, b))
                .collect::<Result<_>>()?,
            ups: generator
                .ups
                .iter()
                .map(|u| Up::new(g, u))
                .collect::<Result<_>>()?,
            resblocks: generator
                .resblocks
                .iter()
                .map(|b| Snake::new(g, b))
                .collect::<Result<_>>()?,
            post: Conv::new(g, &generator.conv_post)?,
            tables: g.upload(&[st.window, st.cos, st.sin].concat())?,
            gpu,
            arena: Mutex::new(None),
        })
    }

    fn style(&self, d: &Decoder, s: ArrayView1<f32>) {
        let write =
            |h: &Buffer, a: &super::AdaIn| self.gpu.write(h, a.0.vector(s).as_slice().unwrap());
        for (b, cpu) in self
            .blocks
            .iter()
            .zip(std::iter::once(&d.encode).chain(&d.decode))
        {
            write(&b.h1, &cpu.norm1);
            write(&b.h2, &cpu.norm2);
        }
        let generator = &d.generator;
        for (b, cpu) in self
            .noise_res
            .iter()
            .chain(&self.resblocks)
            .zip(generator.noise_res.iter().chain(&generator.resblocks))
        {
            for (i, [first, second]) in b.0.iter().enumerate() {
                write(&first.h, &cpu.adain1[i]);
                write(&second.h, &cpu.adain2[i]);
            }
        }
    }

    pub(crate) fn fits(&self, frames: usize) -> bool {
        self.sizes(frames).is_ok()
    }

    fn sizes(&self, f: usize) -> Result<Sizes> {
        let g = &self.gpu;
        let limit = g.max_binding() / 4;
        let too_long = || Error::Input("chunk is longer than this GPU can hold".into());
        let samples = f
            .checked_mul(SAMPLES_PER_FRAME)
            .filter(|&n| n <= limit)
            .ok_or_else(too_long)?;
        let t = [2 * f, 2 * f * self.ups[0].stride, samples / HOP + 1];
        let mut z = 0;
        let mut stage = 0;
        let mut stats = 0;
        for (i, u) in self.ups.iter().enumerate() {
            z = z.max(t[i].saturating_mul(u.taps * u.out));
            stage = stage.max(t[i + 1].saturating_mul(u.out));
            stats = stats.max(adain_stats_len(t[i + 1], u.out));
        }
        let mut input = 0;
        let mut work = stage;
        for b in &self.blocks {
            let ch = b.conv1.ch.max(b.conv2.ch).max(b.conv2.out);
            let rows = if b.pool.is_some() { 2 * f } else { f };
            input = input.max(f.saturating_mul(b.conv1.ch));
            work = work.max(rows.saturating_mul(ch));
            stats = stats.max(adain_stats_len(rows, ch));
        }
        let spec = t[2].saturating_mul(2 * BINS);
        // The joined input bounds each decoder input and skip tensor.
        if z.max(work).max(stats).max(spec) > limit {
            return Err(too_long());
        }
        Ok(Sizes {
            samples,
            t,
            z,
            stage,
            stats,
            input,
            work,
            spec,
        })
    }

    fn grow(&self, slot: &mut Option<Arena>, f: usize) -> Result<()> {
        if slot.as_ref().is_some_and(|a| a.frames >= f) {
            return Ok(());
        }
        let Sizes {
            samples,
            t,
            z,
            stage,
            stats,
            input,
            work,
            spec,
        } = self.sizes(f)?;
        let g = &self.gpu;
        let scratch = g.max_binding().min(64 << 20) / 4;
        let buf = |n| g.buffer(n);
        // Release the old buffers and cached bind groups before allocating larger ones.
        *slot = None;
        *slot = Some(Arena {
            frames: f,
            groups: vec![],
            read: g.readback(samples),
            wave: buf(samples),
            buffers: Buffers {
                asr: buf(f * self.asr_res.ch),
                curve: buf(2 * f),
                noise: buf(2 * f),
                har: buf(spec),
                f0: buf(f * self.f0.out),
                n: buf(f * self.n.out),
                res: buf(f * self.asr_res.out),
                input: buf(input),
                x: buf(work),
                a: buf(work),
                b: buf(work),
                stage: buf(stage),
                stack: buf(stage),
                sources: std::array::from_fn(|i| buf(t[i + 1] * self.ups[i].out)),
                z: buf(z),
                spec: buf(spec),
                col: buf(scratch),
                block_out: buf(scratch),
                stats: buf(stats),
            },
        });
        Ok(())
    }

    /// Run one aligned chunk. `d` must be the decoder passed to `new`.
    #[allow(clippy::await_holding_lock)] // Style writes and readback share the arena across calls.
    pub(crate) async fn forward(
        &self,
        d: &Decoder,
        asr: ArrayView2<'_, f32>,
        f0_curve: ArrayView1<'_, f32>,
        n: ArrayView1<'_, f32>,
        s: ArrayView1<'_, f32>,
        noise: &mut Noise,
    ) -> Result<Vec<f32>> {
        let f = asr.ncols();
        let mut slot = self.arena.lock().unwrap();
        self.grow(&mut slot, f)?;
        let arena = slot.as_mut().unwrap();
        let har = d.generator.stft.stft(&d.generator.source(f0_curve, noise));
        self.style(d, s);
        let g = &self.gpu;
        let b = &arena.buffers;
        g.write(&b.asr, &asr.t().iter().copied().collect::<Vec<_>>());
        g.write(&b.curve, &f0_curve.to_vec());
        g.write(&b.noise, &n.to_vec());
        g.write(&b.har, &har.t().iter().copied().collect::<Vec<_>>());
        let wave = &arena.wave;
        Ok(g.run(
            &mut arena.groups,
            wave,
            &arena.read,
            f * SAMPLES_PER_FRAME,
            |p| self.record(p, b, f, wave),
        )
        .await?)
    }
    fn record(&self, p: &mut Pass, b: &Buffers, f: usize, wave: &Buffer) {
        let conv = |p: &mut Pass, c: &Conv, x: &Buffer, y: &Buffer, t, add| {
            p.conv1d(
                x,
                &c.l,
                y,
                t,
                c.ch,
                c.conv,
                None,
                add,
                &b.col,
                &b.block_out,
                self.gpu.conv_block(c.ch, c.conv[0], c.out),
            );
        };
        conv(p, &self.f0, &b.curve, &b.f0, 2 * f, false);
        conv(p, &self.n, &b.noise, &b.n, 2 * f, false);
        let mut width = self.asr_res.ch;
        for (i, block) in self.blocks.iter().enumerate() {
            let ch = block.conv1.ch;
            let out = block.conv2.out;
            if i == 0 {
                p.put_columns(&b.asr, &b.input, f, width, ch, 0);
            } else {
                p.put_columns(&b.x, &b.input, f, width, ch, 0);
                p.put_columns(&b.res, &b.input, f, self.asr_res.out, ch, width);
                width += self.asr_res.out;
            }
            p.put_columns(&b.f0, &b.input, f, self.f0.out, ch, width);
            p.put_columns(&b.n, &b.input, f, self.n.out, ch, width + self.f0.out);

            let act = Activation::LeakyRelu(0.2);
            p.adain(&b.input, &block.h1, act, &b.a, f, ch, &b.stats);
            let (r, t) = if let Some((w, bias)) = &block.pool {
                p.depthwise_up(&b.a, w, bias, &b.b, f, ch);
                (&b.b, 2 * f)
            } else {
                (&b.a, f)
            };
            conv(p, &block.conv1, r, &b.x, t, false);
            p.adain(
                &b.x,
                &block.h2,
                Activation::LeakyRelu(0.2),
                &b.a,
                t,
                block.conv2.ch,
                &b.stats,
            );
            conv(p, &block.conv2, &b.a, &b.x, t, false);
            let mut sc = &b.input;
            if block.pool.is_some() {
                p.upsample2(sc, &b.a, f, ch);
                sc = &b.a;
            }
            if let Some(c) = &block.shortcut {
                conv(p, c, sc, &b.b, t, false);
                sc = &b.b;
            }
            let scale = std::f32::consts::FRAC_1_SQRT_2;
            p.axpby(&b.x, sc, t * out, scale, scale);
            width = out;
            if i == 0 {
                conv(p, &self.asr_res, &b.asr, &b.res, f, false);
            }
        }

        let snake = |p: &mut Pass, block: &Snake, x: &Buffer, t| {
            for [first, second] in &block.0 {
                p.adain(
                    x,
                    &first.h,
                    Activation::Snake(&first.alpha),
                    &b.a,
                    t,
                    first.conv.ch,
                    &b.stats,
                );
                conv(p, &first.conv, &b.a, &b.b, t, false);
                p.adain(
                    &b.b,
                    &second.h,
                    Activation::Snake(&second.alpha),
                    &b.a,
                    t,
                    second.conv.ch,
                    &b.stats,
                );
                conv(p, &second.conv, &b.a, x, t, true);
            }
        };
        let frames = f * SAMPLES_PER_FRAME / HOP + 1;
        let rows = [2 * f, 2 * f * self.ups[0].stride, frames];
        for (i, source) in b.sources.iter().enumerate() {
            conv(p, &self.noise_convs[i], &b.har, source, frames, false);
            snake(p, &self.noise_res[i], source, rows[i + 1]);
        }
        for (i, u) in self.ups.iter().enumerate() {
            let t = rows[i];
            let next = rows[i + 1];
            let len = next * u.out;
            p.leaky(&b.x, t * u.ch, 0.1);
            p.gemm(&b.x, &u.l, &b.z, t, Epilogue::Bias);
            let dst = if i == 1 { &b.a } else { &b.stage };
            p.transpose_gather(&b.z, dst, t, u.out, u.taps, u.stride, u.pad, &u.bias);
            if i == 1 {
                p.move_rows(dst, &b.stage, 1, 0, 1, u.out, false);
                p.move_rows(dst, &b.stage, 0, 1, next - 1, u.out, false);
            }
            p.axpby(&b.stage, &b.sources[i], len, 1., 1.);
            for j in 0..3 {
                p.move_rows(&b.stage, &b.stack, 0, 0, next, u.out, false);
                snake(p, &self.resblocks[3 * i + j], &b.stack, next);
                match j {
                    0 => p.move_rows(&b.stack, &b.x, 0, 0, next, u.out, false),
                    1 => p.axpby(&b.x, &b.stack, len, 1., 1.),
                    _ => p.axpby(&b.x, &b.stack, len, 1. / 3., 1. / 3.),
                }
            }
        }
        let c = &self.post;
        p.conv1d(
            &b.x,
            &c.l,
            &b.spec,
            frames,
            c.ch,
            c.conv,
            Some(0.01),
            false,
            &b.col,
            &b.block_out,
            self.gpu.conv_block(c.ch, c.conv[0], c.out),
        );
        p.istft(&b.spec, &self.tables, wave, frames);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::super::Output;
    use super::super::{Aligned, Kokoro, Voice, phoneme_id};
    use super::*;
    use jw_device::{Choice, Ran};
    use pollster::block_on;
    use std::time::Instant;

    const TEXTS: [&str; 3] = [
        "ðə lˈIthˌWs kˈipəɹ klˈImd ðə stˈɛɹz.",
        "ˌɔn ðə lˈæst nˈIt ʌv ˈɔTəm, ðə lˈIthˌWs kˈipəɹ klˈImd ðə nˈɛɹO stˈɛɹz əɡˈɛn, kˈWntɪŋ ˈiʧ stˈɛp əlˈWd, bəkˈʌz ðə stˈɔɹm hæd tˈAkən ðə pˈWəɹ ænd ðə lˈæmp wʊd hæv tə bi wˈWnd bI hˈænd ˌʌntˈɪl mˈɔɹnɪŋ.",
        "ʃˌi hæd kˈɛpt ðə lˈIt fɔɹ θˈɜɹTi jˈɪɹz, θɹu fˈɔɡ ænd ɡˈAl ænd ðə lˈɔŋ ɡɹˈA kˈɑmz ʌv sˈʌməɹ, ænd ɪn ˈɔl ðæt tˈIm ʃi hæd nˈɛvəɹ wˈʌns lˈɛt ɪt ɡˌO dˈɑɹk; tənˈIt, wɪð ðə sˈi θɹˈOɪŋ ɪtsˈɛlf əɡˈɛnst ðə ɹˈɑks bəlˈO ænd ðə ɡlˈæs ɹˈæTəlɪŋ ɪn ɪts fɹˈAm, ʃi mˈɛnt tə kˈip ðæt pɹˈɑməs wˈʌn mˈɔɹ tˈIm, wəTˈɛvəɹ ðə kˈɔst tə hɜɹ tˈIəɹd ʃˈOldəɹz ænd hɜɹ ˈAkɪŋ nˈiz.",
    ];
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
    fn fixtures(choice: Choice) -> (Kokoro, Voice) {
        let dir = std::path::PathBuf::from(std::env::var("SPEECHWORKS_TTS_FIXTURES").unwrap());
        (
            block_on(Kokoro::from_pth(
                &std::fs::read(dir.join("kokoro-v1_0.pth")).unwrap(),
                choice,
            ))
            .unwrap(),
            Voice::from_pt(&std::fs::read(dir.join("af_heart.pt")).unwrap()).unwrap(),
        )
    }
    fn chunk<'a>(model: &Kokoro, voice: &'a Voice, text: &str) -> (Aligned, ArrayView1<'a, f32>) {
        let ids: Vec<_> = text.chars().filter_map(phoneme_id).collect();
        let style = voice.style(text.chars().count());
        (
            model.align(&ids, style, 1.).unwrap(),
            style.slice_axis_move(ndarray::Axis(0), ndarray::Slice::from(..128)),
        )
    }
    fn run(g: &GpuDecoder, d: &Decoder, a: &Aligned, s: ArrayView1<f32>) -> Vec<f32> {
        block_on(g.forward(
            d,
            a.asr.view(),
            a.f0.view(),
            a.n.view(),
            s,
            &mut Noise::new(7),
        ))
        .unwrap()
    }
    // Measured on an M2 Max (Metal): 58.3, 55.1 and 55.2 dB, largest sample difference 3.7e-3 (the GEMM reads
    // weights as f16). One resblock stack averaged with 0.34 for 1/3 (a 1% gain error in a third of the signal)
    // gives 31.2 to 31.8 dB and 1.4e-2 to 1.8e-2. Bars halfway: 43 dB, and 7e-3 (on a log scale).
    const SNR_BAR: f64 = 43.0;
    fn metrics(reference: Vec<f32>, actual: Vec<f32>) -> (f64, f64) {
        assert_eq!(reference.len(), actual.len());
        let (mut power, mut error, mut max_abs) = (0., 0., 0.0_f64);
        for (x, y) in reference.into_iter().zip(actual) {
            let x = f64::from(x);
            let diff = x - f64::from(y);
            power += x * x;
            error += diff * diff;
            max_abs = max_abs.max(diff.abs());
        }
        let snr = 10. * (power / error).log10();
        (snr, max_abs)
    }

    fn speak(model: &Kokoro, voice: &Voice, text: &str) -> Result<Output> {
        let ids: Vec<_> = text.chars().filter_map(phoneme_id).collect();
        block_on(model.synthesize(
            &ids,
            voice.style(text.chars().count()),
            1.,
            &mut Noise::new(7),
        ))
    }

    #[test]
    #[ignore = "needs the pinned Kokoro model in $SPEECHWORKS_TTS_FIXTURES and a GPU"]
    fn auto_speaks_on_the_gpu_and_matches_the_cpu() {
        let (auto, voice) = fixtures(Choice::Auto);
        assert!(matches!(auto.device(), Ran::Gpu { .. }));
        let (cpu, _) = fixtures(Choice::Cpu);
        for text in TEXTS {
            let reference = speak(&cpu, &voice, text).unwrap();
            let actual = speak(&auto, &voice, text).unwrap();
            assert!(matches!(auto.device(), Ran::Gpu { .. }));
            let decoder = auto.gpu.lock().unwrap().clone();
            assert!(
                decoder.is_some_and(|d| d.arena.lock().unwrap().is_some()),
                "the GPU decoded it"
            );
            assert_eq!(reference.durations, actual.durations);
            let (snr, _) = metrics(reference.audio, actual.audio);
            assert!(snr >= SNR_BAR, "{snr} dB");
        }
    }

    fn lose_gpu(model: &Kokoro) {
        model
            .gpu
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .gpu
            .destroy_for_test();
    }

    #[test]
    #[ignore = "needs the pinned Kokoro model in $SPEECHWORKS_TTS_FIXTURES and a GPU"]
    fn a_lost_gpu_falls_back_to_the_cpu_under_auto() {
        let (auto, voice) = fixtures(Choice::Auto);
        lose_gpu(&auto);
        let actual = speak(&auto, &voice, TEXTS[0]).unwrap();
        assert!(matches!(auto.device(),Ran::Cpu{why,..} if why.starts_with("the GPU failed")));
        assert!(auto.gpu.lock().unwrap().is_none());
        let (cpu, _) = fixtures(Choice::Cpu);
        assert_eq!(actual.audio, speak(&cpu, &voice, TEXTS[0]).unwrap().audio);
    }

    #[test]
    #[ignore = "needs the pinned Kokoro model in $SPEECHWORKS_TTS_FIXTURES and a GPU"]
    fn a_lost_gpu_is_an_error_under_gpu() {
        let (model, voice) = fixtures(Choice::Gpu);
        lose_gpu(&model);
        assert!(speak(&model, &voice, TEXTS[0]).is_err());
    }

    #[test]
    #[ignore = "needs the pinned Kokoro model in $SPEECHWORKS_TTS_FIXTURES and a GPU"]
    fn the_gpu_decoder_speaks_as_the_cpu() {
        const MAX_ABS_BAR: f64 = 7e-3;
        let Some(g) = gpu() else { return };
        let (model, voice) = fixtures(Choice::Cpu);
        let d = &model.decoder;
        let g = GpuDecoder::new(g, d).unwrap();
        for text in TEXTS {
            let n = text.chars().count();
            let (a, s) = chunk(&model, &voice, text);
            let cpu = || d.forward(a.asr.view(), a.f0.view(), a.n.view(), s, &mut Noise::new(7));
            let gpu = || run(&g, d, &a, s);
            cpu();
            gpu();
            let start = Instant::now();
            let reference = cpu();
            let cpu_s = start.elapsed().as_secs_f64();
            let start = Instant::now();
            let actual = gpu();
            let gpu_s = start.elapsed().as_secs_f64();
            eprintln!("timing kokoro {n} phonemes: cpu {cpu_s} gpu {gpu_s}");
            let (snr, max_abs) = metrics(reference, actual);
            eprintln!("measured kokoro gpu {n} phonemes: snr {snr} max_abs {max_abs}");
            assert!(snr >= SNR_BAR && max_abs <= MAX_ABS_BAR);
        }
    }
    #[test]
    #[ignore = "needs the pinned Kokoro model in $SPEECHWORKS_TTS_FIXTURES and a GPU"]
    fn the_gpu_decoder_reuses_its_arena() {
        let Some(g) = gpu() else { return };
        let (model, voice) = fixtures(Choice::Cpu);
        let d = &model.decoder;
        let g = GpuDecoder::new(g, d).unwrap();
        let (long, l) = chunk(&model, &voice, TEXTS[2]);
        let (short, s) = chunk(&model, &voice, TEXTS[0]);
        let first = run(&g, d, &long, l);
        let middle = run(&g, d, &short, s);
        assert_eq!(first, run(&g, d, &long, l));
        drop(g.arena);
        let fresh = GpuDecoder::new(g.gpu, d).unwrap();
        assert_eq!(middle, run(&fresh, d, &short, s));
    }
}
