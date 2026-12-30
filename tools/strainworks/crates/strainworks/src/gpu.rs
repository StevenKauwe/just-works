//! `solve.rs` on a graphics card: the same steps, each a small program of `gpu.wgsl`, all of them recorded for a few
//! steps of conjugate gradients at a time, so that nothing waits for the card in between.
use crate::Error;
use crate::levels::Sparse;
use crate::solve::{MOST, Problem, SMOOTH, chebyshev, stuck};
use bytemuck::cast_slice;
use jw_device::{Ran, wgpu};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

/// Steps between looks at how much is left.
const BATCH: usize = 6;

/// The programs, and which of the bindings (0 to 7) each uses.
const PROGRAMS: [(&str, &[u32]); 11] = [
    ("boxes", &[0, 2, 3, 4, 5, 6, 7]),
    ("nodes", &[0, 2, 3, 5, 7]),
    ("product", &[0, 2, 3, 5, 7]),
    ("smooth_step", &[0, 2, 3, 7]),
    ("take", &[0, 1, 2, 3, 7]),
    ("begin", &[0, 1, 2, 7]),
    ("last", &[0, 2, 3, 7]),
    ("multiply", &[0, 2, 3, 7]),
    ("turn_way", &[1, 2]),
    ("how_far", &[1, 2]),
    ("way", &[0, 2, 3, 7]),
];
const GO: (&str, &[u32]) = ("go", &[0, 1, 2, 3, 4, 7]);

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    programs: HashMap<&'static str, (wgpu::ComputePipeline, &'static [u32])>,
    trouble: Arc<Mutex<Option<String>>>,
    pub ran: Ran,
}

/// A matrix of small blocks on the card.
struct OnCard {
    blocks: wgpu::Buffer,
    /// Where each row begins, then the columns.
    list: wgpu::Buffer,
    told: wgpu::Buffer,
    rows: usize,
}

/// One program with what it works on, and how many groups of it to run.
struct Pass {
    program: &'static str,
    bound: wgpu::BindGroup,
    groups: u32,
}

/// A problem on the card.
pub struct Loaded {
    /// The way each box is turned, and how much of it is solid and infill.
    turns: wgpu::Buffer,
    left: wgpu::Buffer,
    moved: wgpu::Buffer,
    way: wgpu::Buffer,
    numbers: wgpu::Buffer,
    read: wgpu::Buffer,
    /// One step of conjugate gradients.
    passes: Vec<Pass>,
    len: usize,
}

fn fail(what: &str, error: impl std::fmt::Display) -> Error {
    Error::new(format!("{what}: {error}"))
}

impl Gpu {
    pub async fn open(adapter: wgpu::Adapter) -> Result<Gpu, Error> {
        let info = adapter.get_info();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("strainworks"),
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| fail("it could not be opened", e))?;
        // What the card objects to is kept, to be the error of the solve in progress.
        let trouble: Arc<Mutex<Option<String>>> = Arc::default();
        let slot = trouble.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            slot.lock()
                .expect("nothing panics holding it")
                .get_or_insert(e.to_string());
        }));
        let module = device.create_shader_module(wgpu::include_wgsl!("gpu.wgsl"));
        let programs = PROGRAMS
            .into_iter()
            .chain([GO])
            .map(|(name, uses)| {
                let program = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: None,
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (name, (program, uses))
            })
            .collect();
        Ok(Gpu {
            device,
            queue,
            programs,
            trouble,
            ran: Ran::gpu(&info),
        })
    }

    fn check(&self) -> Result<(), Error> {
        match self
            .trouble
            .lock()
            .expect("nothing panics holding it")
            .take()
        {
            Some(e) => Err(Error::new(e)),
            None => Ok(()),
        }
    }

    fn room(&self, floats: usize) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (floats.max(1) * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    fn put(&self, bytes: &[u8]) -> wgpu::Buffer {
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            })
    }

    /// What a program is told: the smoother's shares, how many nodes, and how many numbers to each here and where a
    /// product comes from.
    fn step(&self, [keep, add]: [f32; 2], nodes: usize, size: usize, from: usize) -> wgpu::Buffer {
        // Sums are shared out over 256 groups of 64.
        let span = (nodes * size).div_ceil(256 * 64) as u32;
        let told = [
            keep.to_bits(),
            add.to_bits(),
            nodes as u32,
            span,
            size as u32,
            from as u32,
            0,
            0,
        ];
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: cast_slice(&told),
                usage: wgpu::BufferUsages::UNIFORM,
            })
    }

    fn sparse(&self, of: &Sparse) -> OnCard {
        let list: Vec<u32> = of.start.iter().chain(&of.column).copied().collect();
        OnCard {
            blocks: self.put(cast_slice(&of.blocks)),
            list: self.put(cast_slice(&list)),
            told: self.step([0.0; 2], of.rows(), of.size[0], of.size[1]),
            rows: of.rows(),
        }
    }

    fn product(&self, of: &OnCard, from: &wgpu::Buffer, to: &wgpu::Buffer) -> Pass {
        self.pass(
            "product",
            of.rows,
            &[to, from, &of.blocks, &of.list, &of.told],
        )
    }

    /// `with` are the buffers for the bindings the program uses, in order.
    fn pass(&self, program: &'static str, count: usize, with: &[&wgpu::Buffer]) -> Pass {
        let (pipeline, uses) = &self.programs[program];
        assert_eq!(uses.len(), with.len(), "{program}");
        let entries: Vec<wgpu::BindGroupEntry> = uses
            .iter()
            .zip(with)
            .map(|(&binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let bound = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(program),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Pass {
            program,
            bound,
            groups: count.div_ceil(64) as u32,
        }
    }

    /// Each box's turn, and how much of it is solid and infill: eleven numbers.
    fn turned(problem: &Problem<'_>) -> Vec<f32> {
        problem
            .turns
            .iter()
            .zip(&problem.stiff)
            .flat_map(|(t, s)| t.iter().chain(s).copied())
            .collect()
    }

    pub fn load(&self, problem: &Problem<'_>) -> Result<Loaded, Error> {
        let grid = problem.grid;
        let count = grid.nodes.len();
        let levels = &problem.levels.levels;
        let most = self.device.limits().max_storage_buffer_binding_size;
        let largest = levels
            .iter()
            .map(|l| l.ties.blocks.len().max(l.up.blocks.len()))
            .max()
            .unwrap_or(0)
            .max(grid.corners.len() * 24)
            * 4;
        if largest as u64 > most {
            return Err(Error::new(
                "the part has too many cells for this graphics card",
            ));
        }
        let turns = self.put(cast_slice(&Self::turned(problem)));
        let free = self.put(cast_slice(problem.free));
        let corners = self.put(cast_slice(&grid.corners));
        let around = self.put(cast_slice(&grid.around));
        let matrix = self.put(cast_slice(&problem.k));
        let forces = self.room(grid.corners.len() * 24);
        let boxes = self.step([0.0; 2], grid.corners.len(), 3, 3);
        let plain = self.step([0.0; 2], count, 3, 3);
        let finest = |out: &wgpu::Buffer, x: &wgpu::Buffer| {
            [
                self.pass(
                    "boxes",
                    grid.corners.len(),
                    &[&forces, x, &free, &turns, &corners, &matrix, &boxes],
                ),
                self.pass("nodes", count, &[out, &forces, &free, &around, &plain]),
            ]
        };

        // For each level what is left to balance, its movements, a step and the force that makes.
        let sizes: Vec<(usize, usize)> = [(count, 3)]
            .into_iter()
            .chain(levels.iter().map(|l| (l.ties.rows(), 6)))
            .collect();
        let vectors: Vec<[wgpu::Buffer; 4]> = sizes
            .iter()
            .map(|&(n, size)| std::array::from_fn(|_| self.room(n * size)))
            .collect();
        let steps: Vec<wgpu::Buffer> = sizes
            .iter()
            .map(|&(n, size)| self.step([0.0; 2], n, size, size))
            .collect();
        let end = levels.len();
        let ties: Vec<OnCard> = levels[..end - 1]
            .iter()
            .map(|l| self.sparse(&l.ties))
            .collect();
        let force = |l: usize, passes: &mut Vec<Pass>| {
            let [_, _, step, force] = &vectors[l];
            match l {
                0 => passes.extend(finest(force, step)),
                _ => passes.push(self.product(&ties[l - 1], step, force)),
            }
        };
        let own: Vec<wgpu::Buffer> = [&problem.own]
            .into_iter()
            .chain(levels[..end - 1].iter().map(|l| &l.own))
            .map(|own| self.put(cast_slice(own)))
            .collect();
        let waves: Vec<[wgpu::Buffer; SMOOTH]> = problem
            .highest
            .iter()
            .zip(&sizes)
            .map(|(&highest, &(n, size))| {
                chebyshev(highest).map(|(keep, add)| self.step([keep, add], n, size, size))
            })
            .collect();
        let smooth = |l: usize, passes: &mut Vec<Pass>| {
            let [left, moved, step, made] = &vectors[l];
            for wave in &waves[l] {
                passes.push(self.pass("smooth_step", sizes[l].0, &[step, left, &own[l], wave]));
                force(l, passes);
                passes.push(self.pass("take", sizes[l].0, &[moved, left, step, made, &steps[l]]));
            }
        };

        let (left, moved, way, made) = (
            self.room(count * 3),
            self.room(count * 3),
            self.room(count * 3),
            self.room(count * 3),
        );
        let (parts, numbers) = (self.room(256), self.room(8));
        let sum = |a: &wgpu::Buffer, b: &wgpu::Buffer, then: &'static str| {
            [
                self.pass("multiply", 256 * 64, &[&parts, a, b, &plain]),
                self.pass(then, 1, &[&numbers, &parts]),
            ]
        };

        let mut passes = vec![self.pass(
            "begin",
            count,
            &[&vectors[0][0], &vectors[0][1], &left, &plain],
        )];
        for l in 0..end {
            smooth(l, &mut passes);
            let next = &vectors[l + 1];
            // What is left goes down by way of the next level's force, and its movements begin at nothing.
            passes.push(self.product(&self.sparse(&levels[l].down), &vectors[l][0], &next[3]));
            passes.push(self.pass(
                "begin",
                sizes[l + 1].0,
                &[&next[0], &next[1], &next[3], &steps[l + 1]],
            ));
        }
        let last = self.put(cast_slice(&problem.levels.last));
        let rows = sizes[end].0 * 6;
        let told = self.step([0.0; 2], rows, 1, 1);
        passes.push(self.pass(
            "last",
            rows,
            &[&vectors[end][1], &vectors[end][0], &last, &told],
        ));
        for l in (0..end).rev() {
            let [left, moved, step, made] = &vectors[l];
            passes.push(self.product(&self.sparse(&levels[l].up), &vectors[l + 1][1], step));
            force(l, &mut passes);
            passes.push(self.pass("take", sizes[l].0, &[moved, left, step, made, &steps[l]]));
            smooth(l, &mut passes);
        }
        passes.extend(sum(&left, &vectors[0][1], "turn_way"));
        passes.push(self.pass("way", count, &[&way, &vectors[0][1], &numbers, &plain]));
        passes.extend(finest(&made, &way));
        passes.extend(sum(&way, &made, "how_far"));
        passes.push(self.pass("go", count, &[&moved, &left, &way, &made, &numbers, &plain]));
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (count * 12).max(32) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.check()?;
        Ok(Loaded {
            turns,
            left,
            moved,
            way,
            numbers,
            read,
            passes,
            len: count * 3,
        })
    }

    /// The boxes have turned a little, or are less stiff: nothing else changes.
    pub fn turn(&self, loaded: &Loaded, problem: &Problem<'_>) {
        self.queue
            .write_buffer(&loaded.turns, 0, cast_slice(&Self::turned(problem)));
    }

    fn record(&self, encoder: &mut wgpu::CommandEncoder, passes: &[Pass]) {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        for p in passes {
            pass.set_pipeline(&self.programs[p.program].0);
            pass.set_bind_group(0, &p.bound, &[]);
            pass.dispatch_workgroups(p.groups, 1, 1);
        }
    }

    async fn read(
        &self,
        mut encoder: wgpu::CommandEncoder,
        loaded: &Loaded,
        from: &wgpu::Buffer,
        floats: usize,
    ) -> Result<Vec<f32>, Error> {
        let bytes = (floats * 4) as u64;
        encoder.copy_buffer_to_buffer(from, 0, &loaded.read, 0, bytes);
        self.queue.submit([encoder.finish()]);
        let slice = loaded.read.slice(..bytes);
        let (tell, told) = futures_channel::oneshot::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tell.send(r);
        });
        #[cfg(not(target_arch = "wasm32"))]
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| fail("it stopped answering", e))?;
        let answer = told.await;
        self.check()?;
        answer
            .map_err(|_| Error::new("it gave no answer"))?
            .map_err(|e| fail("its answer could not be read", e))?;
        let view = slice
            .get_mapped_range()
            .map_err(|e| fail("its answer could not be read", e))?;
        let out = bytemuck::pod_collect_to_vec(&view[..]);
        drop(view);
        loaded.read.unmap();
        Ok(out)
    }

    /// As [`Problem::solve`].
    pub async fn solve(
        &self,
        loaded: &Loaded,
        b: &[f32],
        tolerance: f64,
    ) -> Result<Vec<f32>, Error> {
        self.queue.write_buffer(&loaded.left, 0, cast_slice(b));
        let encoder = || self.device.create_command_encoder(&Default::default());
        let mut first = encoder();
        for clear in [&loaded.moved, &loaded.way, &loaded.numbers] {
            first.clear_buffer(clear, 0, None);
        }
        self.queue.submit([first.finish()]);
        for _ in 0..MOST / BATCH {
            let mut encoder = encoder();
            for _ in 0..BATCH {
                self.record(&mut encoder, &loaded.passes);
            }
            let numbers = self.read(encoder, loaded, &loaded.numbers, 8).await?;
            let (now, first) = (f64::from(numbers[1]), f64::from(numbers[4]));
            if !now.is_finite() {
                break;
            }
            if now <= tolerance * tolerance * first {
                let last = self.device.create_command_encoder(&Default::default());
                return self.read(last, loaded, &loaded.moved, loaded.len).await;
            }
        }
        Err(stuck())
    }
}
