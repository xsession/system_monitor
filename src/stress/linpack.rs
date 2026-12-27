//! Linpack-style test: solve a dense system of equations by LU decomposition
//! with row exchanges, then check the answer against the original system.

use std::time::Instant;

use anyhow::{Context, Result, ensure};

use super::cpu::{Kernel, mix};
use super::{Config, Control};

/// Columns eliminated per step. A strip of this height and `TILE` width fits L2.
const NB: usize = 64;
const TILE: usize = 256;
/// The usual Linpack limit for the scaled residual.
const TOLERANCE: f64 = 16.0;

fn entry(i: usize, j: usize) -> f64 {
    (mix((i as u64) << 32 | j as u64) >> 11) as f64 / (1u64 << 53) as f64 - 0.5
}

/// rows -= left * top, where each row keeps its factors in columns `k..k + nb`
/// and `top` holds the `nb` finished rows from column `k + nb` on.
#[inline(always)]
fn update<const FMA: bool>(rows: &mut [f64], top: &[f64], n: usize, k: usize, nb: usize) {
    let from = k + nb;
    let width = n - from;
    for tile in (0..width).step_by(TILE) {
        let len = TILE.min(width - tile);
        for row in rows.chunks_exact_mut(n) {
            let (left, right) = row.split_at_mut(from);
            let factors = &left[k..];
            let out = &mut right[tile..tile + len];
            let line = |p: usize| &top[p * width + tile..][..len];
            let mut p = 0;
            // Four lines at a time: fewer trips to memory for the row itself.
            while p + 4 <= nb {
                let f = [-factors[p], -factors[p + 1], -factors[p + 2], -factors[p + 3]];
                let (a, b, c, d) = (line(p), line(p + 1), line(p + 2), line(p + 3));
                for ((((o, a), b), c), d) in out.iter_mut().zip(a).zip(b).zip(c).zip(d) {
                    *o = if FMA {
                        f[3].mul_add(*d, f[2].mul_add(*c, f[1].mul_add(*b, f[0].mul_add(*a, *o))))
                    } else {
                        *o + f[0] * a + f[1] * b + f[2] * c + f[3] * d
                    };
                }
                p += 4;
            }
            for (p, factor) in factors.iter().enumerate().take(nb).skip(p) {
                for (o, a) in out.iter_mut().zip(line(p)) {
                    *o -= factor * a;
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn update_avx2(rows: &mut [f64], top: &[f64], n: usize, k: usize, nb: usize) {
    update::<true>(rows, top, n, k, nb);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,fma")]
fn update_avx512(rows: &mut [f64], top: &[f64], n: usize, k: usize, nb: usize) {
    update::<true>(rows, top, n, k, nb);
}

fn run_update(kernel: Kernel, rows: &mut [f64], top: &[f64], n: usize, k: usize, nb: usize) {
    match kernel {
        Kernel::Base => update::<{ cfg!(target_arch = "aarch64") }>(rows, top, n, k, nb),
        // SAFETY: `Kernel::pick` only returns these after detecting the features.
        #[cfg(target_arch = "x86_64")]
        Kernel::Avx2 => unsafe { update_avx2(rows, top, n, k, nb) },
        #[cfg(target_arch = "x86_64")]
        Kernel::Avx512 => unsafe { update_avx512(rows, top, n, k, nb) },
    }
}

fn swap_rows(a: &mut [f64], n: usize, i: usize, j: usize) {
    if i != j {
        let (low, high) = a.split_at_mut(i.max(j) * n);
        low[i.min(j) * n..][..n].swap_with_slice(&mut high[..n]);
    }
}

/// Solve a·x = b in place; `a` is n×n by rows. None when stopped or singular.
fn solve(
    a: &mut [f64],
    b: &mut [f64],
    n: usize,
    threads: usize,
    kernel: Kernel,
    stopped: impl Fn() -> bool,
) -> Option<()> {
    let mut top = vec![0.0; NB * n];
    for k in (0..n).step_by(NB) {
        if stopped() {
            return None;
        }
        let nb = NB.min(n - k);
        // Eliminate the next few columns, exchanging whole rows.
        for c in k..k + nb {
            let pivot = (c..n).max_by(|x, y| a[x * n + c].abs().total_cmp(&a[y * n + c].abs()))?;
            if a[pivot * n + c] == 0.0 || !a[pivot * n + c].is_finite() {
                return None;
            }
            swap_rows(a, n, c, pivot);
            b.swap(c, pivot);
            let (done, below) = a.split_at_mut((c + 1) * n);
            let line = &done[c * n..];
            for row in below.chunks_exact_mut(n) {
                let f = row[c] / line[c];
                row[c] = f;
                for j in c + 1..k + nb {
                    row[j] -= f * line[j];
                }
            }
        }
        let from = k + nb;
        if from == n {
            break;
        }
        // Finish these rows to the right of the eliminated columns.
        for i in k + 1..from {
            let (done, rest) = a.split_at_mut(i * n);
            let row = &mut rest[..n];
            for p in k..i {
                let f = row[p];
                for (o, v) in row[from..].iter_mut().zip(&done[p * n + from..(p + 1) * n]) {
                    *o -= f * v;
                }
            }
        }
        let width = n - from;
        for (p, line) in top.chunks_exact_mut(width).take(nb).enumerate() {
            line.copy_from_slice(&a[(k + p) * n + from..(k + p + 1) * n]);
        }
        let share = (n - from).div_ceil(threads) * n;
        std::thread::scope(|s| {
            for rows in a[from * n..].chunks_mut(share) {
                let top = &top;
                s.spawn(move || run_update(kernel, rows, top, n, k, nb));
            }
        });
    }
    let dot = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(x, y)| x * y).sum::<f64>();
    for i in 0..n {
        b[i] -= dot(&a[i * n..i * n + i], &b[..i]);
    }
    for i in (0..n).rev() {
        b[i] = (b[i] - dot(&a[i * n + i + 1..(i + 1) * n], &b[i + 1..])) / a[i * n + i];
    }
    Some(())
}

/// How far off the answer is, scaled so that rounding alone stays below ~1.
fn residual(x: &[f64]) -> f64 {
    let n = x.len();
    let (mut worst, mut norm) = (0.0f64, 0.0f64);
    for i in 0..n {
        let (mut sum, mut size) = (-1.0, 0.0);
        for (j, x) in x.iter().enumerate() {
            let a = entry(i, j);
            sum += a * x;
            size += a.abs();
        }
        worst = worst.max(sum.abs());
        norm = norm.max(size);
    }
    let largest = x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let r = worst / (norm * largest * n as f64 * f64::EPSILON);
    // max() skips NaN, so look for it explicitly.
    if x.iter().all(|v| v.is_finite()) { r } else { f64::INFINITY }
}

pub fn run(config: &Config, control: &Control, available: u64) -> Result<()> {
    let kernel = Kernel::pick(config.simd)?;
    let bytes = config.memory_mb.unwrap_or(if config.seconds < 30 { 64 } else { 256 }) << 20;
    ensure!(
        available == 0 || bytes <= available / 10 * 8,
        "only {} MiB can be used safely right now",
        (available / 10 * 8) >> 20
    );
    let n = ((bytes / 8) as f64).sqrt() as usize / NB * NB;
    let threads = config.thread_count();
    let mut a: Vec<f64> = Vec::new();
    a.try_reserve_exact(n * n).context("the system refused to give that much memory")?;
    a.resize(n * n, 0.0);
    let worker = control.worker(format!("{n} equations"), "GFLOPS (Linpack)");
    let size = n as u64;
    let flops = 2 * size * size * size / 3 + 2 * size * size;
    let mut first: Option<Vec<f64>> = None;
    while !control.stopped() {
        std::thread::scope(|s| {
            for (t, rows) in a.chunks_mut(n.div_ceil(threads) * n).enumerate() {
                s.spawn(move || {
                    let base = t * n.div_ceil(threads);
                    for (i, row) in rows.chunks_exact_mut(n).enumerate() {
                        row.iter_mut().enumerate().for_each(|(j, v)| *v = entry(base + i, j));
                    }
                });
            }
        });
        let mut x = vec![1.0; n];
        let started = Instant::now();
        let solved = solve(&mut a, &mut x, n, threads, kernel, || control.stopped());
        let took = started.elapsed();
        if control.stopped() && solved.is_none() {
            break;
        }
        let r = if solved.is_some() { residual(&x) } else { f64::INFINITY };
        if r > TOLERANCE {
            worker.error(1, || format!("the answer is off by {r:.3e}, more than {TOLERANCE} allowed"));
        } else if first.as_ref().is_some_and(|f| *f != x) {
            worker.error(1, || "the same equations gave a different answer than before".into());
        }
        first.get_or_insert(x);
        worker.add(flops, took);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stress::Simd;

    #[test]
    fn solves_and_notices_damage() {
        let n = 200; // Not a multiple of the block size.
        let fresh = || (0..n * n).map(|i| entry(i / n, i % n)).collect::<Vec<_>>();
        let mut answers = Vec::new();
        for (simd, threads) in [(Simd::Base, 1), (Simd::Auto, 1), (Simd::Auto, 3)] {
            let (mut a, mut x) = (fresh(), vec![1.0; n]);
            solve(&mut a, &mut x, n, threads, Kernel::pick(simd).unwrap(), || false).unwrap();
            assert!(residual(&x) < TOLERANCE, "{}", residual(&x));
            answers.push(x);
        }
        assert_eq!(answers[1], answers[2], "the number of threads must not change the answer");
        answers[0][17] *= 1.0 + 1e-9;
        assert!(residual(&answers[0]) > TOLERANCE);
        answers[0][17] = f64::NAN;
        assert!(residual(&answers[0]) > TOLERANCE);
    }
}
