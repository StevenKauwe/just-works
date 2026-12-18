//! The GPU backend: the same strokes, laid by the graphics card.
//!
//! The CPU still plans every stroke (`Painting::stroke` works out everything that is the same for the whole
//! stroke: its colours after premix and fade, the pigment-mixing table, what the brush picked up from the plain
//! picture, its mask). With a [`Recorder`] on the painting, those finished strokes are written down instead of laid.
//! At the end of the frame they are binned, in order, into 16 x 16 tiles, and one GPU thread per pixel walks its
//! tile's strokes in order, doing for its own pixel exactly what the CPU loop does. A pixel only ever reads and
//! writes itself, and the plain picture the brushes pick up from stays on the CPU (it is captured into each stroke
//! when it is planned), so the order per pixel, and therefore the painting, is the CPU's.
//!
//! What can differ: the GPU's `sin`, `exp`, `pow` and division are not bit-for-bit the CPU library's, so a pixel can
//! differ in the last bits, and very rarely a pixel right at a threshold (the edge of a bristle, the end of a stroke)
//! falls the other way. The CPU engine stays the reference; the tests run on the GPU with `OIL_TEST_BACKEND=gpu`.
//!
//! Waiting for the GPU: opening the device and reading the canvas back are `async` (`open`, `render_async`), with one
//! copy of the work for both platforms. Natively the device is polled until the work is done, so the future is ready
//! the first time it is polled and `render` is just `pollster::block_on` of it. In a browser nothing may block (the
//! mapping only completes when the browser's event loop runs), so the canvas page awaits it in its Web Worker; the
//! browser's own WebGPU is then the driver, and a lost device or rejected work comes back as an error (the page
//! paints that frame on the CPU) instead of a panic.

/// One planned stroke (or, with `kind == 1`, a full-frame glaze; with `kind == 2`, a glaze over one shape's mask),
/// as the GPU reads it. All scalars, 4 bytes each.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Cmd {
    pub cx: f32,
    pub cy: f32,
    pub sn: f32,
    pub cs: f32,
    pub len: f32,
    pub width: f32,
    pub bend: f32,
    pub along: f32,
    pub span0: f32,
    pub span1: f32,
    pub opacity: f32,
    pub pickup: f32,
    pub load: f32,
    pub col: [f32; 3],
    pub alt: [f32; 3],
    pub under: [f32; 3],
    pub nb: f32,
    pub marks: f32,
    pub lips: f32,
    pub edge_soft: f32,
    pub whole_len: f32,
    pub end_w: f32,
    pub slant_k: f32,
    pub slant_c: f32,
    pub ridge_k: f32,
    pub size_k: f32,
    pub knife_k: f32,
    pub z: f32,
    pub half_max: f32,
    pub id: u32,
    /// 0 flat, 1 filbert, 2 round, 3 knife
    pub tool: u32,
    pub pigment: u32,
    /// index of the first of this stroke's 18 pigment-table colours (x 3 floats)
    pub worked: u32,
    /// mask: offset into the mask buffer, origin, size (w = 0: no mask)
    pub mask_off: u32,
    pub mask_ox: i32,
    pub mask_oy: i32,
    pub mask_w: u32,
    pub mask_h: u32,
    pub x0: i32,
    pub x1: i32,
    pub y0: i32,
    pub y1: i32,
    /// 0 stroke, 1 glaze (col = the glaze colour, opacity = its strength), 2 a shape's glaze (col = the factors
    /// the paint below is multiplied by, under the mask handed over; cx, cy, sn, cs, z, id: its brushed grain) or,
    /// with tool = 1, light falling on it (col near the light, alt at its reach, opacity at most), or with tool = 2 a shadow (col = the shadow
    /// colour, bend = how much of it is worked in, along = the value step)
    pub kind: u32,
    /// A resolved visible region, independent of the complete shape used to plan strokes.
    pub clip_off: u32,
    pub clip_ox: i32,
    pub clip_oy: i32,
    pub clip_w: u32,
    pub clip_h: u32,
    /// cut ends (`Stroke::end`): 1 with `end_k` the tangent of the angle, 0 the brush's own
    pub end_cut: u32,
    pub end_k: f32,
    pub ridges: f32,
    pub _pad: [u32; 7],
}
// SAFETY: Cmd is repr(C), made only of f32/u32/i32 (and arrays of them), with no padding (64 x 4 bytes).
const _: () = assert!(std::mem::size_of::<Cmd>() == 64 * 4);

/// The strokes of one frame, in the order they were planned, and what they need.
pub(crate) struct Recorder {
    pub canvas: [usize; 2],
    /// The first stroke this recorder could not lay makes the whole render fail.
    pub(super) refused: Option<String>,
    last_worked: Option<([[[f32; 3]; 9]; 2], u32)>,
    pub initial_thick: Option<Vec<f32>>,
    pub cmds: Vec<Cmd>,
    /// Masks, losslessly in 16 x 16 blocks: per mask a table with one entry per block (0: all 0.0, 1: all 1.0,
    /// n >= 2: the block's 256 values start at index n - 2 of this same buffer, as f32 bits). Big shapes are
    /// almost all inside or outside, so this is a fraction of the bytes of the plain mask.
    pub masks: Vec<u32>,
    pub worked: Vec<f32>,
    /// the mask most recently handed over by `use_mask`: its offset, origin and size
    pub mask: Option<(u32, [i32; 2], [usize; 2])>,
    /// per stroke: the tile rows it can touch, with the x range in each (for binning)
    pub bands: Vec<Vec<(u32, i32, i32)>>,
    /// the canvas before the first stroke (the toned ground)
    pub ground: Vec<[f32; 3]>,
}

impl Recorder {
    pub fn new(ground: Vec<[f32; 3]>) -> Recorder {
        Recorder {
            canvas: [super::WI, super::HI],
            refused: None,
            last_worked: None,
            initial_thick: None,
            cmds: vec![],
            masks: vec![],
            worked: vec![],
            mask: None,
            bands: vec![],
            ground,
        }
    }
    /// The first `n` commands on the same ground, with their mask and pigment offsets intact.
    pub(crate) fn first(&self, n: usize) -> Recorder {
        Recorder {
            canvas: self.canvas,
            refused: self.refused.clone(),
            last_worked: self.last_worked,
            initial_thick: self.initial_thick.clone(),
            cmds: self.cmds[..n].to_vec(),
            masks: self.masks.clone(),
            worked: self.worked.clone(),
            mask: self.mask,
            bands: self.bands[..n].to_vec(),
            ground: self.ground.clone(),
        }
    }
    /// The mask the next strokes are clipped to (a shape's, from `paint_form`).
    pub fn use_mask(&mut self, m: &[f32], o: [i32; 2], sz: [usize; 2]) {
        self.mask = Some(self.store_mask(m, o, sz));
    }
    /// Store a region without replacing the current stroke's shape mask.
    pub fn store_mask(
        &mut self,
        m: &[f32],
        o: [i32; 2],
        sz: [usize; 2],
    ) -> (u32, [i32; 2], [usize; 2]) {
        let (bw, bh) = (sz[0].div_ceil(TILE), sz[1].div_ceil(TILE));
        let off = self.masks.len();
        self.masks.resize(off + bw * bh, 0);
        for by in 0..bh {
            for bx in 0..bw {
                let at = |x: usize, y: usize| -> f32 {
                    let (px, py) = (bx * TILE + x, by * TILE + y);
                    if px < sz[0] && py < sz[1] {
                        m[py * sz[0] + px]
                    } else {
                        0.0
                    }
                };
                let (mut zero, mut one) = (true, true);
                for y in 0..TILE {
                    for x in 0..TILE {
                        let v = at(x, y);
                        zero &= v.to_bits() == 0f32.to_bits();
                        one &= v.to_bits() == 1f32.to_bits();
                    }
                }
                self.masks[off + by * bw + bx] = if zero {
                    0
                } else if one {
                    1
                } else {
                    let data = self.masks.len() as u32;
                    for y in 0..TILE {
                        for x in 0..TILE {
                            self.masks.push(at(x, y).to_bits());
                        }
                    }
                    data + 2
                };
            }
        }
        (off as u32, o, sz)
    }
    pub fn push(
        &mut self,
        mut c: Cmd,
        worked: Option<&[[[f32; 3]; 9]; 2]>,
        bands: Vec<(u32, i32, i32)>,
    ) {
        if let Some(w) = worked {
            if let Some((old, offset)) = &self.last_worked
                && old == w
            {
                c.worked = *offset;
            } else {
                c.worked = (self.worked.len() / 3) as u32;
                for side in w {
                    for rgb in side {
                        self.worked.extend_from_slice(rgb);
                    }
                }
                self.last_worked = Some((*w, c.worked));
            }
        }
        self.cmds.push(c);
        self.bands.push(bands);
    }
    /// A glaze over the mask handed over last (`use_mask`): the paint below multiplied by `tint` where the mask
    /// covers it, with a faint brushed grain along `dir` (sin, cos) from `anchor`.
    /// `mode` 0 a glaze (`tint` multiplies the paint), 1 light falling on it (`light_on`: `tint` near the light, `alt`
    /// at its reach, `a` at most), 2 a shadow
    /// (`tint` is the shadow colour, worked in by `mix` with the value taken down by `step`).
    #[allow(clippy::too_many_arguments)]
    pub fn glaze_area(
        &mut self,
        tint: [f32; 3],
        anchor: [f32; 2],
        dir: [f32; 2],
        z: f32,
        id: u32,
        mode: u32,
        mix: f32,
        step: f32,
        alt: [f32; 3],
        a: f32,
    ) {
        let (off, o, sz) = self
            .mask
            .expect("a shape's glaze needs its mask handed over first (Recorder::use_mask)");
        let (x0, y0) = (o[0].max(0), o[1].max(0));
        let (x1, y1) = (
            (o[0] + sz[0] as i32 - 1).min(self.canvas[0] as i32 - 1),
            (o[1] + sz[1] as i32 - 1).min(self.canvas[1] as i32 - 1),
        );
        if x1 < x0 || y1 < y0 {
            return;
        }
        let c = Cmd {
            col: tint,
            cx: anchor[0],
            cy: anchor[1],
            sn: dir[0],
            cs: dir[1],
            z,
            id,
            kind: 2,
            tool: mode,
            bend: mix,
            along: step,
            alt,
            opacity: a,
            mask_off: off,
            mask_ox: o[0],
            mask_oy: o[1],
            mask_w: sz[0] as u32,
            mask_h: sz[1] as u32,
            x0,
            x1,
            y0,
            y1,
            ..Default::default()
        };
        let bands = ((y0 as usize / TILE) as u32..=(y1 as usize / TILE) as u32)
            .map(|t| (t, x0, x1))
            .collect();
        self.cmds.push(c);
        self.bands.push(bands);
    }
    pub fn glaze(&mut self, col: [f32; 3], k: f32) {
        let c = Cmd {
            col,
            opacity: k,
            kind: 1,
            x0: 0,
            x1: self.canvas[0] as i32 - 1,
            y0: 0,
            y1: self.canvas[1] as i32 - 1,
            ..Default::default()
        };
        let bands = (0..self.canvas[1].div_ceil(TILE) as u32)
            .map(|t| (t, 0, self.canvas[0] as i32 - 1))
            .collect();
        self.cmds.push(c);
        self.bands.push(bands);
    }
}

pub(crate) const TILE: usize = 16;

/// Bin the strokes into tiles, in order: per tile, the indices of the strokes that can touch it.
pub(crate) fn bin(r: &Recorder) -> (Vec<u32>, Vec<u32>) {
    let (tw, th) = (r.canvas[0].div_ceil(TILE), r.canvas[1].div_ceil(TILE));
    let mut lists: Vec<Vec<u32>> = vec![vec![]; tw * th];
    for (i, bands) in r.bands.iter().enumerate() {
        for &(ty, lo, hi) in bands {
            for tx in
                (lo.max(0) as usize / TILE)..=((hi.max(0) as usize).min(r.canvas[0] - 1) / TILE)
            {
                lists[ty as usize * tw + tx].push(i as u32);
            }
        }
    }
    let mut offsets = Vec::with_capacity(lists.len() + 1);
    let mut entries = Vec::new();
    offsets.push(0u32);
    for l in &lists {
        entries.extend_from_slice(l);
        offsets.push(entries.len() as u32);
    }
    if entries.is_empty() {
        entries.push(0);
    }
    (offsets, entries)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use backend::render;
pub(crate) use backend::{open, open_ran, render_async, render_lit_async};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Lighting {
    pub canvas: [u32; 2],
    pub origin: [u32; 2],
    pub size: [u32; 2],
    pub offset: [u32; 2],
    pub weave: f32,
    pub body: f32,
    pub view: f32,
    pub varnish: f32,
    pub weave_grain: u32,
    pub pad0: u32,
    pub pad1: u32,
    pub pad2: u32,
}
const _: () = assert!(size_of::<Lighting>() == 64);

mod backend {
    use super::*;
    use jw_device::wgpu;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Waker};
    use wgpu::util::DeviceExt;

    struct Canvas {
        size: [usize; 2],
        col: wgpu::Buffer,
        thick: wgpu::Buffer,
        lighting: wgpu::Buffer,
        lit: wgpu::Buffer,
        col_read: wgpu::Buffer,
        thick_read: wgpu::Buffer,
        lit_read: wgpu::Buffer,
        bind: wgpu::BindGroup,
    }

    struct Gpu {
        light: wgpu::ComputePipeline,
        canvases: Mutex<Vec<Canvas>>,
        device: wgpu::Device,
        queue: wgpu::Queue,
        pipeline: wgpu::ComputePipeline,
        fast_pipelines: Vec<([usize; 2], wgpu::ComputePipeline)>,
        layout: wgpu::BindGroupLayout,
        /// set by wgpu when the device goes away (a driver reset, the browser reclaiming it): the next `open`
        /// makes a new one
        lost: Arc<AtomicBool>,
        /// What this GPU is, for reports.
        ran: jw_device::Ran,
    }

    /// The device every frame uses, made by the first `open`.
    static GPU: Mutex<Option<Arc<Gpu>>> = Mutex::new(None);

    impl Gpu {
        fn give(&self, c: Canvas) {
            self.canvases
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(c);
        }
        fn take(&self, size: [usize; 2]) -> Canvas {
            {
                let mut pool = self.canvases.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(i) = pool.iter().rposition(|c| c.size == size) {
                    return pool.swap_remove(i);
                }
            }
            use wgpu::BufferUsages as U;
            let make = |label: &str, size, usage| {
                self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: false,
                })
            };
            let bytes = (size[0] * size[1] * 4) as u64;
            let rw = U::STORAGE | U::COPY_SRC | U::COPY_DST;
            let read = U::MAP_READ | U::COPY_DST;
            let col = make("col", bytes * 3, rw);
            let thick = make("thick", bytes, rw);
            let lighting = make("lighting", 64, U::UNIFORM | U::COPY_DST);
            let lit = make("lit", bytes, U::STORAGE | U::COPY_SRC);
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lighting"),
                layout: &self.light.get_bind_group_layout(0),
                entries: &[(5, &col), (6, &thick), (7, &lighting), (8, &lit)].map(
                    |(binding, b)| wgpu::BindGroupEntry {
                        binding,
                        resource: b.as_entire_binding(),
                    },
                ),
            });
            Canvas {
                size,
                col,
                thick,
                lighting,
                lit,
                bind,
                col_read: make("col read", bytes * 3, read),
                thick_read: make("thick read", bytes, read),
                lit_read: make("lit read", bytes, read),
            }
        }

        async fn new(adapter: wgpu::Adapter) -> Result<Gpu, String> {
            let info = adapter.get_info();
            let limits = adapter.limits();
            let (device, queue) = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("oil"),
                    required_limits: limits,
                    ..Default::default()
                })
                .await
                .map_err(|e| format!("no GPU device ({e})"))?;
            let lost = Arc::new(AtomicBool::new(false));
            let flag = lost.clone();
            device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Relaxed));
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("oil strokes"),
                source: wgpu::ShaderSource::Wgsl(include_str!("strokes.wgsl").into()),
            });
            let entry = |b: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
                binding: b,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("oil"),
                entries: &[
                    entry(0, true),
                    entry(1, true),
                    entry(2, true),
                    entry(3, true),
                    entry(4, true),
                    entry(5, false),
                    entry(6, false),
                ],
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("oil"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("oil strokes"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
            let fast_pipelines = [[480, 270], [960, 540], [1280, 720]]
                .into_iter()
                .map(|canvas| {
                    let pipeline =
                        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                            label: Some("photo strokes at selected resolution"),
                            layout: Some(&pl),
                            module: &module,
                            entry_point: Some("main"),
                            compilation_options: wgpu::PipelineCompilationOptions {
                                constants: &[("WI", canvas[0] as f64), ("HI", canvas[1] as f64)],
                                ..Default::default()
                            },
                            cache: None,
                        });
                    (canvas, pipeline)
                })
                .collect();
            let mut uniform = entry(7, false);
            uniform.ty = wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            };
            let light_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("lighting"),
                entries: &[entry(5, false), entry(6, false), uniform, entry(8, false)],
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("lighting"),
                bind_group_layouts: &[Some(&light_layout)],
                immediate_size: 0,
            });
            let light = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("lighting"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some("light"),
                compilation_options: Default::default(),
                cache: None,
            });
            Ok(Gpu {
                light,
                canvases: Mutex::new(Vec::new()),
                device,
                queue,
                pipeline,
                fast_pipelines,
                layout,
                lost,
                ran: jw_device::Ran::gpu(&info),
            })
        }
    }

    fn current() -> Option<Arc<Gpu>> {
        GPU.lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .filter(|g| !g.lost.load(Ordering::Relaxed))
    }

    /// Open a GPU device on this adapter, replacing any previous device.
    pub(crate) async fn open(adapter: wgpu::Adapter) -> Result<jw_device::Ran, String> {
        let g = Arc::new(Gpu::new(adapter).await?);
        let ran = g.ran.clone();
        *GPU.lock().unwrap_or_else(|e| e.into_inner()) = Some(g);
        Ok(ran)
    }
    /// What the open GPU is, unless none is open or it was lost.
    pub(crate) fn open_ran() -> Option<jw_device::Ran> {
        current().map(|g| g.ran.clone())
    }

    /// A value a wgpu callback hands over later, as a future (no executor of its own: whoever awaits drives it).
    struct Later<T>(Arc<Mutex<(Option<T>, Option<Waker>)>>);
    fn later<T: Send + 'static>() -> (impl FnOnce(T) + Send + 'static, Later<T>) {
        let slot = Arc::new(Mutex::new((None, None::<Waker>)));
        let tx = slot.clone();
        let send = move |v: T| {
            let mut s = tx.lock().unwrap_or_else(|e| e.into_inner());
            s.0 = Some(v);
            if let Some(w) = s.1.take() {
                w.wake();
            }
        };
        (send, Later(slot))
    }
    impl<T> Future for Later<T> {
        type Output = T;
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
            let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
            match s.0.take() {
                Some(v) => Poll::Ready(v),
                None => {
                    s.1 = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
        }
    }

    /// Lay the recorded strokes on the GPU, blocking until they are read back (native only): the canvas colour
    /// and paint thickness. The same work as [`render_async`], which a browser has to use.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn render(r: &Recorder) -> Result<(Vec<[f32; 3]>, Vec<f32>), String> {
        pollster::block_on(render_async(r))
    }

    /// Lay the recorded strokes on the GPU and read them back: the canvas colour and paint thickness. Nothing in
    /// here blocks in a browser: the readback completes when the browser resolves the mapping and wakes the
    /// awaiting task. Natively the device is polled until the work is done, so the future is ready when first
    /// polled. An error if the device is lost or rejects the work.
    pub(crate) async fn render_async(r: &Recorder) -> Result<(Vec<[f32; 3]>, Vec<f32>), String> {
        match submit(r, None).await? {
            Output::Paint(c, t) => Ok((c, t)),
            _ => unreachable!(),
        }
    }
    pub(crate) async fn render_lit_async(
        r: &Recorder,
        light: &Lighting,
    ) -> Result<Vec<u8>, String> {
        match submit(r, Some(light)).await? {
            Output::Lit(rgb) => Ok(rgb),
            _ => unreachable!(),
        }
    }
    enum Output {
        Paint(Vec<[f32; 3]>, Vec<f32>),
        Lit(Vec<u8>),
    }
    async fn submit(r: &Recorder, light: Option<&Lighting>) -> Result<Output, String> {
        if let Some(reason) = &r.refused {
            return Err(reason.clone());
        }
        let g = current().ok_or("the GPU has not been opened, or was lost")?;
        // (no clock unless asked for: there is none on wasm32-unknown-unknown)
        let t0 = super::super::timing().then(std::time::Instant::now);
        let since = |t: Option<std::time::Instant>| t.map_or(0.0, |t| t.elapsed().as_secs_f64());
        let (offsets, entries) = bin(r);
        let t_bin = since(t0);
        let [width, height] = r.canvas;
        if r.canvas != [super::super::WI, super::super::HI]
            && !g.fast_pipelines.iter().any(|(size, _)| *size == r.canvas)
        {
            return Err("Unsupported paint canvas size".into());
        }
        let n = width * height;
        if r.ground.len() != n || r.initial_thick.as_ref().is_some_and(|t| t.len() != n) {
            return Err("Invalid paint canvas buffers".into());
        }
        if light.is_some_and(|l| l.size.contains(&0)) {
            return Ok(Output::Lit(Vec::new()));
        }
        let scope_mem = g.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let scope_valid = g.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let worked: &[f32] = if r.worked.is_empty() {
            &[0.0]
        } else {
            &r.worked
        };
        let cmds: &[Cmd] = if r.cmds.is_empty() {
            &[Cmd {
                kind: 2,
                ..Default::default()
            }]
        } else {
            &r.cmds
        };
        let mk = |label: &str, bytes: &[u8], usage: wgpu::BufferUsages| {
            g.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: bytes,
                    usage,
                })
        };
        let ro = wgpu::BufferUsages::STORAGE;
        let b_cmds = mk("cmds", bytemuck::cast_slice(cmds), ro);
        let masks: &[u32] = if r.masks.is_empty() { &[0] } else { &r.masks };
        let b_masks = mk("masks", bytemuck::cast_slice(masks), ro);
        let b_worked = mk("worked", bytemuck::cast_slice(worked), ro);
        let b_off = mk("offsets", bytemuck::cast_slice(&offsets), ro);
        let b_ent = mk("entries", bytemuck::cast_slice(&entries), ro);
        let c = g.take(r.canvas);
        g.queue
            .write_buffer(&c.col, 0, bytemuck::cast_slice(&r.ground));
        let bind = g.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("oil"),
            layout: &g.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: b_cmds.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: b_masks.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: b_worked.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: b_off.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: b_ent.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: c.col.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: c.thick.as_entire_binding(),
                },
            ],
        });
        let mut enc = g
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("oil") });
        if let Some(t) = &r.initial_thick {
            g.queue.write_buffer(&c.thick, 0, bytemuck::cast_slice(t));
        } else {
            enc.clear_buffer(&c.thick, 0, None);
        }
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("strokes"),
                timestamp_writes: None,
            });
            pass.set_pipeline(
                g.fast_pipelines
                    .iter()
                    .find(|(size, _)| *size == r.canvas)
                    .map(|(_, pipeline)| pipeline)
                    .unwrap_or(&g.pipeline),
            );
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(width.div_ceil(TILE) as u32, height.div_ceil(TILE) as u32, 1);
        }
        let (first, second) = if let Some(l) = light {
            g.queue.write_buffer(&c.lighting, 0, bytemuck::bytes_of(l));
            let [w, h] = l.size;
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("light"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&g.light);
                pass.set_bind_group(0, &c.bind, &[]);
                pass.dispatch_workgroups(w.div_ceil(16), h.div_ceil(16), 1);
            }
            let bytes = u64::from(w) * u64::from(h) * 4;
            enc.copy_buffer_to_buffer(&c.lit, 0, &c.lit_read, 0, bytes);
            (c.lit_read.slice(..bytes), None)
        } else {
            enc.copy_buffer_to_buffer(&c.col, 0, &c.col_read, 0, (n * 12) as u64);
            enc.copy_buffer_to_buffer(&c.thick, 0, &c.thick_read, 0, (n * 4) as u64);
            (c.col_read.slice(..), Some(c.thick_read.slice(..)))
        };
        let t_up = since(t0);
        g.queue.submit([enc.finish()]);
        let map = |slice: wgpu::BufferSlice<'_>| {
            let (tx, rx) = later();
            slice.map_async(wgpu::MapMode::Read, tx);
            rx
        };
        let pending = map(first);
        let extra = second.map(map);
        // Natively the work is driven here and the mapping callbacks fire inside this call; a browser does that
        // itself, between turns of its event loop, while the awaits below hand control back to it.
        #[cfg(not(target_arch = "wasm32"))]
        g.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("GPU poll: {e}"))?;
        let (valid, mem) = (scope_valid.pop(), scope_mem.pop());
        let (valid, mem) = (valid.await, mem.await);
        if let Some(e) = valid.or(mem) {
            return Err(format!("the GPU rejected the strokes: {e}"));
        }
        pending.await.map_err(|e| format!("reading paint: {e}"))?;
        if let Some(rx) = extra {
            rx.await.map_err(|e| format!("reading thickness: {e}"))?;
        }
        let t_gpu = since(t0);
        let output = {
            let data = first
                .get_mapped_range()
                .map_err(|e| format!("mapping paint: {e}"))?;
            if let Some(slice) = second {
                let t = slice
                    .get_mapped_range()
                    .map_err(|e| format!("mapping thickness: {e}"))?;
                Output::Paint(
                    bytemuck::cast_slice(&data).to_vec(),
                    bytemuck::cast_slice(&t).to_vec(),
                )
            } else {
                let mut rgb = Vec::with_capacity(data.len() / 4 * 3);
                for pixel in data.as_chunks::<4>().0 {
                    rgb.extend_from_slice(&pixel[..3]);
                }
                Output::Lit(rgb)
            }
        };
        if light.is_some() {
            c.lit_read.unmap();
        } else {
            c.col_read.unmap();
            c.thick_read.unmap();
        }
        g.give(c);
        if t0.is_some() {
            let t_all = since(t0);
            eprintln!(
                "TIMING render bin {:.3} upload {:.3} gpu+wait {:.3} readback {:.3} ({} tile entries, light {})",
                t_bin,
                t_up - t_bin,
                t_gpu - t_up,
                t_all - t_gpu,
                entries.len(),
                light.is_some()
            );
        }
        Ok(output)
    }
}
