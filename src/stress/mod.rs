//! Stability tests and benchmarks. Every test checks its own results, so a
//! run yields both a verdict (did the hardware compute correctly?) and a score.

pub mod cpu;
#[cfg(feature = "gpu-stress")]
pub mod gpu;
pub mod memory;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::hub::Hub;
use crate::model::{Category, Kind, Reading};
use crate::util::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Test {
    /// Matrix arithmetic on every core
    Cpu,
    /// Write and verify patterns in RAM
    Memory,
    /// Shader arithmetic on the GPU
    Gpu,
    /// Write and verify patterns in GPU memory
    Vram,
    /// CPU and GPU together, for the power supply and cooling
    Power,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub test: Test,
    pub seconds: u64,
    /// CPU and memory threads; all of them when absent.
    pub threads: Option<usize>,
    pub simd: Simd,
    /// RAM or VRAM to test, in MiB; a safe default when absent.
    pub memory_mb: Option<u64>,
    /// Index into the GPU list.
    pub gpu: usize,
    pub cpu_limit: f64,
    pub gpu_limit: f64,
    pub stop_on_error: bool,
    pub label: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            test: Test::Cpu,
            seconds: 60,
            threads: None,
            simd: Simd::Auto,
            memory_mb: None,
            gpu: 0,
            cpu_limit: 95.0,
            gpu_limit: 88.0,
            stop_on_error: true,
            label: None,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        ensure!((3..=86_400).contains(&self.seconds), "a test runs for 3 seconds to 24 hours");
        ensure!(self.threads.is_none_or(|t| (1..=1024).contains(&t)), "threads must be between 1 and 1024");
        ensure!(self.memory_mb.is_none_or(|m| m >= 16), "test at least 16 MiB of memory");
        for limit in [self.cpu_limit, self.gpu_limit] {
            ensure!((40.0..=110.0).contains(&limit), "temperature limits must be between 40 and 110 °C");
        }
        ensure!(self.label.as_ref().is_none_or(|l| l.len() <= 100), "the label is too long");
        if self.uses_cpu() {
            cpu::Kernel::pick(self.simd)?;
        }
        ensure!(cfg!(feature = "gpu-stress") || !self.uses_gpu(), "this build has no GPU tests");
        Ok(())
    }

    fn uses_cpu(&self) -> bool {
        matches!(self.test, Test::Cpu | Test::Power)
    }

    fn uses_gpu(&self) -> bool {
        matches!(self.test, Test::Gpu | Test::Vram | Test::Power)
    }

    /// What sets this run apart, for tables.
    pub fn describe(&self) -> String {
        if let Some(l) = self.label.as_ref().filter(|l| !l.trim().is_empty()) {
            return l.clone();
        }
        let mut parts = vec![
            match self.test {
                Test::Cpu => "CPU",
                Test::Memory => "Memory",
                Test::Gpu => "GPU",
                Test::Vram => "GPU memory",
                Test::Power => "CPU + GPU",
            }
            .to_string(),
        ];
        if !matches!(self.test, Test::Gpu | Test::Vram) {
            parts.push(
                self.threads.map_or("all threads".into(), |t| format!("{t} thread{}", if t == 1 { "" } else { "s" })),
            );
        }
        if self.uses_cpu() {
            parts.push(cpu::Kernel::pick(self.simd).map_or("?", |k| k.name()).into());
        }
        if let Some(m) = self.memory_mb.filter(|_| matches!(self.test, Test::Memory | Test::Vram)) {
            parts.push(format!("{m} MiB"));
        }
        if self.uses_gpu() {
            parts.push(format!("GPU {}", self.gpu));
        }
        parts.join(", ")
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
}

impl Worker {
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
#[derive(Default)]
pub struct Control {
    stop: AtomicBool,
    workers: Mutex<Vec<Arc<Worker>>>,
    /// A test that could not run at all.
    fatal: Mutex<Option<String>>,
}

impl Control {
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
            score: w.work.load(Relaxed) as f64 / w.nanos.load(Relaxed).max(1) as f64,
            unit: w.unit.into(),
            errors: w.errors.load(Relaxed),
            first_error: lock(&w.first_error).clone(),
        })
        .collect()
}

fn total_scores(workers: &[WorkerReport]) -> Vec<Score> {
    let mut out: Vec<Score> = Vec::new();
    for w in workers {
        match out.iter_mut().find(|s| s.unit == w.unit) {
            Some(s) => s.value += w.score,
            None => out.push(Score { value: w.score, unit: w.unit.clone() }),
        }
    }
    out
}

/// Follows the sensors during a run: statistics, throttling, temperature limits.
struct Watch {
    config: Config,
    stats: BTreeMap<String, (SensorSummary, f64, u64)>,
    counters: BTreeMap<String, (String, f64, f64)>,
    hot_since: Option<Instant>,
    saw_temperature: bool,
}

/// A limit must be exceeded this long before the run stops...
const HOT_FOR: Duration = Duration::from_secs(3);
/// ...unless it is exceeded by this much.
const HOT_MARGIN: f64 = 5.0;

impl Watch {
    fn new(config: Config) -> Self {
        Self { config, stats: BTreeMap::new(), counters: BTreeMap::new(), hot_since: None, saw_temperature: false }
    }

    /// Returns a reason to stop.
    fn observe(&mut self, readings: &[Reading], now: Instant) -> Option<String> {
        let mut hottest: Option<(f64, String)> = None;
        for r in readings {
            let label = format!("{} · {}", r.device, r.name);
            if r.id.contains("throttle") {
                let c = self.counters.entry(r.id.clone()).or_insert((label, r.value, r.value));
                c.2 = c.2.max(r.value);
                continue;
            }
            if !matches!(r.category, Category::Cpu | Category::Gpu) {
                continue;
            }
            if r.kind == Kind::Temperature {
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
                };
                (s, 0.0, 0)
            });
            (s.min, s.max) = (s.min.min(r.value), s.max.max(r.value));
            *sum += r.value;
            *n += 1;
        }
        let Some((over, reason)) = hottest else {
            self.hot_since = None;
            return None;
        };
        let since = *self.hot_since.get_or_insert(now);
        (over >= HOT_MARGIN || now - since >= HOT_FOR).then_some(reason)
    }

    fn sensors(&self) -> Vec<SensorSummary> {
        self.stats.values().map(|(s, sum, n)| SensorSummary { avg: sum / (*n).max(1) as f64, ..s.clone() }).collect()
    }

    fn throttling(&self) -> Vec<String> {
        // CPU counters grow; GPU flags go from 0 to 1.
        let grew = self.counters.values().filter(|(_, first, max)| max > first || (*max == 1.0 && *first == 1.0));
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
        if config.uses_cpu() {
            scope.spawn(move || guard(Box::new(|| cpu::run(config, control))));
        }
        if config.test == Test::Memory {
            scope.spawn(move || guard(Box::new(|| memory::run(config, control, available))));
        }
        #[cfg(feature = "gpu-stress")]
        if config.uses_gpu() {
            scope.spawn(move || guard(Box::new(|| gpu::run(config, control))));
        }
    });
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

    /// Run the given configurations one after another on a background thread.
    pub fn start(self: &Arc<Self>, configs: Vec<Config>, pause: Duration) -> Result<()> {
        ensure!(!configs.is_empty() && configs.len() <= 50, "choose between 1 and 50 runs");
        for c in &configs {
            c.validate()?;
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
        let control = Arc::new(Control::default());
        *lock(&self.active) =
            Some(Active { progress: self.progress_for(config, position, total), control: control.clone() });
        let started = now_ms();
        let (mut tick, readings) = self.hub.current();
        let available = readings.iter().find(|r| r.id == "memory/available").map_or(0, |r| r.value as u64);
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
                a.progress.scores = total_scores(&workers);
            }
            if errors > 0 && config.stop_on_error {
                break;
            }
        }
        let ran_seconds = clock.elapsed().as_secs_f64();
        control.stop.store(true, Relaxed);
        let _ = runs.join();

        let workers = worker_reports(&control);
        let errors: u64 = workers.iter().map(|w| w.errors).sum();
        let fatal = lock(&control.fatal).clone();
        let (outcome, message) = if errors > 0 {
            (
                Outcome::Errors,
                format!(
                    "{errors} wrong result{}. The hardware is not stable under this load.",
                    if errors == 1 { "" } else { "s" }
                ),
            )
        } else if let Some(s) = stopped {
            s
        } else if let Some(f) = fatal {
            (Outcome::Unavailable, f)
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
            scores: total_scores(&workers),
            sensors: relevant(watch.sensors(), &workers),
            workers,
            throttling: watch.throttling(),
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
        std::fs::write(dir.join(format!("{}.json", report.id)), serde_json::to_vec_pretty(report)?)?;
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

    pub fn delete(&self, id: &str) -> Result<()> {
        ensure!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || b == b'-'), "invalid report id");
        std::fs::remove_file(self.folder().join(format!("{id}.json"))).context("no such report")
    }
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
