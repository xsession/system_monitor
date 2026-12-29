//! Stability tests and benchmarks. Every test checks its own results, so a
//! run yields both a verdict (did the hardware compute correctly?) and a score.

pub mod cpu;
#[cfg(feature = "gpu-stress")]
pub mod gpu;
pub mod latency;
pub mod linpack;
pub mod memory;
pub mod storage;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::diary::{self, Entry};
use crate::hub::Hub;
use crate::model::{Category, Kind, Reading};
use crate::util::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Test {
    /// Matrix arithmetic on every core
    Cpu,
    /// Solve large systems of equations and check the answers
    Linpack,
    /// Write and verify patterns in RAM
    Memory,
    /// CPU and memory at the same time
    CpuRam,
    /// Shader arithmetic on the GPU
    Gpu,
    /// Write and verify patterns in GPU memory
    Vram,
    /// CPU and GPU together, for the power supply and cooling
    Power,
    /// CPU, RAM, GPU and GPU memory all at once
    Combined,
    /// Write, read back and verify a temporary file
    Storage,
    /// Delay and bandwidth of every cache level and of RAM
    Latency,
    /// No load: only record the sensors
    Monitor,
}

/// How the load changes over time. Changes provoke voltage swings that a
/// steady load never shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Load {
    /// Full load all the time
    #[default]
    Steady,
    /// Climb from light to full load, over and over
    Sweep,
    /// Jump between idle and full load
    Switch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Simd {
    #[default]
    Auto,
    Base,
    Avx2,
    Avx512,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub test: Test,
    pub seconds: u64,
    /// CPU and memory threads; all of them when absent.
    pub threads: Option<usize>,
    pub simd: Simd,
    /// Logical CPUs to load; all of them when empty.
    pub cores: Vec<usize>,
    /// Load one core at a time and move on after this many seconds.
    pub cycle_seconds: Option<u64>,
    pub load: Load,
    /// RAM or test file size, in MiB; a safe default when absent.
    pub memory_mb: Option<u64>,
    /// GPU memory to test, in MiB; a safe default when absent.
    pub vram_mb: Option<u64>,
    /// Indexes into the GPU list, tested at the same time; the first GPU when empty.
    pub gpus: Vec<usize>,
    /// Folder on the drive to test.
    pub folder: Option<PathBuf>,
    pub cpu_limit: f64,
    pub gpu_limit: f64,
    pub stop_on_error: bool,
    pub label: Option<String>,
    /// A program to run in place of a built-in test. Never read from files or
    /// requests, so only someone at the command line can start one.
    #[serde(skip)]
    pub command: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            test: Test::Cpu,
            seconds: 60,
            threads: None,
            simd: Simd::Auto,
            cores: Vec::new(),
            cycle_seconds: None,
            load: Load::Steady,
            memory_mb: None,
            vram_mb: None,
            gpus: Vec::new(),
            folder: None,
            cpu_limit: 95.0,
            gpu_limit: 88.0,
            stop_on_error: true,
            label: None,
            command: Vec::new(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!((3..=86_400).contains(&self.seconds), "a test runs for 3 seconds to 24 hours");
        ensure!(self.threads.is_none_or(|t| (1..=1024).contains(&t)), "threads must be between 1 and 1024");
        ensure!(self.memory_mb.is_none_or(|m| (16..=1 << 24).contains(&m)), "test at least 16 MiB");
        ensure!(self.vram_mb.is_none_or(|m| (16..=1 << 20).contains(&m)), "test at least 16 MiB of GPU memory");
        ensure!(self.cycle_seconds.is_none_or(|c| (1..=3600).contains(&c)), "stay on a core for 1 second to 1 hour");
        for limit in [self.cpu_limit, self.gpu_limit] {
            ensure!((40.0..=110.0).contains(&limit), "temperature limits must be between 40 and 110 °C");
        }
        ensure!(self.label.as_ref().is_none_or(|l| l.len() <= 100), "the label is too long");
        ensure!(self.gpus.len() <= 16, "too many GPUs");
        if self.uses_simd() {
            cpu::Kernel::pick(self.simd)?;
            let known = cpu::cores();
            if let Some(c) = self.cores.iter().find(|c| !known.is_empty() && !known.contains(c)) {
                bail!("there is no logical CPU {c}");
            }
        }
        ensure!(cfg!(feature = "gpu-stress") || !self.uses_gpu(), "this build has no GPU tests");
        if let (Test::Storage, Some(f)) = (self.test, &self.folder) {
            ensure!(f.is_absolute() && f.is_dir(), "{} is not a folder", f.display());
        }
        Ok(())
    }

    fn uses_cpu(&self) -> bool {
        matches!(self.test, Test::Cpu | Test::CpuRam | Test::Power | Test::Combined)
    }

    pub fn uses_simd(&self) -> bool {
        self.uses_cpu() || matches!(self.test, Test::Linpack | Test::Latency)
    }

    pub fn uses_ram(&self) -> bool {
        matches!(self.test, Test::Memory | Test::CpuRam | Test::Combined)
    }

    pub fn uses_gpu(&self) -> bool {
        self.uses_core() || self.uses_vram()
    }

    fn uses_core(&self) -> bool {
        matches!(self.test, Test::Gpu | Test::Power | Test::Combined)
    }

    pub fn uses_vram(&self) -> bool {
        matches!(self.test, Test::Vram | Test::Combined)
    }

    pub fn uses_threads(&self) -> bool {
        self.uses_cpu() || self.uses_ram() || matches!(self.test, Test::Linpack | Test::Storage)
    }

    fn thread_count(&self) -> usize {
        let all = || {
            if self.cores.is_empty() || !self.uses_cpu() {
                std::thread::available_parallelism().map_or(1, |n| n.get())
            } else {
                self.cores.len()
            }
        };
        self.threads.unwrap_or_else(all)
    }

    /// What sets this run apart, for tables.
    pub fn describe(&self) -> String {
        if let Some(l) = self.label.as_ref().filter(|l| !l.trim().is_empty()) {
            return l.clone();
        }
        let mut parts = vec![
            match self.test {
                Test::Cpu => "CPU",
                Test::Linpack => "Linpack",
                Test::Memory => "Memory",
                Test::CpuRam => "CPU + memory",
                Test::Gpu => "GPU",
                Test::Vram => "GPU memory",
                Test::Power => "CPU + GPU",
                Test::Combined => "Everything",
                Test::Storage => "Drive",
                Test::Latency => "Cache and memory speed",
                Test::Monitor => "Monitoring only",
            }
            .to_string(),
        ];
        if let Some(s) = self.cycle_seconds.filter(|_| self.test == Test::Cpu) {
            parts.push(format!("core by core, {s} s each"));
        } else if self.uses_threads() && (self.test != Test::Storage || self.threads.is_some()) {
            let threads = |t| format!("{t} thread{}", if t == 1 { "" } else { "s" });
            parts.push(self.threads.map_or("all threads".into(), threads));
        }
        if !self.cores.is_empty() && (self.uses_cpu() || self.test == Test::Latency) {
            parts.push(format!("CPU {}", self.cores.iter().map(usize::to_string).collect::<Vec<_>>().join("+")));
        }
        if self.uses_simd() {
            parts.push(cpu::Kernel::pick(self.simd).map_or("?", |k| k.name()).into());
        }
        if self.load != Load::Steady && (self.uses_cpu() || self.uses_core()) {
            parts.push(if self.load == Load::Sweep { "sweeping load" } else { "switching load" }.into());
        }
        if let Some(m) =
            self.memory_mb.filter(|_| self.uses_ram() || matches!(self.test, Test::Linpack | Test::Storage))
        {
            parts.push(format!("{m} MiB"));
        }
        if let Some(m) = self.vram_mb.filter(|_| self.uses_vram()) {
            parts.push(format!("{m} MiB on the GPU"));
        }
        if self.uses_gpu() {
            let list: Vec<_> = self.gpu_list().iter().map(usize::to_string).collect();
            parts.push(format!("GPU {}", list.join("+")));
        }
        if let (Test::Storage, Some(f)) = (self.test, &self.folder) {
            parts.push(f.display().to_string());
        }
        parts.join(", ")
    }

    fn gpu_list(&self) -> Vec<usize> {
        if self.gpus.is_empty() { vec![0] } else { self.gpus.clone() }
    }
}

/// Progress of one worker thread.
pub struct Worker {
    pub label: String,
    unit: &'static str,
    work: AtomicU64,
    nanos: AtomicU64,
    errors: AtomicU64,
    first_error: Mutex<Option<String>>,
    measured: Mutex<Option<f64>>,
}

impl Worker {
    /// Set the score directly, for figures that are not "billions per second".
    pub fn measured(&self, value: f64) {
        *lock(&self.measured) = Some(value);
    }

    /// Record a finished and verified block of work.
    pub fn add(&self, work: u64, took: Duration) {
        self.work.fetch_add(work, Relaxed);
        self.nanos.fetch_add(took.as_nanos() as u64, Relaxed);
    }

    pub fn error(&self, count: u64, detail: impl FnOnce() -> String) {
        self.errors.fetch_add(count, Relaxed);
        lock(&self.first_error).get_or_insert_with(detail);
    }
}

/// Shared by all workers of one run.
pub struct Control {
    stop: AtomicBool,
    load: Load,
    began: Instant,
    workers: Mutex<Vec<Arc<Worker>>>,
    /// A test that could not run at all.
    fatal: Mutex<Option<String>>,
}

impl Default for Control {
    fn default() -> Self {
        Self::new(Load::Steady)
    }
}

/// Is a load of this shape resting at this moment?
fn resting(load: Load, at: Duration) -> bool {
    const SLICE: f64 = 0.4;
    const CLIMB: f64 = 30.0;
    let t = at.as_secs_f64();
    match load {
        Load::Steady => false,
        Load::Switch => t % 1.0 >= 0.5,
        Load::Sweep => t % SLICE >= SLICE * (0.1 + 0.9 * (t % CLIMB) / CLIMB),
    }
}

impl Control {
    fn new(load: Load) -> Self {
        Self {
            stop: AtomicBool::new(false),
            load,
            began: Instant::now(),
            workers: Mutex::default(),
            fatal: Mutex::default(),
        }
    }

    /// Wait while the load profile asks for a rest. Workers call this between
    /// blocks; all of them share one clock, so they start and stop together.
    pub fn pace(&self) {
        while !self.stopped() && resting(self.load, self.began.elapsed()) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }

    /// `unit` is what one billion units of work per second are called.
    pub fn worker(&self, label: impl Into<String>, unit: &'static str) -> Arc<Worker> {
        let w = Arc::new(Worker {
            label: label.into(),
            unit,
            work: AtomicU64::new(0),
            nanos: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            first_error: Mutex::new(None),
            measured: Mutex::new(None),
        });
        lock(&self.workers).push(w.clone());
        w
    }

    fn fail(&self, message: String) {
        lock(&self.fatal).get_or_insert(message);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    /// The hardware produced wrong results.
    Errors,
    /// Stopped by the temperature limit.
    Overheated,
    Cancelled,
    /// The test itself could not run.
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Score {
    pub value: f64,
    pub unit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerReport {
    pub label: String,
    pub score: f64,
    pub unit: String,
    pub errors: u64,
    pub first_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SensorSummary {
    pub id: String,
    pub label: String,
    pub category: Category,
    pub kind: Kind,
    pub min: f64,
    pub avg: f64,
    pub max: f64,
    /// Values at `Report::times`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<Option<f32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub id: String,
    pub started: u64,
    pub name: String,
    pub config: Config,
    pub outcome: Outcome,
    pub message: String,
    pub ran_seconds: f64,
    pub errors: u64,
    pub scores: Vec<Score>,
    pub workers: Vec<WorkerReport>,
    pub sensors: Vec<SensorSummary>,
    /// Signs that the hardware slowed itself down.
    pub throttling: Vec<String>,
    /// Errors the hardware itself reported during the run.
    #[serde(default)]
    pub hardware: Vec<String>,
    /// Seconds since the start, one per sample.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<f32>,
}

impl Report {
    /// The report without its timeline, for lists.
    pub fn brief(mut self) -> Self {
        self.times.clear();
        self.sensors.iter_mut().for_each(|s| s.samples.clear());
        self
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub name: String,
    pub config: Config,
    pub elapsed: f64,
    pub position: usize,
    pub total: usize,
    pub errors: u64,
    pub scores: Vec<Score>,
    pub cooling_down: bool,
}

fn worker_reports(control: &Control) -> Vec<WorkerReport> {
    lock(&control.workers)
        .iter()
        .map(|w| WorkerReport {
            label: w.label.clone(),
            // Work per nanosecond is billions per second.
            score: lock(&w.measured)
                .unwrap_or_else(|| w.work.load(Relaxed) as f64 / w.nanos.load(Relaxed).max(1) as f64),
            unit: w.unit.into(),
            errors: w.errors.load(Relaxed),
            first_error: lock(&w.first_error).clone(),
        })
        .collect()
}

fn total_scores(workers: &[WorkerReport], config: &Config) -> Vec<Score> {
    // Cores tested one after another do not add up; their mean is the score.
    let turns = if config.test == Test::Cpu && config.cycle_seconds.is_some() { workers.len().max(1) } else { 1 };
    let mut out: Vec<Score> = Vec::new();
    for w in workers.iter().map(|w| WorkerReport { score: w.score / turns as f64, ..w.clone() }) {
        match out.iter_mut().find(|s| s.unit == w.unit) {
            Some(s) => s.value += w.score,
            None => out.push(Score { value: w.score, unit: w.unit }),
        }
    }
    out
}

/// Follows the sensors during a run: statistics, throttling, temperature limits.
struct Watch {
    config: Config,
    stats: BTreeMap<String, (SensorSummary, f64, u64)>,
    counters: BTreeMap<String, (String, f64, f64)>,
    began: Instant,
    times: Vec<f32>,
    samples: BTreeMap<String, Vec<Option<f32>>>,
    /// Keep every n-th poll, so a day-long run stays a small file.
    stride: usize,
    polls: usize,
    hot_since: Option<Instant>,
    saw_temperature: bool,
}

/// A limit must be exceeded this long before the run stops...
const HOT_FOR: Duration = Duration::from_secs(3);
/// ...unless it is exceeded by this much.
const HOT_MARGIN: f64 = 5.0;
/// Most samples kept per sensor.
const SAMPLES: usize = 600;

/// Counters of faults that a healthy PC never reports. PCI Express link
/// errors are left out: they are corrected by resending, and some boards log
/// them all day.
fn is_fault(id: &str) -> bool {
    id.starts_with("errors/") && !id.starts_with("errors/pcie")
}

impl Watch {
    fn new(config: Config) -> Self {
        Self {
            config,
            stats: BTreeMap::new(),
            counters: BTreeMap::new(),
            began: Instant::now(),
            times: Vec::new(),
            samples: BTreeMap::new(),
            stride: 1,
            polls: 0,
            hot_since: None,
            saw_temperature: false,
        }
    }

    /// Returns a reason to stop.
    fn observe(&mut self, readings: &[Reading], now: Instant) -> Option<String> {
        let mut hottest: Option<(f64, String)> = None;
        let keep = self.polls.is_multiple_of(self.stride);
        self.polls += 1;
        if keep {
            self.times.push(now.saturating_duration_since(self.began).as_secs_f32());
        }
        for r in readings {
            if r.id.starts_with("remote/") {
                continue; // Another machine.
            }
            let label = format!("{} · {}", r.device, r.name);
            if r.id.contains("throttle") || r.id.starts_with("errors/") {
                let c = self.counters.entry(r.id.clone()).or_insert((label, r.value, r.value));
                c.2 = c.2.max(r.value);
                continue;
            }
            let storage = self.config.test == Test::Storage && r.category == Category::Storage;
            if !matches!(r.category, Category::Cpu | Category::Gpu) && !storage {
                continue;
            }
            if r.kind == Kind::Temperature && !storage {
                let limit = if r.category == Category::Cpu { self.config.cpu_limit } else { self.config.gpu_limit };
                self.saw_temperature = true;
                let over = r.value - limit;
                if over >= 0.0 && hottest.as_ref().is_none_or(|(o, _)| over > *o) {
                    hottest = Some((over, format!("{label} reached {:.0} °C (limit {limit:.0} °C)", r.value)));
                }
            }
            let per_thread = r.id.strip_prefix("cpu/").is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()));
            if per_thread
                || !matches!(r.kind, Kind::Temperature | Kind::Power | Kind::Clock | Kind::Voltage | Kind::Fan)
            {
                continue;
            }
            let (s, sum, n) = self.stats.entry(r.id.clone()).or_insert_with(|| {
                let s = SensorSummary {
                    id: r.id.clone(),
                    label,
                    category: r.category,
                    kind: r.kind,
                    min: r.value,
                    avg: 0.0,
                    max: r.value,
                    samples: Vec::new(),
                };
                (s, 0.0, 0)
            });
            if keep {
                let list = self.samples.entry(r.id.clone()).or_default();
                list.resize(self.times.len() - 1, None);
                list.push(Some(r.value as f32));
            }
            (s.min, s.max) = (s.min.min(r.value), s.max.max(r.value));
            *sum += r.value;
            *n += 1;
        }
        if self.times.len() >= SAMPLES {
            let every_other = |i: &mut usize| {
                *i += 1;
                *i % 2 == 1
            };
            let (mut i, times) = (0, &mut self.times);
            times.retain(|_| every_other(&mut i));
            for list in self.samples.values_mut() {
                let mut i = 0;
                list.retain(|_| every_other(&mut i));
            }
            self.stride *= 2;
        }
        let Some((over, reason)) = hottest else {
            self.hot_since = None;
            return None;
        };
        let since = *self.hot_since.get_or_insert(now);
        (over >= HOT_MARGIN || now - since >= HOT_FOR).then_some(reason)
    }

    fn sensors(&self) -> Vec<SensorSummary> {
        let summary = |(s, sum, n): &(SensorSummary, f64, u64)| {
            let mut samples = self.samples.get(&s.id).cloned().unwrap_or_default();
            samples.resize(self.times.len(), None);
            SensorSummary { avg: sum / (*n).max(1) as f64, samples, ..s.clone() }
        };
        self.stats.values().map(summary).collect()
    }

    /// Hardware errors that appeared during the run: all of them, and how many are faults.
    fn hardware(&self) -> (Vec<String>, u64) {
        let new = self.counters.iter().filter(|(id, (_, first, max))| id.starts_with("errors/") && max > first);
        let faults = new.clone().filter(|(id, _)| is_fault(id)).map(|(_, (_, first, max))| (max - first) as u64).sum();
        (new.map(|(_, (label, first, max))| format!("{label}: {:.0} new", max - first)).collect(), faults)
    }

    fn throttling(&self) -> Vec<String> {
        // CPU counters grow; GPU flags go from 0 to 1.
        let throttle = self.counters.iter().filter(|(id, _)| id.contains("throttle")).map(|(_, c)| c);
        let grew = throttle.filter(|(_, first, max)| max > first || (*max == 1.0 && *first == 1.0));
        grew.map(
            |(label, first, max)| {
                if max - first > 1.0 { format!("{label}: {:.0} more", max - first) } else { label.clone() }
            },
        )
        .collect()
    }
}

/// Keep only the GPU sensors of the GPUs that were tested, so that an idle or
/// busier second card does not end up in the comparison.
fn relevant(mut sensors: Vec<SensorSummary>, workers: &[WorkerReport]) -> Vec<SensorSummary> {
    let tested: Vec<&str> = workers
        .iter()
        .filter(|w| w.unit.starts_with("GPU"))
        .map(|w| w.label.trim_end_matches(" memory"))
        .map(|name| match name {
            // These sensors carry the vendor's name, not the model's.
            n if n.contains("Intel") => "Intel GPU",
            n if n.contains("AMD") || n.contains("Radeon") => "amdgpu",
            n => n,
        })
        .collect();
    sensors.retain(|s| s.category != Category::Gpu || tested.iter().any(|t| s.label.contains(t)));
    sensors
}

/// Run the workers of one test. Returns when they have all finished.
fn work(config: &Config, control: &Control, available: u64) {
    std::thread::scope(|scope| {
        let guard = |f: Box<dyn FnOnce() -> Result<()> + Send + '_>| {
            // A driver crash can surface as a panic; report it as a failed test.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => control.fail(format!("{e:#}")),
                Err(_) => control.fail("the test crashed".into()),
            }
        };
        if !config.command.is_empty() {
            scope.spawn(move || guard(Box::new(|| command(config, control))));
            return;
        }
        if config.uses_cpu() {
            scope.spawn(move || guard(Box::new(|| cpu::run(config, control))));
        }
        if config.uses_ram() {
            scope.spawn(move || guard(Box::new(|| memory::run(config, control, available))));
        }
        match config.test {
            Test::Linpack => drop(scope.spawn(move || guard(Box::new(|| linpack::run(config, control, available))))),
            Test::Latency => drop(scope.spawn(move || guard(Box::new(|| latency::run(config, control))))),
            Test::Storage => drop(scope.spawn(move || guard(Box::new(|| storage::run(config, control))))),
            Test::Monitor => {
                while !control.stopped() {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            _ => {}
        }
        #[cfg(feature = "gpu-stress")]
        for index in config.gpu_list() {
            if config.uses_core() {
                scope.spawn(move || guard(Box::new(move || gpu::core(index, control))));
            }
            if config.uses_vram() {
                scope.spawn(move || guard(Box::new(move || gpu::vram(index, config, control))));
            }
        }
    });
}

/// Run someone else's test program and record the sensors meanwhile.
fn command(config: &Config, control: &Control) -> Result<()> {
    let (program, args) = config.command.split_first().context("no program was given")?;
    let mut child =
        std::process::Command::new(program).args(args).spawn().with_context(|| format!("could not start {program}"))?;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "{program} ended with {status}");
            return Ok(());
        }
        if control.stopped() {
            let _ = child.kill();
            child.wait()?;
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Active {
    progress: Progress,
    control: Arc<Control>,
}

pub struct Runner {
    hub: Arc<Hub>,
    active: Mutex<Option<Active>>,
    cancel: AtomicBool,
    last: Mutex<Vec<Report>>,
}

impl Runner {
    pub fn new(hub: Arc<Hub>) -> Arc<Self> {
        Arc::new(Self { hub, active: Mutex::new(None), cancel: AtomicBool::new(false), last: Mutex::default() })
    }

    fn folder(&self) -> PathBuf {
        self.hub.config.data_dir.join("reports")
    }

    /// Carry out the open project: fresh statistics, a log, all runs, and the log ends with them.
    pub fn measure(self: &Arc<Self>) -> Result<PathBuf> {
        let p = self.hub.project().context("no project is open")?;
        ensure!(!p.tests.runs.is_empty(), "the project has no runs. A Monitor run records without any load");
        ensure!(self.progress().is_none(), "a test is already running");
        self.hub.reset_stats();
        let path = self.hub.start_log(None)?;
        if let Err(e) = self.start(p.tests.runs, Duration::from_secs(p.tests.pause)) {
            self.hub.stop_log();
            return Err(e);
        }
        let runner = self.clone();
        let own = path.clone();
        std::thread::spawn(move || {
            while runner.progress().is_some() {
                std::thread::sleep(Duration::from_millis(100));
            }
            // Somebody may have started another log meanwhile.
            if runner.hub.snapshot().logging.is_some_and(|l| l.path == own) {
                runner.hub.stop_log();
            }
        });
        Ok(path)
    }

    /// Run the given configurations one after another on a background thread.
    pub fn start(self: &Arc<Self>, configs: Vec<Config>, pause: Duration) -> Result<()> {
        ensure!(!configs.is_empty() && configs.len() <= 50, "choose between 1 and 50 runs");
        for c in &configs {
            c.validate()?;
        }
        let mut configs = configs;
        for c in configs.iter_mut().filter(|c| c.test == Test::Storage && c.folder.is_none()) {
            let own = &self.hub.config.data_dir;
            std::fs::create_dir_all(own).with_context(|| format!("could not create {}", own.display()))?;
            c.folder = Some(std::fs::canonicalize(own)?);
        }
        let mut active = lock(&self.active);
        if active.is_some() {
            bail!("a test is already running");
        }
        self.cancel.store(false, Relaxed);
        lock(&self.last).clear();
        let first = &configs[0];
        *active = Some(Active { progress: self.progress_for(first, 0, configs.len()), control: Arc::default() });
        drop(active);
        let runner = self.clone();
        std::thread::spawn(move || {
            let total = configs.len();
            for (i, config) in configs.iter().enumerate() {
                if i > 0 {
                    runner.cool_down(pause);
                }
                if runner.cancel.load(Relaxed) {
                    break;
                }
                let report = runner.one(config, i, total);
                if let Err(e) = runner.save(&report) {
                    eprintln!("Could not save the report: {e:#}");
                }
                let stop = report.outcome == Outcome::Cancelled;
                lock(&runner.last).push(report);
                if stop {
                    break;
                }
            }
            *lock(&runner.active) = None;
        });
        Ok(())
    }

    fn progress_for(&self, config: &Config, position: usize, total: usize) -> Progress {
        Progress {
            name: config.describe(),
            config: config.clone(),
            elapsed: 0.0,
            position: position + 1,
            total,
            errors: 0,
            scores: Vec::new(),
            cooling_down: false,
        }
    }

    fn cool_down(&self, pause: Duration) {
        if let Some(a) = lock(&self.active).as_mut() {
            a.progress.cooling_down = true;
        }
        let until = Instant::now() + pause;
        while Instant::now() < until && !self.cancel.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn one(&self, config: &Config, position: usize, total: usize) -> Report {
        let control = Arc::new(Control::new(config.load));
        *lock(&self.active) =
            Some(Active { progress: self.progress_for(config, position, total), control: control.clone() });
        let started = now_ms();
        let (mut tick, readings) = self.hub.current();
        let available = readings.iter().find(|r| r.id == "memory/available").map_or(0, |r| r.value as u64);
        // If the PC goes down now, the crash timeline can tell why.
        let own = &self.hub.config.data_dir;
        let loads = config.test != Test::Monitor;
        if loads && let Err(e) = diary::append(own, &Entry::TestStart { time: started, name: config.describe() }) {
            eprintln!("Could not note the start of the test: {e:#}");
        }
        let mut watch = Watch::new(config.clone());
        let clock = Instant::now();
        let mut stopped: Option<(Outcome, String)> = watch.observe(&readings, clock).map(|r| (Outcome::Overheated, r));

        let runs = {
            let (config, control) = (config.clone(), control.clone());
            std::thread::spawn(move || work(&config, &control, available))
        };
        while stopped.is_none() && !runs.is_finished() && clock.elapsed() < Duration::from_secs(config.seconds) {
            std::thread::sleep(Duration::from_millis(100));
            if self.cancel.load(Relaxed) {
                stopped = Some((Outcome::Cancelled, "Stopped by you.".into()));
            }
            let (now, readings) = self.hub.current();
            if now != tick {
                tick = now;
                if let Some(reason) = watch.observe(&readings, Instant::now()) {
                    stopped = Some((Outcome::Overheated, reason));
                }
            }
            let workers = worker_reports(&control);
            let errors: u64 = workers.iter().map(|w| w.errors).sum();
            if let Some(a) = lock(&self.active).as_mut() {
                a.progress.elapsed = clock.elapsed().as_secs_f64();
                a.progress.errors = errors;
                a.progress.scores = total_scores(&workers, config);
            }
            if (errors > 0 || watch.hardware().1 > 0) && config.stop_on_error {
                break;
            }
        }
        let ran_seconds = clock.elapsed().as_secs_f64();
        control.stop.store(true, Relaxed);
        let _ = runs.join();
        if loads {
            let _ = diary::append(own, &Entry::TestEnd { started });
        }

        let workers = worker_reports(&control);
        let errors: u64 = workers.iter().map(|w| w.errors).sum();
        let fatal = lock(&control.fatal).clone();
        // Give the counters one more poll to catch a late error.
        if let Some((_, last)) = Some(self.hub.current()).filter(|(now, _)| *now != tick) {
            watch.observe(&last, Instant::now());
        }
        let (hardware, faults) = watch.hardware();
        let passive = config.test == Test::Monitor || !config.command.is_empty();
        let (outcome, message) = if errors > 0 {
            (
                Outcome::Errors,
                format!(
                    "{errors} wrong result{}. The hardware is not stable under this load.",
                    if errors == 1 { "" } else { "s" }
                ),
            )
        } else if faults > 0 {
            (Outcome::Errors, format!("The hardware reported errors: {}.", hardware.join("; ")))
        } else if let Some(s) = stopped {
            s
        } else if let Some(f) = fatal {
            (Outcome::Unavailable, f)
        } else if passive {
            (Outcome::Passed, "Sensors were recorded.".into())
        } else if workers.is_empty() || workers.iter().any(|w| w.score == 0.0) {
            (Outcome::Unavailable, "The test was too short to verify anything.".into())
        } else if watch.saw_temperature {
            (Outcome::Passed, "Every result was correct.".into())
        } else {
            (
                Outcome::Passed,
                "Every result was correct. No temperature sensor was readable, so heat was not monitored.".into(),
            )
        };
        Report {
            id: format!("{started}-{position}"),
            started,
            name: config.describe(),
            config: config.clone(),
            outcome,
            message,
            ran_seconds,
            errors,
            scores: total_scores(&workers, config),
            sensors: relevant(watch.sensors(), &workers),
            workers,
            throttling: watch.throttling(),
            hardware,
            times: watch.times,
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
        if let Some(a) = lock(&self.active).as_ref() {
            a.control.stop.store(true, Relaxed);
        }
    }

    pub fn progress(&self) -> Option<Progress> {
        lock(&self.active).as_ref().map(|a| a.progress.clone())
    }

    /// Reports of the latest batch.
    pub fn latest(&self) -> Vec<Report> {
        lock(&self.last).clone()
    }

    fn save(&self, report: &Report) -> Result<()> {
        let dir = self.folder();
        std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        std::fs::write(dir.join(format!("{}.json", report.id)), serde_json::to_vec(report)?)?;
        Ok(())
    }

    /// All saved reports, newest first.
    pub fn saved(&self) -> Vec<Report> {
        let mut list: Vec<Report> = std::fs::read_dir(self.folder())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
            .collect();
        list.sort_by(|a, b| (b.started, &b.id).cmp(&(a.started, &a.id)));
        list
    }

    fn file(&self, id: &str) -> Result<PathBuf> {
        ensure!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-'), "invalid report id");
        Ok(self.folder().join(format!("{id}.json")))
    }

    /// One saved report with its timeline.
    pub fn load(&self, id: &str) -> Result<Report> {
        let bytes = std::fs::read(self.file(id)?).context("no such report")?;
        serde_json::from_slice(&bytes).context("this report is damaged")
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        std::fs::remove_file(self.file(id)?).context("no such report")
    }

    fn plans_file(&self) -> PathBuf {
        self.hub.config.data_dir.join("schedules.json")
    }

    pub fn plans(&self) -> Result<Vec<Plan>> {
        match std::fs::read(self.plans_file()) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("schedules.json is damaged"),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e).context("could not read schedules.json"),
        }
    }

    pub fn save_plans(&self, plans: &[Plan]) -> Result<()> {
        ensure!(plans.len() <= 100, "too many schedules");
        for (i, p) in plans.iter().enumerate() {
            ensure!(!p.name.trim().is_empty() && p.name.len() <= 100, "a schedule needs a name");
            ensure!(plans[..i].iter().all(|q| q.name != p.name), "there are two schedules named \"{}\"", p.name);
            ensure!(!p.runs.is_empty() && p.runs.len() <= 50, "\"{}\" needs between 1 and 50 runs", p.name);
        }
        let file = self.plans_file();
        std::fs::create_dir_all(&self.hub.config.data_dir)?;
        std::fs::write(&file, serde_json::to_vec_pretty(plans)?)
            .with_context(|| format!("could not write {}", file.display()))
    }
}

/// A saved sequence of runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub name: String,
    /// Seconds to cool down between runs.
    #[serde(default)]
    pub pause: u64,
    pub runs: Vec<Config>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GpuInfo {
    pub index: usize,
    pub name: String,
    pub driver: String,
}

pub fn gpus() -> Vec<GpuInfo> {
    #[cfg(feature = "gpu-stress")]
    return std::panic::catch_unwind(gpu::list).unwrap_or_default();
    #[cfg(not(feature = "gpu-stress"))]
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(v: f64) -> Vec<Reading> {
        vec![Reading::new("t", "CPU", "Package", Category::Cpu, Kind::Temperature, v)]
    }

    #[test]
    fn brief_spikes_pass_but_sustained_heat_stops() {
        let mut w = Watch::new(Config::default());
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        assert!(w.observe(&temp(96.0), at(0)).is_none());
        assert!(w.observe(&temp(90.0), at(2)).is_none());
        assert!(w.observe(&temp(96.0), at(4)).is_none());
        assert!(w.observe(&temp(96.0), at(7)).is_some());
        assert!(Watch::new(Config::default()).observe(&temp(100.0), t0).is_some(), "far over stops at once");
        let s = &w.sensors()[0];
        assert_eq!((s.min, s.max, s.avg), (90.0, 96.0, 94.5));
    }

    #[test]
    fn counts_new_throttle_events_only() {
        let mut w = Watch::new(Config::default());
        let c =
            |v| vec![Reading::new("cpu/throttle-core", "CPU", "Core throttle events", Category::Cpu, Kind::Count, v)];
        w.observe(&c(50.0), Instant::now());
        assert!(w.throttling().is_empty());
        w.observe(&c(53.0), Instant::now());
        assert_eq!(w.throttling(), ["CPU · Core throttle events: 3 more"]);
    }

    #[test]
    fn hardware_faults_fail_a_run_but_link_errors_do_not() {
        let mut w = Watch::new(Config::default());
        let read = |mce, pcie| {
            let r = |id: &str, v| Reading::new(id, "Hardware errors", id, Category::Board, Kind::Count, v);
            vec![r("errors/mce", mce), r("errors/pcie-corrected", pcie)]
        };
        w.observe(&read(2.0, 5.0), Instant::now());
        assert_eq!(w.hardware(), (vec![], 0));
        w.observe(&read(2.0, 9.0), Instant::now());
        assert_eq!(w.hardware().1, 0);
        assert_eq!(w.hardware().0.len(), 1);
        w.observe(&read(3.0, 9.0), Instant::now());
        assert_eq!(w.hardware().1, 1);
        assert!(w.throttling().is_empty());
    }

    #[test]
    fn long_timelines_are_thinned_and_stay_aligned() {
        let mut w = Watch::new(Config::default());
        for i in 0..5000 {
            w.observe(&temp(f64::from(i % 50)), w.began + Duration::from_secs(i as u64));
        }
        let s = &w.sensors()[0];
        assert!(w.times.len() < SAMPLES && w.times.len() >= SAMPLES / 2);
        assert_eq!(s.samples.len(), w.times.len());
        for (t, v) in w.times.iter().zip(&s.samples) {
            assert_eq!(*v, Some(t % 50.0));
        }
    }

    #[test]
    fn load_profiles_rest_as_described() {
        let share = |load, from: u64, to: u64| {
            let n = (from..to).filter(|ms| !resting(load, Duration::from_millis(*ms))).count();
            n as f64 / (to - from) as f64
        };
        assert_eq!(share(Load::Steady, 0, 5000), 1.0);
        assert!((share(Load::Switch, 0, 10_000) - 0.5).abs() < 0.01);
        assert!(share(Load::Sweep, 0, 2000) < 0.2);
        assert!(share(Load::Sweep, 28_000, 30_000) > 0.9);
    }

    #[test]
    fn programs_cannot_be_smuggled_into_a_config() {
        assert!(serde_json::from_str::<Config>(r#"{"test":"monitor","command":["sh"]}"#).is_err());
        let c: Config = serde_json::from_str(r#"{"test":"cpu-ram","gpus":[1]}"#).unwrap();
        assert!(c.uses_cpu() && c.uses_ram() && !c.uses_gpu());
    }

    #[test]
    fn only_the_tested_gpu_is_reported() {
        let control = Control::default();
        control.worker("Tesla V100 memory", "GPU GB/s");
        let mut w = Watch::new(Config::default());
        let gpu = |id: &str, device: &str| Reading::new(id, device, "Core", Category::Gpu, Kind::Temperature, 50.0);
        let readings = [gpu("a", "GPU 0: GeForce"), gpu("b", "GPU 1: Tesla V100"), temp(60.0).remove(0)];
        w.observe(&readings, Instant::now());
        let kept: Vec<_> = relevant(w.sensors(), &worker_reports(&control)).into_iter().map(|s| s.id).collect();
        assert_eq!(kept, ["b", "t"]);
        assert_eq!(relevant(w.sensors(), &[]).len(), 1);
    }

    #[test]
    fn a_short_cpu_run_passes_and_is_saved() {
        let dir = std::env::temp_dir().join(format!("system-monitor-run-{}", std::process::id()));
        let hub = Hub::new(crate::config::Config { data_dir: dir.clone(), ..Default::default() });
        let runner = Runner::new(hub);
        let config = Config { seconds: 3, threads: Some(1), ..Default::default() };
        assert!(runner.start(vec![Config { seconds: 0, ..config.clone() }], Duration::ZERO).is_err());
        runner.start(vec![config.clone()], Duration::ZERO).unwrap();
        assert!(runner.start(vec![config], Duration::ZERO).is_err(), "one at a time");
        while runner.progress().is_some() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let saved = runner.saved();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].outcome, Outcome::Passed, "{}", saved[0].message);
        assert!(saved[0].scores[0].value > 0.0);
        assert!(runner.delete("../x").is_err());
        runner.delete(&saved[0].id).unwrap();
        assert!(runner.saved().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
