//! CPU test: chained matrix products plus integer hashing. The same input must
//! give bit-identical output every time, on every core.

use std::cell::OnceCell;
use std::time::Instant;

use anyhow::{Result, ensure};

use super::{Config, Control, Simd, Test, Worker};

/// 96x96 doubles: three matrices of 72 KiB keep L1 and L2 busy.
const N: usize = 96;
const CHAIN: usize = 8;
const HASH_ROUNDS: u64 = 20_000;
const FLOPS: u64 = (2 * N * N * N * CHAIN) as u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kernel {
    Base,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    #[cfg(target_arch = "x86_64")]
    Avx512,
}

struct Work {
    start: Vec<f64>,
    factor: Vec<f64>,
}

impl Work {
    fn new() -> Self {
        let mut seed = 0x5EED_u64;
        let mut random = || {
            seed = mix(seed);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let start = (0..N * N).map(|_| random()).collect();
        let mut factor: Vec<f64> = (0..N * N).map(|_| random()).collect();
        // Rows that add up to one keep the values bounded, however long the chain.
        for row in factor.chunks_mut(N) {
            let sum: f64 = row.iter().sum();
            row.iter_mut().for_each(|v| *v /= sum);
        }
        Self { start, factor }
    }
}

pub(super) fn mix(x: u64) -> u64 {
    let x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[inline(always)]
fn block<const FMA: bool>(w: &Work, a: &mut [f64], b: &mut [f64]) -> u64 {
    let mut hash = 0u64;
    a.copy_from_slice(&w.start);
    for _ in 0..CHAIN {
        b.fill(0.0);
        for (out, row) in b.as_chunks_mut::<N>().0.iter_mut().zip(a.as_chunks::<N>().0) {
            for (factor, &x) in w.factor.as_chunks::<N>().0.iter().zip(row) {
                for (o, &f) in out.iter_mut().zip(factor) {
                    *o = if FMA { x.mul_add(f, *o) } else { x * f + *o };
                }
            }
        }
        for v in b.iter() {
            hash = (hash.rotate_left(5) ^ v.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        a.copy_from_slice(b);
    }
    for i in 0..HASH_ROUNDS {
        hash = mix(hash ^ i);
    }
    hash
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn block_avx2(w: &Work, a: &mut [f64], b: &mut [f64]) -> u64 {
    block::<true>(w, a, b)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,fma")]
fn block_avx512(w: &Work, a: &mut [f64], b: &mut [f64]) -> u64 {
    block::<true>(w, a, b)
}

impl Kernel {
    pub fn pick(simd: Simd) -> Result<Self> {
        #[cfg(target_arch = "x86_64")]
        {
            let avx2 = is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma");
            let avx512 = is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("fma");
            ensure!(simd != Simd::Avx2 || avx2, "this CPU has no AVX2");
            ensure!(simd != Simd::Avx512 || avx512, "this CPU has no AVX-512");
            Ok(match simd {
                Simd::Avx512 => Self::Avx512,
                Simd::Auto if avx512 => Self::Avx512,
                Simd::Avx2 => Self::Avx2,
                Simd::Auto if avx2 => Self::Avx2,
                _ => Self::Base,
            })
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            ensure!(matches!(simd, Simd::Auto | Simd::Base), "AVX exists only on x86 processors");
            Ok(Self::Base)
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            #[cfg(target_arch = "aarch64")]
            Self::Base => "NEON",
            #[cfg(not(target_arch = "aarch64"))]
            Self::Base => "SSE2",
            #[cfg(target_arch = "x86_64")]
            Self::Avx2 => "AVX2",
            #[cfg(target_arch = "x86_64")]
            Self::Avx512 => "AVX-512",
        }
    }

    fn run(self, w: &Work, a: &mut [f64], b: &mut [f64]) -> u64 {
        match self {
            // Every aarch64 CPU has fused multiply-add; on old x86 it would be emulated.
            Self::Base => block::<{ cfg!(target_arch = "aarch64") }>(w, a, b),
            // SAFETY: `pick` only returns these after detecting the features.
            #[cfg(target_arch = "x86_64")]
            Self::Avx2 => unsafe { block_avx2(w, a, b) },
            #[cfg(target_arch = "x86_64")]
            Self::Avx512 => unsafe { block_avx512(w, a, b) },
        }
    }
}

/// Instruction sets the test can use here, slowest first.
pub fn instruction_sets() -> Vec<&'static str> {
    [Simd::Base, Simd::Avx2, Simd::Avx512].into_iter().filter_map(|s| Kernel::pick(s).ok()).map(Kernel::name).collect()
}

/// Numbers of the logical CPUs that can be chosen; empty where the system does not allow it.
pub fn cores() -> Vec<usize> {
    core_affinity::get_core_ids().unwrap_or_default().into_iter().map(|c| c.id).collect()
}

pub fn run(config: &Config, control: &Control) -> Result<()> {
    let kernel = Kernel::pick(config.simd)?;
    let work = Work::new();
    let mut a = vec![0.0; N * N];
    let mut b = vec![0.0; N * N];
    let expected = kernel.run(&work, &mut a, &mut b);
    for _ in 0..4 {
        ensure!(
            kernel.run(&work, &mut a, &mut b) == expected,
            "the CPU gives different answers even before the test starts"
        );
    }

    let mut cores = core_affinity::get_core_ids().unwrap_or_default();
    if !config.cores.is_empty() {
        cores.retain(|c| config.cores.contains(&c.id));
    }
    // One block, checked and counted.
    let step = |worker: &Worker, cpu: usize, a: &mut [f64], b: &mut [f64]| {
        let started = Instant::now();
        for _ in 0..16 {
            let got = kernel.run(std::hint::black_box(&work), a, b);
            if got != expected {
                worker.error(1, || format!("logical CPU {cpu}: got {got:016x}, expected {expected:016x}"));
            }
        }
        worker.add(16 * FLOPS, started.elapsed());
    };

    if let Some(seconds) = config.cycle_seconds.filter(|_| config.test == Test::Cpu) {
        ensure!(!cores.is_empty(), "this system does not allow choosing cores");
        let workers: Vec<OnceCell<_>> = cores.iter().map(|_| OnceCell::new()).collect();
        for (core, slot) in cores.iter().zip(&workers).cycle() {
            if control.stopped() {
                break;
            }
            core_affinity::set_for_current(*core);
            let worker = slot.get_or_init(|| control.worker(format!("CPU {}", core.id), "GFLOPS per core"));
            let turn = Instant::now();
            while !control.stopped() && turn.elapsed().as_secs() < seconds {
                step(worker, core.id, &mut a, &mut b);
                control.pace();
            }
        }
        return Ok(());
    }

    let workers: Vec<_> = (0..config.thread_count()).map(|i| control.worker(format!("Thread {i}"), "GFLOPS")).collect();
    std::thread::scope(|scope| {
        for (i, worker) in workers.iter().enumerate() {
            let core = (!cores.is_empty()).then(|| cores[i % cores.len()]);
            let step = &step;
            scope.spawn(move || {
                // Pinned, so an error names the core that made it.
                if let Some(core) = core {
                    core_affinity::set_for_current(core);
                }
                let mut a = vec![0.0; N * N];
                let mut b = vec![0.0; N * N];
                while !control.stopped() {
                    step(worker, core.map_or(i, |c| c.id), &mut a, &mut b);
                    control.pace();
                }
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeatable_and_sensitive_to_one_flipped_bit() {
        let mut work = Work::new();
        let (mut a, mut b) = (vec![0.0; N * N], vec![0.0; N * N]);
        for simd in [Simd::Base, Simd::Auto] {
            let kernel = Kernel::pick(simd).unwrap();
            let good = kernel.run(&work, &mut a, &mut b);
            assert_eq!(good, kernel.run(&work, &mut a, &mut b));
            assert!(b.iter().all(|v| v.is_finite() && *v > 0.0 && *v < 1.0));
            work.start[1234] = f64::from_bits(work.start[1234].to_bits() ^ (1 << 40));
            assert_ne!(good, kernel.run(&work, &mut a, &mut b));
            work.start[1234] = f64::from_bits(work.start[1234].to_bits() ^ (1 << 40));
        }
    }
}
