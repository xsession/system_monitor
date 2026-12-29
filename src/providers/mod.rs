//! Sources of readings. A provider that finds nothing on this machine stays
//! silent; one that finds something it may not read says so in `notes`.

pub mod external;
pub mod lhm;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(not(target_os = "android"))]
pub mod nvidia;
pub mod programs;
pub mod remote;
pub mod script;
pub mod smart;
pub mod system;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;

use crate::config::Config;
use crate::memory::Card;
use crate::model::Reading;

#[derive(Debug, Clone, Default, Serialize)]
pub struct ProcessInfo {
    pub pid: u32,
    /// Seconds since 1970. Tells it from a later process with the same id.
    pub started: u64,
    /// Whether the user may end it from here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    pub name: String,
    /// The interpreter it is, such as "python".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<&'static str>,
    /// What the interpreter runs, such as "train.py".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    /// Name of the container it runs in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Percent of the whole machine, so 100 means every core is busy.
    pub cpu: f32,
    pub memory: u64,
    /// Memory that nothing else uses, so ending it gives this much back.
    #[serde(skip)]
    pub private: Option<u64>,
    #[serde(skip)]
    pub swap: Option<u64>,
    /// Bytes read and written per second; None when the system does not tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<f64>,
    /// Percent of the GPU it uses most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu_memory: Option<u64>,
}

impl ProcessInfo {
    /// Its own memory, or all it uses where the system does not tell them apart.
    pub fn held(&self) -> u64 {
        self.private.unwrap_or(self.memory)
    }

    /// What it is counted under: its container, or else its program.
    pub fn group(&self) -> &str {
        self.container.as_deref().or(self.runtime).unwrap_or(&self.name)
    }

    /// Such as "train.py (python) in trainer".
    pub fn label(&self) -> String {
        let mut label = match (&self.script, self.runtime) {
            (Some(script), Some(runtime)) => format!("{script} ({runtime})"),
            _ => self.name.clone(),
        };
        if let Some(c) = &self.container {
            label += &format!(" in {c}");
        }
        label
    }
}

#[derive(Default)]
pub struct Poll {
    pub readings: Vec<Reading>,
    pub notes: Vec<String>,
    /// All of them. None means "unchanged since the previous poll".
    pub processes: Option<Vec<ProcessInfo>>,
    /// Memory of the graphics cards, whenever `processes` is there.
    pub cards: Vec<Card>,
}

pub trait Provider: Send {
    fn poll(&mut self, out: &mut Poll);
}

/// Every provider that applies to this machine and is not disabled.
pub fn all(config: &Config, pace: &Arc<AtomicU64>) -> Vec<Box<dyn Provider>> {
    let mut list: Vec<Box<dyn Provider>> = vec![Box::new(external::External)];
    if config.enabled("system") {
        match system::System::new() {
            Ok(p) => list.push(Box::new(p)),
            Err(e) => eprintln!("System statistics are unavailable: {e}"),
        }
    }
    #[cfg(target_os = "linux")]
    {
        if config.enabled("hwmon") {
            list.push(Box::new(linux::Hwmon));
        }
        if config.enabled("rapl") {
            list.push(Box::new(linux::Rapl::default()));
        }
        if config.enabled("disk-io") {
            list.push(Box::new(linux::DiskIo::default()));
        }
        if config.enabled("drm") {
            list.push(Box::new(linux::Drm::default()));
        }
        if config.enabled("errors") {
            list.push(Box::new(linux::Errors::default()));
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    if config.enabled("components") {
        list.push(Box::new(system::Components::default()));
    }
    #[cfg(not(target_os = "android"))]
    if config.enabled("battery") {
        list.push(Box::new(system::Battery::default()));
    }
    #[cfg(not(target_os = "android"))]
    let has_nvml = config.enabled("nvidia")
        && match nvidia::Nvidia::new() {
            Some(p) => {
                list.push(Box::new(p));
                true
            }
            None => false,
        };
    #[cfg(target_os = "android")]
    let has_nvml = false;
    if config.enabled("lhm")
        && let Some(url) = config.lhm_url.clone()
    {
        list.push(Box::new(Background::paced(pace.clone(), 0, move |out| lhm::poll(&url, has_nvml, out))));
    }
    if config.enabled("smart") && !cfg!(target_os = "android") {
        list.push(Box::new(Background::spawn(Duration::from_secs(120), smart::poll)));
    }
    #[cfg(windows)]
    if config.enabled("errors") {
        list.push(Box::new(Background::spawn(Duration::from_secs(60), system::whea)));
    }
    for s in config.script.clone() {
        list.push(Box::new(Background::spawn(Duration::from_secs(s.seconds), move |out| script::poll(&s, out))));
    }
    for r in config.remotes.clone() {
        list.push(Box::new(Background::paced(pace.clone(), 1000, move |out| remote::poll(&r, out))));
    }
    list
}

/// Runs a slow source on its own thread and hands out its latest result, so a
/// sleepy drive or a dead web server cannot stall the other sensors.
pub struct Background {
    latest: Arc<Mutex<Poll>>,
}

impl Background {
    /// `source` returns false when it failed; it is then retried less often.
    pub fn spawn(every: Duration, source: impl FnMut(&mut Poll) -> bool + Send + 'static) -> Self {
        Self::paced(Arc::new(AtomicU64::new(every.as_millis() as u64)), 0, source)
    }

    /// As often as `pace` says at that moment, in milliseconds, but not more often than `least`.
    pub fn paced(pace: Arc<AtomicU64>, least: u64, mut source: impl FnMut(&mut Poll) -> bool + Send + 'static) -> Self {
        let latest = Arc::new(Mutex::new(Poll::default()));
        let shared = Arc::downgrade(&latest);
        std::thread::spawn(move || {
            loop {
                let mut poll = Poll::default();
                let ok = source(&mut poll);
                let Some(slot) = shared.upgrade() else { return };
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = poll;
                drop(slot);
                let every = Duration::from_millis(pace.load(Ordering::Relaxed).max(least));
                std::thread::sleep(if ok { every } else { every.max(Duration::from_secs(15)) });
            }
        });
        Self { latest }
    }
}

impl Provider for Background {
    fn poll(&mut self, out: &mut Poll) {
        let latest = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        out.readings.extend(latest.readings.iter().cloned());
        out.notes.extend(latest.notes.iter().cloned());
    }
}
