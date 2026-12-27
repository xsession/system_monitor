//! Owns the providers, polls them on one thread, and keeps statistics and history.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::alerts::{self, Engine, Event, Rule};
use crate::config::Config;
use crate::logger::CsvLog;
use crate::model::{Category, Kind, Reading};
use crate::providers::{self, Poll, ProcessInfo, Provider};
use crate::tuning::Tuning;
use crate::util::now_ms;

struct Entry {
    last: Reading,
    present: bool,
    min: f64,
    max: f64,
    sum: f64,
    count: u64,
    history: VecDeque<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SensorView {
    pub id: String,
    pub device: String,
    pub name: String,
    pub category: Category,
    pub kind: Kind,
    pub unit: &'static str,
    /// None when the sensor stopped reporting.
    pub value: Option<f64>,
    pub min: f64,
    pub max: f64,
    pub avg: f64,
    pub limit: Option<f64>,
    /// Hidden by the user; still recorded.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogStatus {
    pub path: PathBuf,
    pub rows: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub time: u64,
    pub ticks: u64,
    pub interval_ms: u64,
    pub sensors: Vec<SensorView>,
    pub processes: Vec<ProcessInfo>,
    /// Sensors that exist but cannot be read, and why.
    pub notes: Vec<String>,
    pub alerts: Vec<Event>,
    pub logging: Option<LogStatus>,
    pub log_error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct History {
    pub times: Vec<u64>,
    pub series: HashMap<String, Vec<Option<f32>>>,
}

#[derive(Default)]
struct State {
    time: u64,
    ticks: u64,
    entries: HashMap<String, Entry>,
    order: Vec<String>,
    times: VecDeque<u64>,
    processes: Vec<ProcessInfo>,
    notes: Vec<String>,
    log: Option<CsvLog>,
    log_error: Option<String>,
}

pub struct Hub {
    pub config: Config,
    state: Mutex<State>,
    alerts: Mutex<Engine>,
    tuning: Mutex<Tuning>,
    stop: AtomicBool,
}

/// A panic in one thread must not take the monitor down with it.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Hub {
    pub fn new(config: Config) -> Arc<Self> {
        let rules = match std::fs::read_to_string(config.data_dir.join("alerts.json")) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("Ignoring invalid alerts.json: {e}");
                alerts::default_rules()
            }),
            Err(_) => alerts::default_rules(),
        };
        let tuning = match std::fs::read_to_string(config.data_dir.join("sensors.json")) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("Ignoring invalid sensors.json: {e}");
                Tuning::default()
            }),
            Err(_) => Tuning::default(),
        };
        Arc::new(Self {
            config,
            state: Mutex::default(),
            alerts: Mutex::new(Engine::new(rules)),
            tuning: Mutex::new(tuning),
            stop: AtomicBool::new(false),
        })
    }

    /// Start polling. Returns once the first readings are in.
    pub fn start(self: &Arc<Self>) {
        let hub = self.clone();
        let (ready, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut providers = providers::all(&hub.config);
            let interval = Duration::from_millis(hub.config.interval_ms);
            while !hub.stop.load(Ordering::Relaxed) {
                let started = Instant::now();
                hub.poll(&mut providers);
                let _ = ready.send(());
                std::thread::sleep(interval.saturating_sub(started.elapsed()).max(Duration::from_millis(50)));
            }
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn poll(&self, providers: &mut [Box<dyn Provider>]) {
        let mut poll = Poll::default();
        for p in providers.iter_mut() {
            p.poll(&mut poll);
        }
        self.ingest(now_ms(), poll);
    }

    pub(crate) fn ingest(&self, now: u64, mut poll: Poll) {
        lock(&self.tuning).apply(&mut poll.readings);
        poll.readings.retain(|r| r.value.is_finite());
        for event in lock(&self.alerts).evaluate(now, &poll.readings) {
            self.notify(&event);
        }
        let capacity = self.config.history;
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        state.time = now;
        state.ticks += 1;
        let past = state.times.len();
        state.times.push_back(now);
        for e in state.entries.values_mut() {
            e.present = false;
        }
        for r in &poll.readings {
            let entry = state.entries.entry(r.id.clone()).or_insert_with(|| {
                state.order.push(r.id.clone());
                Entry {
                    last: r.clone(),
                    present: false,
                    min: r.value,
                    max: r.value,
                    sum: 0.0,
                    count: 0,
                    history: std::iter::repeat_n(f32::NAN, past).collect(),
                }
            });
            if entry.present {
                continue; // Two providers used one id; the first wins.
            }
            entry.present = true;
            entry.min = entry.min.min(r.value);
            entry.max = entry.max.max(r.value);
            entry.sum += r.value;
            entry.count += 1;
            entry.history.push_back(r.value as f32);
            entry.last = r.clone();
        }
        for e in state.entries.values_mut() {
            if !e.present {
                e.history.push_back(f32::NAN);
            }
            while e.history.len() > capacity {
                e.history.pop_front();
            }
        }
        while state.times.len() > capacity {
            state.times.pop_front();
        }
        state.notes = poll.notes;
        if let Some(p) = poll.processes {
            state.processes = p;
        }
        if let Some(log) = &mut state.log
            && let Err(e) = log.append(now, &poll.readings)
        {
            state.log_error = Some(format!("Logging stopped: {e:#}"));
            state.log = None;
        }
    }

    fn notify(&self, event: &Event) {
        let Some(command) = &self.config.alert_command else { return };
        let spawned = std::process::Command::new(command)
            .env("SYSTEM_MONITOR_STATE", if event.raised { "raised" } else { "cleared" })
            .env("SYSTEM_MONITOR_RULE", &event.rule)
            .env("SYSTEM_MONITOR_SENSOR", &event.label)
            .env("SYSTEM_MONITOR_VALUE", event.value.to_string())
            .env("SYSTEM_MONITOR_THRESHOLD", event.threshold.to_string())
            .spawn();
        match spawned {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(e) => eprintln!("Could not start alert_command: {e}"),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let alerts = lock(&self.alerts).active();
        let tuning = lock(&self.tuning).clone();
        let state = lock(&self.state);
        let sensors = state
            .order
            .iter()
            .filter_map(|id| state.entries.get(id))
            .map(|e| SensorView {
                id: e.last.id.clone(),
                device: e.last.device.clone(),
                name: e.last.name.clone(),
                category: e.last.category,
                kind: e.last.kind,
                unit: e.last.kind.unit(),
                value: e.present.then_some(e.last.value),
                min: e.min,
                max: e.max,
                avg: e.sum / e.count.max(1) as f64,
                limit: e.last.limit,
                hidden: tuning.hidden(&e.last.id),
            })
            .collect();
        Snapshot {
            time: state.time,
            ticks: state.ticks,
            interval_ms: self.config.interval_ms,
            sensors,
            processes: state.processes.clone(),
            notes: state.notes.clone(),
            alerts,
            logging: state.log.as_ref().map(|l| LogStatus { path: l.path().into(), rows: l.rows }),
            log_error: state.log_error.clone(),
        }
    }

    /// Only the sensors reporting right now, plus the poll they belong to.
    pub fn current(&self) -> (u64, Vec<Reading>) {
        let state = lock(&self.state);
        let entries = state.order.iter().filter_map(|id| state.entries.get(id));
        (state.ticks, entries.filter(|e| e.present).map(|e| e.last.clone()).collect())
    }

    pub fn history(&self, ids: &[String], seconds: u64) -> History {
        let state = lock(&self.state);
        let from = state.time.saturating_sub(seconds * 1000);
        let skip = state.times.partition_point(|t| *t < from);
        let series = ids
            .iter()
            .filter_map(|id| {
                let e = state.entries.get(id)?;
                Some((id.clone(), e.history.iter().skip(skip).map(|v| v.is_finite().then_some(*v)).collect()))
            })
            .collect();
        History { times: state.times.iter().skip(skip).copied().collect(), series }
    }

    pub fn reset_stats(&self) {
        for e in lock(&self.state).entries.values_mut() {
            (e.min, e.max, e.sum, e.count) = (e.last.value, e.last.value, e.last.value, 1);
        }
    }

    pub fn start_log(&self, path: Option<&Path>) -> Result<PathBuf> {
        let (_, readings) = self.current();
        let mut state = lock(&self.state);
        if state.log.is_some() {
            bail!("logging is already running");
        }
        let path = match path {
            Some(p) => p.to_path_buf(),
            None => {
                let name = format!("sensors-{}.csv", chrono::Local::now().format("%Y%m%d-%H%M%S"));
                self.config.data_dir.join("logs").join(name)
            }
        };
        state.log = Some(CsvLog::create(&path, &readings)?);
        state.log_error = None;
        Ok(path)
    }

    pub fn stop_log(&self) -> Option<LogStatus> {
        lock(&self.state).log.take().map(|l| LogStatus { path: l.path().into(), rows: l.rows })
    }

    pub fn tuning(&self) -> Tuning {
        lock(&self.tuning).clone()
    }

    pub fn set_tuning(&self, new: Tuning) -> Result<()> {
        new.validate()?;
        let dir = &self.config.data_dir;
        std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        std::fs::write(dir.join("sensors.json"), serde_json::to_vec_pretty(&new)?).context("could not save sensors")?;
        let old = std::mem::replace(&mut *lock(&self.tuning), new.clone());
        // Corrected and calculated values are not comparable with the old ones.
        let changed = |id: &str| {
            let values = |t: &Tuning| t.adjust.get(id).map_or((None, None), |a| (a.scale, a.offset));
            id.starts_with("custom/") || values(&old) != values(&new)
        };
        let mut state = lock(&self.state);
        let State { entries, order, .. } = &mut *state;
        entries.retain(|id, _| !changed(id));
        order.retain(|id| entries.contains_key(id));
        Ok(())
    }

    pub fn alert_rules(&self) -> (Vec<Rule>, Vec<Event>) {
        let a = lock(&self.alerts);
        (a.rules().to_vec(), a.events())
    }

    pub fn set_alert_rules(&self, rules: Vec<Rule>) -> Result<()> {
        alerts::validate(&rules)?;
        let dir = &self.config.data_dir;
        std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        std::fs::write(dir.join("alerts.json"), serde_json::to_vec_pretty(&rules)?).context("could not save alerts")?;
        lock(&self.alerts).set_rules(rules);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(values: &[(&str, f64)]) -> Poll {
        let mut p = Poll::default();
        for (id, v) in values {
            p.readings.push(Reading::new(*id, "D", *id, Category::Board, Kind::Voltage, *v));
        }
        p
    }

    #[test]
    fn history_stays_aligned_as_sensors_come_and_go() {
        let hub = Hub::new(Config { history: 3, ..Config::default() });
        hub.ingest(1000, poll(&[("a", 1.0)]));
        hub.ingest(2000, poll(&[("a", 3.0), ("b", 5.0)]));
        hub.ingest(3000, poll(&[("b", 7.0), ("c", f64::NAN)]));
        let ids = ["a".to_string(), "b".to_string()];
        let h = hub.history(&ids, 60);
        assert_eq!(h.times, [1000, 2000, 3000]);
        assert_eq!(h.series["a"], [Some(1.0), Some(3.0), None]);
        assert_eq!(h.series["b"], [None, Some(5.0), Some(7.0)]);

        let s = hub.snapshot();
        assert_eq!(s.sensors.len(), 2, "NaN readings are dropped");
        assert_eq!(s.sensors[0].value, None);
        assert_eq!((s.sensors[0].min, s.sensors[0].max, s.sensors[0].avg), (1.0, 3.0, 2.0));

        hub.ingest(4000, poll(&[("a", 9.0)]));
        let h = hub.history(&ids, 60);
        assert_eq!(h.times.len(), 3);
        assert_eq!(h.series["a"], [Some(3.0), None, Some(9.0)]);
        assert_eq!(hub.history(&ids, 1).times, [3000, 4000]);

        hub.reset_stats();
        assert_eq!(hub.snapshot().sensors[0].min, 9.0);
    }
}
