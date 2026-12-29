//! A project: all that a measurement depends on, in one file. Loaded again, here or on another PC, it
//! measures the same way, and says what is different.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::alerts::{self, Rule};
use crate::model::Reading;
use crate::stress::{self, Config, Test};
use crate::tuning::Tuning;
use crate::yaml;

const FORMAT: &str = "system-monitor-project";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Project {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub notes: String,
    /// Where it was made. Only to compare, nothing is set by it.
    pub made: Made,
    /// Time between two readings.
    pub interval_ms: u64,
    pub log: Log,
    pub graphs: Graphs,
    pub sensors: Tuning,
    pub alerts: Vec<Rule>,
    pub tests: Tests,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Made {
    pub program: String,
    pub date: String,
    /// Names no computer and no person, so the file can be passed on.
    pub hardware: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Log {
    /// The columns of the log, in this order. All sensors if there are none.
    pub sensors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Graphs {
    pub sensors: Vec<String>,
    pub seconds: u64,
    pub lanes: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tests {
    /// Seconds to cool down between two runs.
    pub pause: u64,
    #[serde(serialize_with = "short")]
    pub runs: Vec<Config>,
}

/// Leave out what is not set.
fn short<S: serde::Serializer>(runs: &[Config], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(runs.iter().map(|r| {
        let mut v = serde_json::to_value(r).unwrap_or_default();
        if let Some(m) = v.as_object_mut() {
            m.retain(|_, v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()));
        }
        v
    }))
}

impl Default for Project {
    fn default() -> Self {
        Self {
            format: String::new(),
            version: 1,
            name: "Measurement".into(),
            notes: String::new(),
            made: Made::default(),
            interval_ms: 1000,
            log: Log::default(),
            graphs: Graphs::default(),
            sensors: Tuning::default(),
            alerts: Vec::new(),
            tests: Tests::default(),
        }
    }
}

impl Project {
    pub fn read(text: &str) -> Result<Self> {
        let v = yaml::read(text).context("this is not a project file")?;
        ensure!(v["format"] == FORMAT, "this is not a project of System Monitor");
        let version = v["version"].as_u64().unwrap_or(0);
        ensure!(version == 1, "it is of version {version}; this program knows version 1");
        let p: Self = serde_json::from_value(v).context("something in the project is not known")?;
        p.validate()?;
        Ok(p)
    }

    pub fn write(&self) -> Result<String> {
        let own = Self { format: FORMAT.into(), ..self.clone() };
        let head = "# A project of System Monitor. Import it to measure in the same way again.\n\
                    # Times are in seconds unless the name says ms, sizes in MiB, temperatures in °C.\n";
        Ok(format!("{head}{}", yaml::write(&serde_json::to_value(own)?)))
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(!self.name.trim().is_empty() && self.name.len() <= 200, "the project needs a name");
        ensure!(self.notes.len() <= 100_000, "the notes are too long");
        ensure!((250..=60_000).contains(&self.interval_ms), "interval_ms must be between 250 and 60000");
        ensure!(self.log.sensors.len() <= 5000 && self.graphs.sensors.len() <= 5000, "too many sensors");
        let mut seen = HashSet::new();
        for id in &self.log.sensors {
            ensure!(!id.is_empty() && seen.insert(id), "\"{id}\" is in the log twice, or empty");
        }
        ensure!(self.tests.pause <= 600, "pause is at most 600 seconds");
        ensure!(self.tests.runs.len() <= 50, "at most 50 runs");
        for (i, r) in self.tests.runs.iter().enumerate() {
            r.validate().with_context(|| format!("run {}", i + 1))?;
        }
        self.sensors.validate()?;
        alerts::validate(&self.alerts)
    }

    /// Put numbers in the place of what a test would choose by how the PC is doing at that moment.
    pub fn pin(&mut self, available: u64) {
        for r in &mut self.tests.runs {
            let own = match r.test {
                Test::Linpack => Some(if r.seconds < 30 { 64 } else { 256 }),
                Test::Storage => Some(1024),
                _ if r.uses_ram() => Some(((available >> 21) / 64 * 64).max(16)),
                _ => None,
            };
            r.memory_mb = r.memory_mb.or(own);
            if r.uses_vram() {
                r.vram_mb = r.vram_mb.or(Some(1024));
            }
            if r.cores.is_empty()
                && r.cycle_seconds.is_none()
                && !matches!(r.test, Test::Monitor | Test::Gpu | Test::Vram | Test::Storage | Test::Latency)
            {
                r.threads = r.threads.or(std::thread::available_parallelism().ok().map(|n| n.get()));
            }
        }
    }

    /// What is not as it was where the project was made.
    pub fn differences(
        &self,
        readings: &[Reading],
        hardware: &BTreeMap<String, String>,
        gpus: Option<usize>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let there: HashSet<&str> = readings.iter().map(|r| r.id.as_str()).collect();
        let missing = |ids: &[String]| ids.iter().filter(|i| !there.contains(i.as_str())).cloned().collect::<Vec<_>>();
        let gone = missing(&self.log.sensors);
        if !gone.is_empty() {
            let some = gone.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
            let more = if gone.len() > 5 { format!(" and {} more", gone.len() - 5) } else { String::new() };
            out.push(format!(
                "{} of {} sensors to log are not here now, so their columns stay empty: {some}{more}",
                gone.len(),
                self.log.sensors.len()
            ));
        }
        let gone = missing(&self.graphs.sensors);
        if !gone.is_empty() {
            out.push(format!("Not here to plot: {}", gone.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
        }
        for (what, was) in &self.made.hardware {
            match hardware.get(what) {
                Some(is) if is == was => {}
                Some(is) => out.push(format!("{what}: it was {was}, here it is {is}")),
                None => out.push(format!("{what}: it was {was}, here it is not known")),
            }
        }
        let own = env!("CARGO_PKG_VERSION");
        if !self.made.program.is_empty() && self.made.program != own {
            out.push(format!("System Monitor: it was {}, here it is {own}", self.made.program));
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        for (i, r) in self.tests.runs.iter().enumerate() {
            let n = i + 1;
            if let Some(t) = r.threads.filter(|t| *t > threads) {
                out.push(format!("Run {n} wants {t} threads, and this PC has {threads}"));
            }
            if let Some(f) = r.folder.as_ref().filter(|f| !f.is_dir()) {
                out.push(format!("Run {n} tests the folder {}, which is not here", f.display()));
            }
            if let (Some(have), Some(g)) = (gpus, r.gpus.iter().find(|g| gpus.is_some_and(|n| **g >= n))) {
                out.push(format!("Run {n} wants GPU {g}, and {have} can be tested here"));
            }
        }
        out
    }

    /// A name for its files.
    pub fn file_name(&self) -> String {
        let plain = |c: char| if c.is_alphanumeric() || "-_".contains(c) { c } else { '-' };
        let name: String = self.name.trim().chars().take(60).map(plain).collect();
        let name = name.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
        if name.is_empty() { "measurement".into() } else { name }
    }
}

/// What of the PC decides how fast and how hot it runs.
pub fn hardware() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for s in crate::inventory::collect() {
        for (k, v) in s.rows {
            let known = match (s.title.as_str(), k.as_str()) {
                ("System", "Model" | "Operating system" | "Kernel") => k,
                ("Processor", "Model") => "Processor".into(),
                ("Memory", "Installed") => "Memory".into(),
                _ => continue,
            };
            out.insert(known, v);
        }
    }
    for g in stress::gpus() {
        out.insert(format!("GPU {}", g.index), format!("{}, driver {}", g.name, g.driver));
    }
    out
}

pub fn open(path: &Path) -> Result<Project> {
    let size = std::fs::metadata(path).with_context(|| format!("could not open {}", path.display()))?.len();
    ensure!(size <= 4 << 20, "{} is too large for a project", path.display());
    let text = std::fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    Project::read(&text).with_context(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Kind};

    fn sample() -> Project {
        let run = Config { test: Test::Memory, seconds: 60, ..Default::default() };
        let mut p = Project {
            name: "Idle & load".into(),
            interval_ms: 500,
            alerts: alerts::default_rules(),
            ..Default::default()
        };
        p.log.sensors = vec!["cpu/temp".into(), "fan/*x".into()];
        p.tests = Tests { pause: 30, runs: vec![run, Config { test: Test::Monitor, ..Default::default() }] };
        p
    }

    #[test]
    fn a_project_comes_back_the_same() {
        let mut p = sample();
        p.pin(8 << 30);
        assert_eq!(p.tests.runs[0].memory_mb, Some(4096), "half of what was free, as the test would take");
        assert!(p.tests.runs[0].threads.is_some() && p.tests.runs[1].threads.is_none());
        let text = p.write().unwrap();
        let back = Project::read(&text).unwrap();
        assert_eq!(back.write().unwrap(), text);
        assert_eq!(Project { format: String::new(), ..back }, p);
        let mut again = p.clone();
        again.pin(1 << 30);
        assert_eq!(again, p, "numbers that are there stay");
    }

    #[test]
    fn mistakes_are_named() {
        let text = sample().write().unwrap();
        for (from, to, says) in [
            ("interval_ms: 500", "interval_ms: 5", "interval_ms"),
            ("interval_ms: 500", "intervall_ms: 500", "intervall_ms"),
            ("version: 1", "version: 2", "version 2"),
            ("format: system", "format: other", "not a project"),
            ("seconds: 60", "seconds: 1", "run 1"),
            ("pause: 30", "pause: 9000", "pause"),
        ] {
            assert!(text.contains(from), "{from}: {text}");
            let e = format!("{:#}", Project::read(&text.replacen(from, to, 1)).unwrap_err());
            assert!(e.contains(says), "{to}: {e}");
        }
    }

    #[test]
    fn differences_are_told() {
        let mut p = sample();
        let here = [Reading::new("cpu/temp", "CPU", "Temp", Category::Cpu, Kind::Temperature, 50.0)];
        let pc = BTreeMap::from([("Processor".to_string(), "A".to_string())]);
        p.log.sensors.truncate(1);
        p.made.hardware = pc.clone();
        assert!(p.differences(&here, &pc, Some(0)).is_empty());
        p.log.sensors.push("gone".into());
        p.made.hardware.insert("Processor".into(), "B".into());
        p.made.program = "0.0.0".into();
        p.tests.runs[0].gpus = vec![3];
        p.tests.runs[0].folder = Some("/not/here".into());
        let said = p.differences(&here, &pc, Some(1));
        assert_eq!(said.len(), 5, "{said:?}");
        assert!(said[0].contains("1 of 2") && said[1] == "Processor: it was B, here it is A", "{said:?}");
        assert_eq!(p.file_name(), "Idle-load");
    }
}
