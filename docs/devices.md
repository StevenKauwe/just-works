# Devices: the best hardware by default

Every just-works tool runs its heavy work on the best hardware the machine has, without being asked: the GPU when
there is a real one and the job gains from it, else the CPU on every core. Every tool chooses the same way and says
what ran, through one shared crate, [`jw-device`](../shared/jw-device).

## Choosing

One choice, three words, in every command line (`--device`, global, default `auto`) and every WASM binding:

| Choice | Runs on |
|---|---|
| `auto` | The GPU when there is a real one and the job gains from it, else the CPU. A GPU that fails to open, or fails part way through a job, hands the job to the CPU, and the report says why. |
| `cpu` | The CPU, on every core. |
| `gpu` | The GPU, or an error saying why there is none. |

There is no other switch: no cargo feature that leaves the GPU out, no environment variable, no tool-specific flag.
wgpu's own variables still steer wgpu itself (`WGPU_BACKEND=vulkan` picks Vulkan over Metal through MoltenVK, say).

## The GPU

- **wgpu, and nothing heavier.** Compute shaders in WGSL through wgpu: Metal on macOS, Vulkan on Linux and Windows,
  DirectX 12 on Windows, and the browser's own WebGPU in a page. No CUDA, ROCm, cuDNN, vendor SDK or system library
  to install: a tool that needs one is not done. Every crate takes wgpu from `jw_device::wgpu`, so the repository
  builds one wgpu with one feature set (no OpenGL, no WebGL).
- **The adapter.** `jw_device::gpu()` asks wgpu for its high-performance adapter and refuses a software stand-in
  for one (llvmpipe, lavapipe, SwiftShader, WARP, a browser's fallback adapter: wgpu's `DeviceType::Cpu`), which is
  slower than our CPU paths. Each tool opens its own device on the adapter, with the features and limits it needs.
- **Failure.** Under `auto` a GPU error is never the end of a job that the CPU can finish: the tool catches it
  (opening the device, a lost device, an out-of-memory, a validation error), finishes the job on the CPU and
  reports why (`Choice::fall_back`). Under `gpu` it is the error.

## When auto picks the CPU

The GPU has a start-up cost (opening the device, compiling shaders, uploading weights), so for a small enough job
the CPU answers first. A tool whose measurements show that decides before it looks for a GPU, with the measured
crossover beside the rule: the machine, the sizes timed, the times. Without measurements, auto uses the GPU.

## The CPU

All cores: natively a rayon pool (or the tool's own threads) sized to the machine. In a browser, the CPU path runs
in Web Workers, several at once where the work splits into independent parts, or on threads (wasm-bindgen-rayon) in
a build for pages that are cross-origin isolated, beside a single-threaded build for pages that are not.
Every tool uses `scripts/wasm-threaded.sh` to build the threaded WebAssembly variant, and
`scripts/wasm-threads-node.mjs` to test it under Node.

## In a browser

A WASM binding takes the same three words and does the same: WebGPU when the browser offers a real adapter, else
the CPU. A browser lets nothing wait for the GPU without `await`, so finding and opening it is `async`, the same
code as natively. One `GPUDevice` can't be shared between Workers: the Worker that opened it uses it.

A tool whose GPU types would cross rayon threads (PriorWorks inside InverseDesignWorks) builds its threaded package
CPU-only: with atomics, wgpu's WebGPU types are not `Send`, and a WebGPU object cannot be shared between Workers. Its
page then picks by the same measurement `auto` uses: `pkg/` when the work will run on the GPU (a real adapter,
`adapter.info.isFallbackAdapter !== true`, and the job at or above the tool's measured crossover, which the binding
exports), else `pkg-threaded/` on a cross-origin-isolated page, else `pkg/`. The tool's README has the timings.

## Reporting what ran

Every command that does heavy work reports a `jw_device::Ran`: `"device"` in its JSON,

```json
"device": {"kind": "gpu", "name": "Apple M2 Max", "api": "metal"}
"device": {"kind": "cpu", "threads": 12, "why": "no GPU adapter (...)"}
```

else a `device: GPU: Apple M2 Max (metal)` line on standard error. A WASM binding returns the same object. A job
the GPU did part of reports the GPU; one it did none of reports the CPU and why.

## Testing

- **The CPU is the reference.** Each accelerated path is tested against it with a tolerance, never for bit-exact
  equality: absolute plus relative error for numbers, signal-to-noise for audio, the share of pixels that differ
  (and by how much) for images. WGSL itself allows `exp`, division and the like a few ULPs of error, and a sum
  added in another order rounds differently.
- **Set the bar from measurements.** Measure the difference on representative inputs, set the bar with headroom,
  and write the measured value beside it. Then break the accelerated path on purpose and check the test fails.
- **Where the GPU tests run.** A GPU test finds the GPU with `jw_device::gpu()` and, without one (CI), says
  `no GPU here` and returns. Run them on a machine with a GPU before merging a change to an accelerated path.
- **Tests choose their device.** A test that compares output to a stored value runs on the CPU explicitly, so the
  machine it runs on can't change its answer.

## Speed

Profiling drives optimisation: measure where the time goes before changing anything, and put before-and-after
numbers in the pull request (the machine, the inputs, the times, and the load average while timing). Time one
thing at a time on a quiet machine, and repeat a timing taken under load.
