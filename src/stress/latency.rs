//! Speed of the memory hierarchy: how long one access takes and how much data
//! one core can read per second, for each cache level and for RAM.

use std::time::{Duration, Instant};

use anyhow::{Result, ensure};

use super::cpu::{Kernel, mix};
use super::{Config, Control};

const LINE: usize = 64;
const SLOT: usize = LINE / size_of::<usize>();

/// Data caches the first core can use, smallest first: (level, bytes).
pub fn caches() -> Vec<(u32, usize)> {
    let mut list = detect();
    list.retain(|(level, size)| (1..=4).contains(level) && *size >= 4096);
    list.sort_unstable();
    list.dedup_by_key(|c| c.0);
    list
}

#[cfg(target_arch = "x86_64")]
fn detect() -> Vec<(u32, usize)> {
    use std::arch::x86_64::{__cpuid, __cpuid_count};
    // Newer compilers consider these safe.
    #[allow(unused_unsafe)]
    // SAFETY: every x86-64 processor has the CPUID instruction.
    let (id, sub) = (|leaf| unsafe { __cpuid(leaf) }, |leaf, n| unsafe { __cpuid_count(leaf, n) });
    let amd = matches!(id(0).ebx.to_le_bytes(), [b'A', b'u', b't', b'h'] | [b'H', b'y', b'g', b'o']);
    let (leaf, last) = if amd { (0x8000_001D, id(0x8000_0000).eax) } else { (4, id(0).eax) };
    if last < leaf {
        return Vec::new();
    }
    let parts = (0..16).map(|n| sub(leaf, n)).take_while(|r| r.eax & 31 != 0);
    parts
        .filter(|r| r.eax & 31 != 2) // Instructions only.
        .map(|r| {
            let field = |value: u32, shift: u32, bits: u32| ((value >> shift) & ((1 << bits) - 1)) as usize + 1;
            let size = field(r.ebx, 22, 10) * field(r.ebx, 12, 10) * field(r.ebx, 0, 12) * (r.ecx as usize + 1);
            ((r.eax >> 5) & 7, size)
        })
        .collect()
}

#[cfg(all(not(target_arch = "x86_64"), any(target_os = "linux", target_os = "android")))]
fn detect() -> Vec<(u32, usize)> {
    use crate::util::read;
    let dirs = std::fs::read_dir("/sys/devices/system/cpu/cpu0/cache").into_iter().flatten().flatten();
    dirs.filter_map(|d| {
        let get = |f: &str| read(d.path().join(f));
        let size = get("size")?;
        let bytes = match size.strip_suffix('K') {
            Some(k) => k.parse::<usize>().ok()? << 10,
            None => size.strip_suffix('M')?.parse::<usize>().ok()? << 20,
        };
        (get("type")? != "Instruction").then_some((get("level")?.parse().ok()?, bytes))
    })
    .collect()
}

#[cfg(target_os = "macos")]
#[cfg(not(target_arch = "x86_64"))]
fn detect() -> Vec<(u32, usize)> {
    let read = |name: &str| crate::util::run("sysctl", &["-n", name], Duration::from_secs(5)).ok()?.trim().parse().ok();
    let names = [(1, "hw.perflevel0.l1dcachesize"), (2, "hw.perflevel0.l2cachesize")];
    names.into_iter().filter_map(|(level, name)| Some((level, read(name)?))).collect()
}

#[cfg(not(any(target_arch = "x86_64", target_os = "linux", target_os = "android", target_os = "macos")))]
fn detect() -> Vec<(u32, usize)> {
    Vec::new()
}

/// Every cache line points to another one, in one big random loop.
fn chain(bytes: usize) -> Vec<usize> {
    let lines = (bytes / LINE).max(2);
    let mut order: Vec<usize> = (0..lines).collect();
    for i in (1..lines).rev() {
        order.swap(i, (mix(i as u64) % (i as u64 + 1)) as usize);
    }
    let mut data = vec![0; lines * SLOT];
    for (i, from) in order.iter().enumerate() {
        data[from * SLOT] = order[(i + 1) % lines] * SLOT;
    }
    data
}

/// Follow the chain for whole laps; returns nanoseconds per access.
fn chase(data: &[usize], accesses: usize) -> Option<f64> {
    let lines = data.len() / SLOT;
    let steps = accesses.div_ceil(lines) * lines;
    let started = Instant::now();
    let mut at = 0;
    for _ in 0..steps {
        at = data[at];
    }
    let took = started.elapsed();
    // A whole number of laps ends where it began.
    (std::hint::black_box(at) == 0).then(|| took.as_nanos() as f64 / steps as f64)
}

#[inline(always)]
fn add_up(data: &[usize]) -> usize {
    let (blocks, _) = data.as_chunks::<32>();
    let mut sums = [0usize; 32];
    for b in blocks {
        for (s, v) in sums.iter_mut().zip(b) {
            *s = s.wrapping_add(*v);
        }
    }
    sums.iter().fold(0, |a, b| a.wrapping_add(*b))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn add_up_avx2(data: &[usize]) -> usize {
    add_up(data)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
fn add_up_avx512(data: &[usize]) -> usize {
    add_up(data)
}

fn sum(kernel: Kernel, data: &[usize]) -> usize {
    match kernel {
        Kernel::Base => add_up(data),
        // SAFETY: `Kernel::pick` only returns these after detecting the features.
        #[cfg(target_arch = "x86_64")]
        Kernel::Avx2 => unsafe { add_up_avx2(data) },
        #[cfg(target_arch = "x86_64")]
        Kernel::Avx512 => unsafe { add_up_avx512(data) },
    }
}

/// Bytes per nanosecond, which is GB/s. None when a sum is wrong.
fn read_speed(kernel: Kernel, data: &[usize], bytes: usize, expected: usize) -> Option<f64> {
    let size = size_of_val(data);
    let rounds = bytes.div_ceil(size);
    let started = Instant::now();
    let good = (0..rounds).all(|_| sum(kernel, std::hint::black_box(data)) == expected);
    let took = started.elapsed();
    good.then(|| (rounds * size) as f64 / took.as_nanos().max(1) as f64)
}

pub fn run(config: &Config, control: &Control) -> Result<()> {
    let kernel = Kernel::pick(config.simd)?;
    let mut cores = core_affinity::get_core_ids().unwrap_or_default();
    cores.retain(|c| config.cores.is_empty() || config.cores.contains(&c.id));
    if let Some(core) = cores.first() {
        core_affinity::set_for_current(*core);
    }
    let caches = caches();
    let largest = caches.iter().map(|c| c.1).max().unwrap_or(32 << 20);
    let mut levels: Vec<(String, usize)> = if caches.is_empty() {
        [16 << 10, 256 << 10, 4 << 20].map(|s| (format!("{} KiB block", s >> 10), s)).into()
    } else {
        // Half of each cache, so that other data does not push the test out.
        caches.iter().map(|(level, size)| (format!("L{level}"), size / 2)).collect()
    };
    levels.push(("RAM".into(), (largest * 4).clamp(64 << 20, 512 << 20)));
    ensure!(!control.stopped(), "stopped before it began");

    struct Level {
        data: Vec<usize>,
        expected: usize,
        delay: std::sync::Arc<super::Worker>,
        speed: std::sync::Arc<super::Worker>,
        best: (f64, f64),
    }
    let mut list = Vec::new();
    for (name, bytes) in levels {
        let data = chain(bytes);
        // Units name the level, so that levels are never added together.
        let unit = |text: String| -> &'static str { UNITS.iter().find(|u| **u == text).copied().unwrap_or("GB/s") };
        let (ns, gbs) = match name.split_once(' ') {
            None => (unit(format!("ns {name}")), unit(format!("GB/s {name}"))),
            Some(_) => match list.len() {
                0 => ("ns L1", "GB/s L1"),
                1 => ("ns L2", "GB/s L2"),
                _ => ("ns L3", "GB/s L3"),
            },
        };
        list.push(Level {
            expected: sum(kernel, &data),
            data,
            delay: control.worker(format!("{name} access time"), ns),
            speed: control.worker(format!("{name} reading, one core"), gbs),
            best: (f64::MAX, 0.0),
        });
    }
    // The best of many short rounds is the figure least disturbed by other programs.
    let deadline = Instant::now() + Duration::from_secs(config.seconds);
    while !control.stopped() && Instant::now() < deadline {
        for l in &mut list {
            if control.stopped() {
                break;
            }
            let big = l.data.len() * size_of::<usize>() > 32 << 20;
            match chase(&l.data, if big { 1 << 20 } else { 1 << 22 }) {
                Some(ns) => l.best.0 = l.best.0.min(ns),
                None => l.delay.error(1, || "the chain of addresses was read wrongly".into()),
            }
            match read_speed(kernel, &l.data, 256 << 20, l.expected) {
                Some(speed) => l.best.1 = l.best.1.max(speed),
                None => l.speed.error(1, || "the data added up differently than before".into()),
            }
            if l.best.0 < f64::MAX && l.best.1 > 0.0 {
                l.delay.measured(l.best.0);
                l.speed.measured(l.best.1);
            }
        }
    }
    Ok(())
}

const UNITS: [&str; 10] =
    ["ns L1", "ns L2", "ns L3", "ns L4", "ns RAM", "GB/s L1", "GB/s L2", "GB/s L3", "GB/s L4", "GB/s RAM"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chain_visits_every_line_once() {
        let data = chain(100 * LINE);
        let (mut at, mut seen) = (0, std::collections::HashSet::new());
        while seen.insert(at) {
            at = data[at];
        }
        assert_eq!((at, seen.len()), (0, 100));
        assert!(chase(&data, 1000).unwrap() > 0.0);
    }

    #[test]
    fn sums_agree_and_notice_damage() {
        let mut data = chain(64 << 10);
        let expected = sum(Kernel::Base, &data);
        assert_eq!(sum(Kernel::pick(Default::default()).unwrap(), &data), expected);
        assert!(read_speed(Kernel::Base, &data, 1 << 20, expected).is_some());
        data[8] ^= 1;
        assert!(read_speed(Kernel::Base, &data, 1 << 20, expected).is_none());
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn caches_grow_with_their_level() {
        let list = caches();
        assert!(list.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1), "{list:?}");
    }
}
