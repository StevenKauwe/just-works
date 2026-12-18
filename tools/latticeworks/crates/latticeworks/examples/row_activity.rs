//! Measure one sparse Boolean activity pass and synchronous readback.
//! Only a hardware probe. No LP bounds or assignment decisions use this code.
use jw_device::wgpu::{self, util::DeviceExt};
use latticeworks::{Domain, Kind, Model};
use std::time::Instant;

const SHADER: &str = r#"
@group(0) @binding(0) var<storage,read> offsets: array<u32>;
@group(0) @binding(1) var<storage,read> indices: array<u32>;
@group(0) @binding(2) var<storage,read> values: array<u32>;
@group(0) @binding(3) var<storage,read_write> sums: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3u) {
    let i=id.x;
    if i>=arrayLength(&sums) {return;}
    var acc=0u;
    for(var j=offsets[i];j<offsets[i+1u];j++){acc+=values[indices[j]];}
    sums[i]=acc;
}
"#;

fn main() -> Result<(), String> {
    let model: Model =
        serde_json::from_reader(std::io::stdin().lock()).map_err(|e| e.to_string())?;
    model.validate()?;
    if model.vars.iter().any(|&d| d != Domain::BOOL) || model.constraints.is_empty() {
        return Err("expected a Boolean packing model".into());
    }
    let mut offsets = vec![0u32];
    let mut indices = vec![];
    for row in model.constraints {
        let (Kind::AtMostOne(vs) | Kind::ExactlyOne(vs)) = row.kind else {
            return Err("expected cardinality".into());
        };
        indices.extend(vs);
        offsets.push(u32::try_from(indices.len()).map_err(|e| e.to_string())?);
    }
    let values: Vec<u32> = (0..model.vars.len())
        .map(|i| u32::from(i % 17 == 0))
        .collect();
    let rows = offsets.len() - 1;
    let cpu = || {
        offsets
            .windows(2)
            .map(|w| {
                indices[w[0] as usize..w[1] as usize]
                    .iter()
                    .map(|&v| values[v])
                    .sum::<u32>()
            })
            .collect::<Vec<_>>()
    };
    let expected = cpu();
    let start = Instant::now();
    for _ in 0..200 {
        std::hint::black_box(cpu());
    }
    println!(
        "{rows} rows, {} entries. CPU {:?} per pass",
        indices.len(),
        start.elapsed() / 200
    );
    let job = jw_queue::Job {
        tool: "latticeworks".into(),
        what: "measure sparse row activity".into(),
        key: "latticeworks:row-activity".into(),
    };
    jw_queue::run(jw_queue::Lane::Gpu, job, || {
        let start = Instant::now();
        let adapter = pollster::block_on(jw_device::gpu())?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|e| e.to_string())?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let upload = |values: &[u32]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: &values
                    .iter()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>(),
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let size = 4 * rows as u64;
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let output = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        let offsets = upload(&offsets);
        let columns = upload(&indices.iter().map(|&v| v as u32).collect::<Vec<_>>());
        let values = upload(&values);
        let entries: Vec<_> = [&offsets, &columns, &values, &output]
            .into_iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect();
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let dispatch = || -> Result<(), String> {
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bindings, &[]);
                pass.dispatch_workgroups((rows as u32).div_ceil(64), 1, 1);
            }
            encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
            let submission = queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            read.slice(..).map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(submission),
                    timeout: None,
                })
                .map_err(|e| e.to_string())?;
            rx.recv()
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            {
                let bytes = read
                    .slice(..)
                    .get_mapped_range()
                    .map_err(|e| e.to_string())?;
                if !bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&v| u32::from_le_bytes(v))
                    .eq(expected.iter().copied())
                {
                    return Err("GPU row sums disagree".into());
                }
            }
            read.unmap();
            Ok(())
        };
        dispatch()?;
        println!(
            "{} cold {:?}",
            jw_device::Ran::gpu(&adapter.get_info()),
            start.elapsed()
        );
        let start = Instant::now();
        for _ in 0..200 {
            dispatch()?;
        }
        println!(
            "GPU {:?} per resident pass with readback and exact check",
            start.elapsed() / 200
        );
        Ok(())
    })
}
