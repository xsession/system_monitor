//! Owns the providers, polls them on one thread, and keeps statistics and history.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::alerts::{self, Engine, Event, Rule};
use crate::archive::{self, Archive, Programs, Recorder, Span};
use crate::config::Config;
use crate::diary::{self, SleepWatch};
use crate::disks::Disks;
use crate::logger::CsvLog;
use crate::memory::{self, Card, Course, Held, Model};
use crate::model::{Category, Kind, Reading};
use crate::network::Watcher;
use crate::notify::Notifier;
use crate::project::Project;
use crate::providers::programs::{Group, group};
use crate::providers::{self, Poll, ProcessInfo, Provider};
use crate::tuning::Tuning;
use crate::usage::{self, Measure, Recent, Row};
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
    /// The same, added up by program or container.
    pub groups: Vec<Group>,
    /// Sensors that exist but cannot be read, and why.
    pub notes: Vec<String>,
    pub alerts: Vec<Event>,
    pub logging: Option<LogStatus>,
    pub log_error: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct History {
    pub times: Vec<u64>,
    pub series: HashMap<String, Vec<Option<f32>>>,
    /// Extremes behind each value, when it stands for a longer time.
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub low: HashMap<String, Vec<Option<f32>>>,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub high: HashMap<String, Vec<Option<f32>>>,
}

/// How long a history request is still answered second by second.
const LIVE_SECONDS: u64 = 3600;

#[derive(Default)]
struct State {
    time: u64,
    ticks: u64,
    entries: HashMap<String, Entry>,
    order: Vec<String>,
    times: VecDeque<u64>,
    processes: Vec<ProcessInfo>,
    groups: Vec<Group>,
    /// All processes, for the map of the memory.
    everyone: Vec<ProcessInfo>,
    cards: Vec<Card>,
    /// Since when each process holds its memory, there and on every card.
    held: HashMap<(u32, u64), HashMap<String, Course>>,
    /// The first look at the processes.
    began: u64,
    recent: Recent,
    /// Every running program by process id.
    names: HashMap<u32, String>,
    notes: Vec<String>,
    log: Option<CsvLog>,
    log_error: Option<String>,
}

/// The key of the main memory among those of the cards.
const RAM: &str = "";

impl State {
    fn watch_memory(&mut self, now: u64, processes: &[ProcessInfo], cards: Vec<Card>) {
        self.cards = cards;
        // Where the system names no card, all of it is on the one there is.
        if self.cards.is_empty()
            && let Some(e) =
                self.order.iter().filter_map(|id| self.entries.get(id)).find(|e| e.last.id.ends_with("/vram-used"))
        {
            let programs = processes.iter().filter_map(|p| Some((p.pid, p.gpu_memory?))).collect();
            let (used, total) = (e.last.value as u64, e.last.limit.unwrap_or(0.0) as u64);
            self.cards.push(Card { key: "gpu".into(), name: e.last.device.clone(), total, used, programs });
        }
        let known: HashSet<(u32, u64)> = processes.iter().map(|p| (p.pid, p.started)).collect();
        self.held.retain(|k, _| known.contains(k));
        let started: HashMap<u32, u64> = processes.iter().map(|p| (p.pid, p.started)).collect();
        let mut note = |pid: u32, place: &str, bytes: u64| {
            let Some(s) = started.get(&pid) else { return };
            let places = self.held.entry((pid, *s)).or_default();
            match places.get_mut(place) {
                Some(c) => c.add(now, bytes),
                None => places.entry(place.into()).or_default().add(now, bytes),
            }
        };
        for p in processes {
            note(p.pid, RAM, p.held());
        }
        for c in &self.cards {
            for (pid, bytes) in &c.programs {
                note(*pid, &c.key, *bytes);
            }
        }
    }

    fn held(&self, p: &ProcessInfo, place: &str, bytes: u64) -> Held {
        let course = self.held.get(&(p.pid, p.started)).and_then(|h| h.get(place));
        let since = course.and_then(|c| c.since(bytes)).unwrap_or(self.time);
        // Seen at the first look, it may be as old as the process.
        Held { bytes, since, sure: since > self.began }
    }
}

const OPEN: &str = "project.yaml";
const BEFORE: &str = "before-project.json";

/// The settings that a project replaces.
#[derive(Serialize, Deserialize)]
struct Before {
    alerts: Vec<Rule>,
    sensors: Tuning,
}

pub struct Hub {
    pub config: Config,
    pub disks: Arc<Disks>,
    pub control: crate::control::Controller,
    state: Mutex<State>,
    alerts: Mutex<Engine>,
    tuning: Mutex<Tuning>,
    recorder: Mutex<Option<Recorder>>,
    archive: Archive,
    archive_error: Mutex<Option<String>>,
    models: Mutex<Option<(Instant, Vec<Model>)>>,
    notifier: Notifier,
    /// What is wrong with a service that runs beside the polling.
    problems: Mutex<BTreeMap<&'static str, String>>,
    sleep: Mutex<SleepWatch>,
    watcher: Mutex<Option<Arc<Watcher>>>,
    stop: AtomicBool,
    /// Milliseconds between two polls, by the settings or by the project.
    pace: Arc<AtomicU64>,
    project: Mutex<Option<Project>>,
}

/// A panic in one thread must not take the monitor down with it.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Hub {
    pub fn new(config: Config) -> Arc<Self> {
        let mut rules = match std::fs::read_to_string(config.data_dir.join("alerts.json")) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("Ignoring invalid alerts.json: {e}");
                alerts::default_rules()
            }),
            Err(_) => alerts::default_rules(),
        };
        alerts::renew(&mut rules);
        let tuning = match std::fs::read_to_string(config.data_dir.join("sensors.json")) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("Ignoring invalid sensors.json: {e}");
                Tuning::default()
            }),
            Err(_) => Tuning::default(),
        };
        // A project stays open until it is closed.
        let project = std::fs::read_to_string(config.data_dir.join(OPEN))
            .ok()
            .and_then(|t| Project::read(&t).map_err(|e| eprintln!("Ignoring the open project: {e:#}")).ok());
        let pace = Arc::new(AtomicU64::new(project.as_ref().map_or(config.interval_ms, |p| p.interval_ms)));
        Arc::new(Self {
            pace,
            project: Mutex::new(project),
            disks: Arc::new(Disks::new(&config.data_dir, config.history_days > 0)),
            control: crate::control::Controller::new(&config.data_dir),
            recorder: Mutex::default(),
            archive: Archive::new(&config.data_dir),
            archive_error: Mutex::default(),
            models: Mutex::default(),
            notifier: Notifier::new(&config.notify),
            problems: Mutex::default(),
            sleep: Mutex::default(),
            watcher: Mutex::default(),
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
            let mut providers = providers::all(&hub.config, &hub.pace);
            while !hub.stop.load(Ordering::Relaxed) {
                let started = Instant::now();
                hub.poll(&mut providers);
                let _ = ready.send(());
                hub.rest(started);
            }
        });
        let _ = wait.recv_timeout(Duration::from_secs(20));
    }

    /// Wait for the next poll. A new interval counts at once.
    fn rest(&self, started: Instant) {
        let least = started.elapsed() + Duration::from_millis(50);
        while !self.stop.load(Ordering::Relaxed) {
            let left = Duration::from_millis(self.interval_ms()).max(least).saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(250)));
        }
    }

    pub fn interval_ms(&self) -> u64 {
        self.pace.load(Ordering::Relaxed)
    }

    pub fn project(&self) -> Option<Project> {
        lock(&self.project).clone()
    }

    /// Measure as the project says. With `keep`, also after a restart, until it is closed.
    pub fn open_project(&self, p: Project, keep: bool) -> Result<()> {
        p.validate()?;
        ensure!(lock(&self.state).log.is_none(), "stop logging first, since a log cannot change on its way");
        let dir = &self.config.data_dir;
        if keep {
            std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
            let before = dir.join(BEFORE);
            // Opening another one keeps what was before the first.
            if !before.exists() {
                let old = Before { alerts: self.alert_rules().0, sensors: self.tuning() };
                std::fs::write(&before, serde_json::to_vec(&old)?).context("could not keep the old settings")?;
            }
            std::fs::write(dir.join(OPEN), p.write()?).context("could not save the project")?;
            self.set_alert_rules(p.alerts.clone())?;
            self.set_tuning(p.sensors.clone())?;
        } else {
            lock(&self.alerts).set_rules(p.alerts.clone());
            *lock(&self.tuning) = p.sensors.clone();
        }
        self.pace.store(p.interval_ms, Ordering::Relaxed);
        *lock(&self.project) = Some(p);
        Ok(())
    }

    /// Back to the settings from before.
    pub fn close_project(&self) -> Result<()> {
        ensure!(lock(&self.state).log.is_none(), "stop logging first");
        let dir = &self.config.data_dir;
        let before = dir.join(BEFORE);
        if before.exists() {
            let old: Before =
                serde_json::from_slice(&std::fs::read(&before)?).context("the old settings cannot be read")?;
            self.set_alert_rules(old.alerts)?;
            self.set_tuning(old.sensors)?;
        }
        for f in [dir.join(OPEN), before] {
            if f.exists() {
                std::fs::remove_file(f)?;
            }
        }
        self.pace.store(self.config.interval_ms, Ordering::Relaxed);
        *lock(&self.project) = None;
        Ok(())
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(r) = lock(&self.recorder).as_mut() {
            r.flush();
        }
    }

    /// Keep readings and alerts on disk from now on. For the program that runs
    /// all the time, not for one-off commands.
    pub fn keep_history(&self) {
        if self.config.history_days == 0 {
            return;
        }
        match Recorder::open(&self.config.data_dir, self.config.history_days) {
            Ok(r) => *lock(&self.recorder) = Some(r),
            Err(e) => {
                *lock(&self.archive_error) = Some(format!("The history is not being kept: {e:#}"));
                return;
            }
        }
        let path = self.config.data_dir.join("events.jsonl");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() > 2000 {
            // Growing counts stay, so that nothing is reported twice.
            let (old, new) = lines.split_at(lines.len() - 1000);
            let kept: Vec<&str> = old.iter().filter(|l| l.contains("\"op\":\"rises\"")).chain(new).copied().collect();
            let _ = std::fs::write(&path, kept.join("\n") + "\n");
        }
        lock(&self.alerts).restore(lines.iter().filter_map(|l| serde_json::from_str(l).ok()));
        self.disks.keep_watching();
        let dir = self.config.data_dir.clone();
        std::thread::spawn(move || {
            diary::trim(&dir);
            if let Err(e) = diary::note_drivers(&dir, &crate::drivers::scan().devices, now_ms()) {
                eprintln!("Could not note the driver versions: {e:#}");
            }
        });
    }

    /// Watch connections and look for signs of trouble from now on.
    pub fn watch_network(self: &Arc<Self>) {
        // Android hides connections from apps.
        if self.config.watch_network && !cfg!(target_os = "android") {
            *lock(&self.watcher) = Some(Watcher::start(self));
        }
    }

    pub fn watcher(&self) -> Option<Arc<Watcher>> {
        lock(&self.watcher).clone()
    }

    /// Everything that takes memory, on the PC and on its cards.
    pub fn memory(&self) -> memory::View {
        /// Programs with less are only counted.
        const LEAST: u64 = 8 << 20;
        let state = lock(&self.state);
        let reading = |id: &str| state.entries.get(id).map_or(0, |e| e.last.value as u64);
        let total = reading("memory/total");
        let mut view = memory::View { time: state.time, began: state.began, total, ..Default::default() };
        let mut programs = 0;
        for p in &state.everyone {
            programs += p.held();
            let on = |c: &Card| {
                let bytes = c.programs.iter().find(|(pid, _)| *pid == p.pid)?.1;
                Some(memory::OnCard { card: c.key.clone(), held: state.held(p, &c.key, bytes) })
            };
            let cards: Vec<_> = state.cards.iter().filter_map(on).collect();
            if p.held() < LEAST && cards.is_empty() && p.swap.unwrap_or(0) < LEAST {
                view.small.count += 1;
                view.small.bytes += p.held();
                continue;
            }
            view.holders.push(memory::Holder {
                pid: p.pid,
                started: p.started,
                name: p.label(),
                group: p.group().into(),
                container: p.container.is_some(),
                own: p.own,
                ram: state.held(p, RAM, p.held()),
                swap: p.swap,
                cards,
            });
        }
        view.holders.sort_by_key(|h| std::cmp::Reverse(h.ram.bytes));
        let one =
            |c: &Card| memory::CardView { key: c.key.clone(), name: c.name.clone(), total: c.total, used: c.used };
        view.cards = state.cards.iter().map(one).collect();
        let account = crate::util::read("/proc/meminfo");
        view.parts = memory::parts(total, reading("memory/available"), programs, account.as_deref());
        view
    }

    /// What local model servers could unload. Asks them, but not on every look.
    pub fn models(&self, fresh: bool) -> Vec<Model> {
        let mut kept = lock(&self.models);
        if let Some((_, list)) = kept.as_ref().filter(|k| !fresh && k.0.elapsed() < Duration::from_secs(10)) {
            return list.clone();
        }
        let processes = lock(&self.state).everyone.clone();
        let view = self.watcher().map(|w| w.view()).unwrap_or_default();
        let ports: Vec<_> = view.listening.into_iter().filter(|l| !l.udp).map(|l| (l.program, l.port)).collect();
        let list = memory::models(&processes, &ports);
        *kept = Some((Instant::now(), list.clone()));
        list
    }

    /// Unload one of the models that are really there.
    pub fn unload(&self, url: &str, name: Option<&str>) -> Result<()> {
        let list = self.models(true);
        let found = list.iter().find(|m| m.url == url && m.name.as_deref() == name);
        memory::unload(found.context("that model is not loaded any more")?)?;
        *lock(&self.models) = None;
        Ok(())
    }

    /// Which programs used most of something during the last `seconds`.
    pub fn usage(&self, measure: Measure, seconds: u64) -> usage::Course {
        const POINTS: usize = 300;
        const MOST: usize = 8;
        let now = now_ms();
        let from = now.saturating_sub(seconds.saturating_mul(1000));
        let live = lock(&self.state).recent.first().unwrap_or(now);
        // Longer than the last hour, or from before this program was started.
        let rest = if seconds > LIVE_SECONDS { now } else { live };
        let old = if rest.saturating_sub(from) > 2 * archive::MINUTE {
            self.archive.programs_between(from, rest, now)
        } else {
            Vec::new()
        };
        let mut rows: Vec<Row> = old.into_iter().map(|p| Row::recorded(p.time, p.step, p.programs)).collect();
        if let Some(r) = lock(&self.recorder).as_ref().map(Recorder::current).filter(|_| seconds > LIVE_SECONDS) {
            rows.push(Row::recorded(r.time, r.step, r.programs));
        }
        let state = lock(&self.state);
        let own = state.recent.since(from).filter(|_| seconds <= LIVE_SECONDS || rows.is_empty());
        usage::course(rows.iter().chain(own), measure, seconds, POINTS, MOST)
    }

    pub fn program_names(&self) -> HashMap<u32, String> {
        lock(&self.state).names.clone()
    }

    /// Show or clear a problem on the Overview page.
    pub fn set_problem(&self, of: &'static str, problem: Option<String>) {
        let mut list = lock(&self.problems);
        match problem {
            Some(p) => list.insert(of, p),
            None => list.remove(of),
        };
    }

    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    pub fn notifier(&self) -> &Notifier {
        &self.notifier
    }

    /// Which programs were busy at that time.
    pub fn programs(&self, time: u64) -> Option<Programs> {
        if let Some(now) = lock(&self.recorder).as_ref().map(Recorder::current)
            && (now.time..now.time + now.step).contains(&time)
        {
            return Some(now);
        }
        self.archive.programs(time)
    }

    fn poll(&self, providers: &mut [Box<dyn Provider>]) {
        let mut poll = Poll::default();
        for p in providers.iter_mut() {
            p.poll(&mut poll);
        }
        let now = now_ms();
        if lock(&self.recorder).is_some() {
            let charge = poll.readings.iter().find(|r| r.id == "battery/0/charge").map(|r| r.value);
            if let Some(slept) = lock(&self.sleep).poll(now, diary::asleep(), charge)
                && let Err(e) = diary::append(&self.config.data_dir, &slept)
            {
                eprintln!("Could not note that the PC slept: {e:#}");
            }
        }
        if let Some(w) = self.watcher() {
            poll.readings.extend(w.readings());
        }
        self.ingest(now, poll);
    }

    pub(crate) fn ingest(&self, now: u64, mut poll: Poll) {
        lock(&self.tuning).apply(&mut poll.readings);
        poll.readings.retain(|r| r.value.is_finite());
        let fired = lock(&self.alerts).evaluate(now, &poll.readings);
        if !fired.is_empty() {
            let busiest = busiest(poll.processes.as_deref().unwrap_or(&lock(&self.state).processes));
            for mut event in fired {
                if event.raised && self.config.record_programs && !event.sensor.starts_with("remote/") {
                    event.busiest = busiest.clone();
                    lock(&self.alerts).explain(&event);
                }
                self.notify(&event);
            }
        }
        self.record(now, &poll);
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
            if state.began == 0 {
                state.began = now;
            } else {
                // The first look cannot tell how busy the processes are.
                state.recent.add(now, &p);
            }
            state.watch_memory(now, &p, poll.cards);
            state.names = p.iter().map(|p| (p.pid, p.label())).collect();
            state.groups = top_groups(group(&p));
            state.processes = trim(p.clone(), &state.groups);
            state.everyone = p;
        }
        if let Some(log) = &mut state.log
            && let Err(e) = log.append(now, &poll.readings)
        {
            state.log_error = Some(format!("Logging stopped: {e:#}"));
            state.log = None;
        }
    }

    fn record(&self, now: u64, poll: &Poll) {
        let mut guard = lock(&self.recorder);
        let Some(recorder) = guard.as_mut() else { return };
        let mut seen = HashSet::new();
        // Two providers may use one id; the first wins, as in the live view.
        let readings: Vec<&Reading> = poll.readings.iter().filter(|r| seen.insert(r.id.as_str())).collect();
        let result = recorder.add(now, &readings, poll.processes.as_deref().filter(|_| self.config.record_programs));
        let mut error = lock(&self.archive_error);
        match result {
            Err(e) => *error = Some(format!("The history could not be saved: {e:#}")),
            Ok(()) if now % 60_000 < self.interval_ms() => *error = None,
            Ok(()) => {}
        }
    }

    fn notify(&self, event: &Event) {
        self.notifier.send(event);
        if lock(&self.recorder).is_some()
            && let Ok(mut line) = serde_json::to_vec(event)
        {
            line.push(b'\n');
            let path = self.config.data_dir.join("events.jsonl");
            let file = std::fs::OpenOptions::new().create(true).append(true).open(path);
            let _ = file.and_then(|mut f| std::io::Write::write_all(&mut f, &line));
        }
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
            interval_ms: self.interval_ms(),
            sensors,
            processes: state.processes.clone(),
            groups: state.groups.clone(),
            notes: {
                let kept = lock(&self.archive_error).clone();
                state
                    .notes
                    .iter()
                    .cloned()
                    .chain(kept)
                    .chain(self.notifier.problems())
                    .chain(lock(&self.problems).values().cloned())
                    .collect()
            },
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
        History { times: state.times.iter().skip(skip).copied().collect(), series, ..Default::default() }
    }

    /// Like `history`, but older readings come from the disk. `points` asks for
    /// about that many rows, for a chart.
    pub fn record_of(&self, ids: &[String], seconds: u64, points: Option<usize>) -> History {
        let live = self.history(ids, seconds.min(LIVE_SECONDS));
        let now = now_ms();
        let from = now.saturating_sub(seconds.saturating_mul(1000));
        let first = live.times.first().copied().unwrap_or(now);
        let mean = |s: Vec<Option<Span>>| s.into_iter().map(|v| v.map(|v| v[1])).collect::<Vec<_>>();
        if seconds <= LIVE_SECONDS {
            // Fill in what happened before this program was started.
            let mut old = match first.saturating_sub(from) > 2 * archive::MINUTE {
                true => self.archive.query(ids, from, first, now, points),
                false => return live,
            };
            if old.times.is_empty() {
                return live;
            }
            if points.is_some() && old.times.last().is_some_and(|t| first > t + 2 * archive::MINUTE) {
                old.times.push(first - 1);
                old.series.values_mut().for_each(|s| s.push(None));
            }
            let mut series = live.series;
            for (id, new) in &mut series {
                let mut all = mean(old.series.remove(id).unwrap_or_else(|| vec![None; old.times.len()]));
                all.append(new);
                *new = all;
            }
            old.times.extend(live.times);
            return History { times: old.times, series, ..Default::default() };
        }
        let old = self.archive.query(ids, from, now, now, points);
        if old.times.is_empty() {
            return self.history(ids, seconds);
        }
        let pick = |n: usize| {
            let one = |s: &Vec<Option<Span>>| s.iter().map(|v| v.map(|v| v[n])).collect();
            old.series.iter().map(|(id, s)| (id.clone(), one(s))).collect()
        };
        History { series: pick(1), low: pick(0), high: pick(2), times: old.times }
    }

    pub fn reset_stats(&self) {
        for e in lock(&self.state).entries.values_mut() {
            (e.min, e.max, e.sum, e.count) = (e.last.value, e.last.value, e.last.value, 1);
        }
    }

    pub fn start_log(&self, path: Option<&Path>) -> Result<PathBuf> {
        let (_, readings) = self.current();
        let project = self.project();
        let mut state = lock(&self.state);
        if state.log.is_some() {
            bail!("logging is already running");
        }
        let path = match path {
            Some(p) => p.to_path_buf(),
            None => {
                let of = project.as_ref().map_or("sensors".into(), Project::file_name);
                let name = format!("{of}-{}.csv", chrono::Local::now().format("%Y%m%d-%H%M%S"));
                self.config.data_dir.join("logs").join(name)
            }
        };
        state.log = Some(match &project {
            Some(p) => {
                let log = CsvLog::with(&path, &readings, &p.log.sensors)?;
                // Beside the numbers lies how they were measured.
                std::fs::write(path.with_extension("yaml"), p.write()?).context("could not save the project")?;
                log
            }
            None => CsvLog::create(&path, &readings)?,
        });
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

/// Keep the processes at the top of any column, busiest first.
fn trim(mut list: Vec<ProcessInfo>, groups: &[Group]) -> Vec<ProcessInfo> {
    let mut keep: HashSet<u32> = HashSet::new();
    let mut top = |list: &mut Vec<ProcessInfo>, key: fn(&ProcessInfo) -> f64| {
        list.sort_by(|a, b| key(b).total_cmp(&key(a)));
        keep.extend(list.iter().take(30).filter(|p| key(p) > 0.0).map(|p| p.pid));
    };
    top(&mut list, |p| p.gpu.unwrap_or(0.0).into());
    top(&mut list, |p| p.gpu_memory.unwrap_or(0) as f64);
    top(&mut list, |p| p.disk.unwrap_or(0.0));
    top(&mut list, |p| p.memory as f64);
    top(&mut list, |p| p.cpu.into());
    // Looking inside a group should always show something.
    let mut inside: HashMap<(bool, &str), usize> =
        groups.iter().filter(|g| g.open).map(|g| ((g.container, g.name.as_str()), 0)).collect();
    for p in &list {
        if let Some(n) = inside.get_mut(&(p.container.is_some(), p.group())).filter(|n| **n < 5) {
            *n += 1;
            keep.insert(p.pid);
        }
    }
    list.retain(|p| keep.contains(&p.pid));
    list
}

/// Keep the groups at the top of any column, busiest first.
fn top_groups(mut list: Vec<Group>) -> Vec<Group> {
    let mut keep: HashSet<(bool, String)> = HashSet::new();
    let keys: [fn(&Group) -> f64; 5] = [
        |g| g.gpu.unwrap_or(0.0).into(),
        |g| g.gpu_memory.unwrap_or(0) as f64,
        |g| g.disk.unwrap_or(0.0),
        |g| g.memory as f64,
        |g| g.cpu.into(),
    ];
    for key in keys {
        list.sort_by(|a, b| key(b).total_cmp(&key(a)));
        keep.extend(list.iter().take(20).filter(|g| key(g) > 0.0).map(|g| (g.container, g.name.clone())));
    }
    list.retain(|g| keep.contains(&(g.container, g.name.clone())));
    list
}

/// The three programs using the processor most, such as "firefox 34 %".
fn busiest(list: &[ProcessInfo]) -> Vec<String> {
    let mut total: HashMap<String, f32> = HashMap::new();
    for p in list {
        *total.entry(p.label()).or_default() += p.cpu;
    }
    let mut total: Vec<_> = total.into_iter().filter(|(_, cpu)| *cpu >= 2.0).collect();
    total.sort_by(|a, b| b.1.total_cmp(&a.1));
    total.into_iter().take(3).map(|(name, cpu)| format!("{name} {cpu:.0} %")).collect()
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
