//! GPU tests through wgpu: Vulkan on Linux and Android, DirectX 12 on
//! Windows, Metal on macOS.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use super::{Config, Control, GpuInfo, Test};

fn backend() -> wgpu::Backends {
    if cfg!(windows) {
        wgpu::Backends::DX12
    } else if cfg!(target_vendor = "apple") {
        wgpu::Backends::METAL
    } else {
        wgpu::Backends::VULKAN
    }
}

fn adapters() -> Vec<wgpu::Adapter> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backend();
    let instance = wgpu::Instance::new(desc);
    let mut list = pollster::block_on(instance.enumerate_adapters(backend()));
    // Software renderers would only test the CPU.
    list.retain(|a| a.get_info().device_type != wgpu::DeviceType::Cpu);
    list
}

pub fn list() -> Vec<GpuInfo> {
    let infos = adapters().into_iter().map(|a| a.get_info());
    infos
        .enumerate()
        .map(|(index, i)| GpuInfo {
            index,
            name: i.name,
            driver: format!("{} {}", i.driver, i.driver_info).trim().into(),
        })
        .collect()
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    name: String,
    failed: Arc<AtomicBool>,
}

/// Longest time one batch may take before the GPU counts as hung.
const PATIENCE: Duration = Duration::from_secs(20);

impl Gpu {
    fn open(index: usize) -> Result<Self> {
        let list = adapters();
        ensure!(!list.is_empty(), "no usable GPU was found; is its driver installed?");
        let count = list.len();
        let adapter =
            list.into_iter().nth(index).with_context(|| format!("there is no GPU {index}; this PC has {count}"))?;
        let offered = adapter.limits();
        let limits = wgpu::Limits {
            max_buffer_size: offered.max_buffer_size,
            max_storage_buffer_binding_size: offered.max_storage_buffer_binding_size,
            ..wgpu::Limits::downlevel_defaults()
        };
        let desc = wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&desc)).context("the GPU driver refused to start")?;
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            eprintln!("GPU error: {e}");
            flag.store(true, Relaxed);
        }));
        Ok(Self { device, queue, name: adapter.get_info().name, failed })
    }

    fn pipeline(&self, module: &wgpu::ShaderModule, entry: &str) -> wgpu::ComputePipeline {
        self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: None,
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        })
    }

    fn shader(&self, source: &str) -> wgpu::ShaderModule {
        self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        })
    }

    fn buffer(&self, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false })
    }

    fn bind(&self, pipeline: &wgpu::ComputePipeline, buffers: &[&wgpu::Buffer]) -> wgpu::BindGroup {
        let entries: Vec<_> = buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry { binding: i as u32, resource: b.as_entire_binding() })
            .collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    fn wait(&self, index: Option<wgpu::SubmissionIndex>) -> Result<()> {
        let poll = wgpu::PollType::Wait { submission_index: index, timeout: Some(PATIENCE) };
        self.device.poll(poll).context("the GPU stopped responding")?;
        ensure!(!self.failed.load(Relaxed), "the GPU driver reported an error");
        Ok(())
    }

    /// Wait for a submission and copy its staging buffer out.
    fn collect(&self, index: Option<wgpu::SubmissionIndex>, staging: &wgpu::Buffer) -> Result<Vec<u32>> {
        let ok = Arc::new(AtomicBool::new(false));
        let flag = ok.clone();
        staging.map_async(wgpu::MapMode::Read, .., move |r| flag.store(r.is_ok(), Relaxed));
        self.wait(index)?;
        if !ok.load(Relaxed) {
            self.wait(None)?;
        }
        ensure!(ok.load(Relaxed), "could not read results back from the GPU");
        let words = staging
            .get_mapped_range(..)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        staging.unmap();
        Ok(words)
    }
}

pub fn run(config: &Config, control: &Control) -> Result<()> {
    let gpu = Gpu::open(config.gpu)?;
    if config.test == Test::Vram { vram(&gpu, config, control) } else { core(&gpu, control) }
}

const ITEMS: u32 = 1 << 18;
const INT_ROUNDS: u32 = 256;

const CORE: &str = r#"
struct Params { float_rounds: u32, int_rounds: u32 }
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read_write> results: array<vec2<u32>>;

fn mix(x0: u32) -> u32 {
    var x = x0;
    x = (x ^ (x >> 16u)) * 0x45d9f3bu;
    x = (x ^ (x >> 15u)) * 0x2c1b3c6du;
    return x ^ (x >> 16u);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    var h = id.x;
    for (var i = 0u; i < params.int_rounds; i++) { h = mix(h + i); }

    let s = f32(id.x & 1023u) / 1024.0;
    var a = vec4<f32>(s, s + 0.1, s + 0.2, s + 0.3);
    var b = a + 0.4;
    var c = a + 0.5;
    var d = a + 0.6;
    let k = vec4<f32>(0.9991, 0.9983, 0.9979, 0.9967);
    let m = vec4<f32>(0.0011, 0.0013, 0.0017, 0.0019);
    for (var i = 0u; i < params.float_rounds; i++) {
        a = fma(a, k, m);
        b = fma(b, k, m);
        c = fma(c, k, m);
        d = fma(d, k, m);
    }
    let q = bitcast<vec4<u32>>(a) ^ (bitcast<vec4<u32>>(b) << vec4<u32>(1u)) ^ (bitcast<vec4<u32>>(c) << vec4<u32>(2u)) ^ (bitcast<vec4<u32>>(d) << vec4<u32>(3u));
    results[id.x] = vec2<u32>(h, q.x ^ (q.y << 4u) ^ (q.z << 8u) ^ (q.w << 12u));
}
"#;

/// The shader's integer part, computed on the CPU.
fn reference() -> Vec<u32> {
    let mix = |x: u32| {
        let x = (x ^ (x >> 16)).wrapping_mul(0x45d_9f3b);
        let x = (x ^ (x >> 15)).wrapping_mul(0x2c1b_3c6d);
        x ^ (x >> 16)
    };
    (0..ITEMS).map(|id| (0..INT_ROUNDS).fold(id, |h, i| mix(h.wrapping_add(i)))).collect()
}

struct Slot {
    results: wgpu::Buffer,
    staging: wgpu::Buffer,
    group: wgpu::BindGroup,
}

fn core(gpu: &Gpu, control: &Control) -> Result<()> {
    use wgpu::BufferUsages as U;
    let expected = reference();
    let pipeline = gpu.pipeline(&gpu.shader(CORE), "main");
    let params = gpu.buffer(16, U::UNIFORM | U::COPY_DST);
    let size = u64::from(ITEMS) * 8;
    let slots: Vec<Slot> = (0..2)
        .map(|_| {
            let results = gpu.buffer(size, U::STORAGE | U::COPY_SRC);
            let staging = gpu.buffer(size, U::MAP_READ | U::COPY_DST);
            let group = gpu.bind(&pipeline, &[&params, &results]);
            Slot { results, staging, group }
        })
        .collect();
    let submit = |slot: &Slot| {
        let mut e = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = e.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &slot.group, &[]);
            pass.dispatch_workgroups(ITEMS / 64, 1, 1);
        }
        e.copy_buffer_to_buffer(&slot.results, 0, &slot.staging, 0, size);
        gpu.queue.submit([e.finish()])
    };
    let set_rounds = |rounds: u32| {
        gpu.queue.write_buffer(&params, 0, bytemuck::cast_slice(&[rounds, INT_ROUNDS, 0, 0]));
    };

    // Aim for batches of ~50 ms: long enough to load the GPU, short enough to
    // keep the desktop usable and stay clear of the driver's watchdog.
    let mut rounds = 256u32;
    loop {
        set_rounds(rounds);
        let started = Instant::now();
        gpu.collect(submit(&slots[0]), &slots[0].staging)?;
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        if ms > 30.0 || rounds >= 1 << 22 || control.stopped() {
            break;
        }
        rounds = (f64::from(rounds) * (50.0 / ms.max(1.0)).clamp(1.5, 8.0)) as u32;
    }

    // Floats have no portable reference value, so the GPU must agree with itself.
    set_rounds(rounds);
    let baseline = gpu.collect(submit(&slots[0]), &slots[0].staging)?;
    let again = gpu.collect(submit(&slots[1]), &slots[1].staging)?;
    let worker = control.worker(gpu.name.clone(), "GPU GFLOPS");
    let check = |got: &[u32]| {
        let wrong = got.as_chunks::<2>().0.iter().zip(baseline.as_chunks::<2>().0).zip(&expected);
        let bad: Vec<usize> =
            wrong.enumerate().filter(|(_, ((g, b), e))| g[0] != **e || g[1] != b[1]).map(|(i, _)| i).collect();
        if let Some(first) = bad.first() {
            worker.error(bad.len() as u64, || format!("{}: wrong result in work item {first}", gpu.name));
        }
    };
    check(&baseline);
    check(&again);

    let flops = u64::from(ITEMS) * u64::from(rounds) * 32;
    let mut pending = [submit(&slots[0]), submit(&slots[1])];
    let mut turn = 0;
    let mut last = Instant::now();
    while !control.stopped() {
        let got = gpu.collect(pending[turn].clone(), &slots[turn].staging)?;
        pending[turn] = submit(&slots[turn]);
        check(&got);
        worker.add(flops, last.elapsed());
        last = Instant::now();
        turn ^= 1;
    }
    gpu.wait(None)
}

const VRAM: &str = r#"
struct Params { seed: u32, flip: u32, chunk: u32, words: u32 }
struct Found { errors: atomic<u32>, first: atomic<u32> }
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read_write> data: array<u32>;
@group(0) @binding(2) var<storage, read_write> found: Found;

fn pattern(i: u32) -> u32 {
    if params.seed == 0u { return params.flip; }
    let x = ((i + params.chunk * 0x9e3779b9u) ^ params.seed) * 0x45d9f3bu;
    return (x ^ (x >> 16u)) ^ params.flip;
}

@compute @workgroup_size(256)
fn store(@builtin(global_invocation_id) id: vec3<u32>) {
    for (var k = 0u; k < 16u; k++) {
        let i = id.x * 16u + k;
        if i < params.words { data[i] = pattern(i); }
    }
}

@compute @workgroup_size(256)
fn verify(@builtin(global_invocation_id) id: vec3<u32>) {
    for (var k = 0u; k < 16u; k++) {
        let i = id.x * 16u + k;
        if i < params.words && data[i] != pattern(i) {
            atomicAdd(&found.errors, 1u);
            atomicMin(&found.first, i);
        }
    }
}
"#;

fn vram(gpu: &Gpu, config: &Config, control: &Control) -> Result<()> {
    use wgpu::BufferUsages as U;
    const MIB: u64 = 1 << 20;
    let limits = gpu.device.limits();
    let largest = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size).min(256 * MIB) / MIB * MIB;
    ensure!(largest > 0, "this GPU cannot bind a buffer large enough to test");
    let wanted = config.memory_mb.unwrap_or(1024) * MIB;

    let module = gpu.shader(VRAM);
    let store = gpu.pipeline(&module, "store");
    let verify = gpu.pipeline(&module, "verify");
    let found = gpu.buffer(8, U::STORAGE | U::COPY_SRC | U::COPY_DST);
    let staging = gpu.buffer(8, U::MAP_READ | U::COPY_DST);

    struct Chunk {
        words: u32,
        params: wgpu::Buffer,
        store: wgpu::BindGroup,
        verify: wgpu::BindGroup,
    }
    let mut chunks = Vec::new();
    let mut allocated = 0;
    while allocated < wanted {
        let size = largest.min(wanted - allocated);
        let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let data = gpu.buffer(size, U::STORAGE);
        if pollster::block_on(scope.pop()).is_some() {
            bail!("only {} MiB of GPU memory is free; choose a smaller amount", allocated / MIB);
        }
        let params = gpu.buffer(16, U::UNIFORM | U::COPY_DST);
        // `store` does not use the counter, so its layout has two bindings.
        let store = gpu.bind(&store, &[&params, &data]);
        let verify = gpu.bind(&verify, &[&params, &data, &found]);
        chunks.push(Chunk { words: (size / 4) as u32, params, store, verify });
        allocated += size;
    }

    let worker = control.worker(format!("{} memory", gpu.name), "GPU GB/s");
    let submit = |chunk: &Chunk, pipeline: &wgpu::ComputePipeline, group: &wgpu::BindGroup, copy: bool| {
        let mut e = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = e.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(chunk.words.div_ceil(16 * 256), 1, 1);
        }
        if copy {
            e.copy_buffer_to_buffer(&found, 0, &staging, 0, 8);
        }
        gpu.queue.submit([e.finish()])
    };
    let mut round = 0u32;
    while !control.stopped() {
        // Solid patterns first, then a new pseudo-random one each round.
        let (seed, flip) = match round % 4 {
            0 => (0, 0xAAAA_AAAA),
            1 => (0, 0x5555_5555),
            2 => (round.wrapping_mul(0x9E37_79B9) | 1, 0),
            _ => ((round - 1).wrapping_mul(0x9E37_79B9) | 1, !0),
        };
        for (i, c) in chunks.iter().enumerate() {
            gpu.queue.write_buffer(&c.params, 0, bytemuck::cast_slice(&[seed, flip, i as u32, c.words]));
        }
        // Fill everything before checking anything, so data has to survive.
        for c in &chunks {
            if control.stopped() {
                return Ok(());
            }
            let started = Instant::now();
            gpu.wait(submit(c, &store, &c.store, false))?;
            worker.add(u64::from(c.words) * 4, started.elapsed());
        }
        for (i, c) in chunks.iter().enumerate() {
            if control.stopped() {
                return Ok(());
            }
            gpu.queue.write_buffer(&found, 0, bytemuck::cast_slice(&[0u32, u32::MAX]));
            let started = Instant::now();
            let got = gpu.collect(submit(c, &verify, &c.verify, true), &staging)?;
            worker.add(u64::from(c.words) * 4, started.elapsed());
            if got[0] > 0 {
                worker.error(got[0].into(), || format!("block {i}, offset {:#x}: wrong data", u64::from(got[1]) * 4));
            }
        }
        round += 1;
    }
    Ok(())
}
