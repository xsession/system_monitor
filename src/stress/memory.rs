//! RAM test: moving inversions over solid, alternating, address and random
//! patterns. It covers memory the OS hands out, not what the OS itself uses.

use std::time::Instant;

use anyhow::{Context, Result, ensure};

use super::{Config, Control, Worker};

#[derive(Debug, Clone, Copy)]
enum Pattern {
    Fixed(u64),
    Address,
    Random(u64),
}

impl Pattern {
    #[inline(always)]
    fn at(self, index: usize) -> u64 {
        match self {
            Pattern::Fixed(v) => v,
            Pattern::Address => index as u64,
            Pattern::Random(seed) => {
                let x = (index as u64 ^ seed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                (x ^ (x >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93)
            }
        }
    }
}

const PATTERNS: [Pattern; 6] = [
    Pattern::Fixed(0),
    Pattern::Fixed(0xAAAA_AAAA_AAAA_AAAA),
    Pattern::Fixed(0x3333_3333_3333_3333),
    Pattern::Fixed(0x0101_0101_0101_0101),
    Pattern::Address,
    Pattern::Random(0),
];

/// Small enough to stop promptly, large enough to spill out of every cache
/// because each pass covers the whole buffer before returning.
const STEP: usize = 1 << 20;

struct Region<'a> {
    data: &'a mut [u64],
    worker: &'a Worker,
    control: &'a Control,
}

impl Region<'_> {
    /// Visit the buffer in steps: verify `expect`, then write `store`.
    fn pass(&mut self, expect: Option<(Pattern, u64)>, store: Option<(Pattern, u64)>, backwards: bool) {
        let steps = self.data.len().div_ceil(STEP);
        for n in 0..steps {
            if self.control.stopped() {
                return;
            }
            let n = if backwards { steps - 1 - n } else { n };
            let base = n * STEP;
            let end = (base + STEP).min(self.data.len());
            // Opaque to the optimiser, so reads and writes really happen.
            let part = std::hint::black_box(&mut self.data[base..end]);
            let started = Instant::now();
            let mut bytes = 0;
            if let Some((p, flip)) = expect {
                bytes += part.len() * 8;
                let wrong: u64 = part.iter().enumerate().map(|(i, v)| u64::from(*v != p.at(base + i) ^ flip)).sum();
                if wrong > 0 {
                    self.worker.error(wrong, || {
                        let (i, got) = part
                            .iter()
                            .enumerate()
                            .find(|(i, v)| **v != p.at(base + i) ^ flip)
                            .map_or((0, 0), |(i, v)| (i, *v));
                        let want = p.at(base + i) ^ flip;
                        format!("offset {:#x}: read {got:016x}, expected {want:016x}", (base + i) * 8)
                    });
                }
            }
            if let Some((p, flip)) = store {
                bytes += part.len() * 8;
                part.iter_mut().enumerate().for_each(|(i, v)| *v = p.at(base + i) ^ flip);
            }
            self.worker.add(bytes as u64, started.elapsed());
        }
    }

    fn moving_inversions(&mut self, p: Pattern) {
        self.pass(None, Some((p, 0)), false);
        self.pass(Some((p, 0)), Some((p, !0)), false);
        self.pass(Some((p, !0)), Some((p, 0)), true);
        self.pass(Some((p, 0)), None, false);
    }
}

pub fn run(config: &Config, control: &Control, available: u64) -> Result<()> {
    let mib = 1u64 << 20;
    // Leave room for everything else that is running.
    let ceiling = available / 10 * 8;
    let bytes = config.memory_mb.map_or(available / 2, |m| m * mib);
    ensure!(available == 0 || bytes <= ceiling, "only {} MiB can be tested safely right now", ceiling / mib);
    let bytes = if bytes == 0 { 512 * mib } else { bytes };
    let count = config.threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    let words = (bytes / 8) as usize / count;
    let buffers: Vec<Vec<u64>> = (0..count)
        .map(|_| {
            let mut v = Vec::new();
            v.try_reserve_exact(words).context("the system refused to give that much memory")?;
            Ok(v)
        })
        .collect::<Result<_>>()?;
    let workers: Vec<_> = (0..count).map(|i| control.worker(format!("Block {i}"), "GB/s")).collect();
    std::thread::scope(|scope| {
        for (mut buffer, worker) in buffers.into_iter().zip(&workers) {
            scope.spawn(move || {
                buffer.resize(words, 0);
                let mut region = Region { data: &mut buffer, worker, control };
                let mut round = 0u64;
                while !control.stopped() {
                    for p in PATTERNS {
                        let p = if let Pattern::Random(_) = p { Pattern::Random(round + 1) } else { p };
                        region.moving_inversions(p);
                    }
                    round += 1;
                }
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn finds_a_corrupted_word() {
        let control = Control::default();
        let worker = control.worker("t", "GB/s");
        let mut data = vec![0u64; STEP + 100];
        let mut region = Region { data: &mut data, worker: &worker, control: &control };
        for p in PATTERNS {
            region.moving_inversions(p);
        }
        assert_eq!(worker.errors.load(Relaxed), 0);
        region.pass(None, Some((Pattern::Address, 0)), false);
        region.data[STEP + 7] ^= 4;
        region.pass(Some((Pattern::Address, 0)), None, true);
        assert_eq!(worker.errors.load(Relaxed), 1);
        let text = worker.first_error.lock().unwrap().clone().unwrap();
        assert!(text.starts_with(&format!("offset {:#x}", (STEP + 7) * 8)), "{text}");
    }
}
