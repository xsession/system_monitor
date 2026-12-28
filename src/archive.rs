//! History that survives a restart. Two resolutions are kept: a row a minute for
//! three days, and a row every 15 minutes for as long as the settings say. Each
//! row holds the lowest, average and highest value of every sensor, and the
//! programs that were busiest meanwhile.
//!
//! One file per day and resolution, only ever appended to:
//! `length u32 · type u8 · checksum u32 · payload`, little endian. A record cut
//! off by a power failure is dropped when the file is next opened for writing.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::model::{Category, Kind, Reading};
use crate::providers::ProcessInfo;

pub const MINUTE: u64 = 60_000;
const DAY: u64 = 86_400_000;
const MINUTE_DAYS: u64 = 3;

const DEFINITION: u8 = 1;
const VALUES: u8 = 2;
const PROGRAMS: u8 = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub device: String,
    pub name: String,
    pub category: Category,
    pub kind: Kind,
}

/// What all processes with one label used on average.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    /// Percent of the whole machine.
    pub cpu: f32,
    pub memory: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_memory: Option<u64>,
}

/// The busiest programs during `step` milliseconds from `time` on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Programs {
    pub time: u64,
    pub step: u64,
    pub programs: Vec<Program>,
}

/// Lowest, average, highest.
pub type Span = [f32; 3];

#[derive(Debug, Default)]
pub struct Stored {
    pub times: Vec<u64>,
    pub series: HashMap<String, Vec<Option<Span>>>,
}

/// Everything known about the last recorded moment before some time.
#[derive(Debug)]
pub struct Moment {
    pub time: u64,
    pub values: Vec<(Meta, Span)>,
    pub programs: Vec<Program>,
}

fn checksum(kind: u8, payload: &[u8]) -> u32 {
    let step = |h: u32, b: &u8| (h ^ u32::from(*b)).wrapping_mul(0x0100_0193);
    payload.iter().fold(step(0x811c_9dc5, &kind), step)
}

fn record(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 9);
    out.extend((payload.len() as u32).to_le_bytes());
    out.push(kind);
    out.extend(checksum(kind, payload).to_le_bytes());
    out.extend(payload);
    out
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// The intact records of a file, and where they end.
fn records(bytes: &[u8]) -> (Vec<(u8, &[u8])>, usize) {
    let (mut out, mut at) = (Vec::new(), 0);
    while let (Some(length), Some(sum)) = (u32_at(bytes, at), u32_at(bytes, at + 5)) {
        let kind = bytes[at + 4];
        let start = at + 9;
        let Some(payload) = start.checked_add(length as usize).and_then(|end| bytes.get(start..end)) else { break };
        if checksum(kind, payload) != sum {
            break;
        }
        out.push((kind, payload));
        at = start + payload.len();
    }
    (out, at)
}

fn values(payload: &[u8]) -> impl Iterator<Item = (usize, Span)> + '_ {
    let number = |c: &[u8], at| f32::from_bits(u32_at(c, at).unwrap_or(0));
    let entries = payload.get(8..).unwrap_or_default().as_chunks::<14>().0;
    entries
        .iter()
        .map(move |c| (usize::from(u16::from_le_bytes([c[0], c[1]])), [number(c, 2), number(c, 6), number(c, 10)]))
}

#[derive(Clone, Copy)]
struct Tier {
    name: &'static str,
    step: u64,
}

const FINE: Tier = Tier { name: "1m", step: MINUTE };
const COARSE: Tier = Tier { name: "15m", step: 15 * MINUTE };

/// Reading needs no lock: files only grow, and half a record is ignored.
#[derive(Clone)]
pub struct Archive {
    dir: PathBuf,
}

impl Archive {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("history") }
    }

    fn file(&self, tier: Tier, day: u64) -> PathBuf {
        let date = chrono::DateTime::from_timestamp_millis((day * DAY) as i64).unwrap_or_default();
        self.dir.join(format!("{}-{}.bin", tier.name, date.format("%Y%m%d")))
    }

    fn read(&self, tier: Tier, day: u64) -> Vec<u8> {
        std::fs::read(self.file(tier, day)).unwrap_or_default()
    }

    /// Values from `from` up to but not including `to`. With `points`, rows are
    /// merged until about that many are left, and pauses in the recording are
    /// marked by an empty row.
    pub fn query(&self, ids: &[String], from: u64, to: u64, now: u64, points: Option<usize>) -> Stored {
        let recent = from + (MINUTE_DAYS - 1) * DAY >= now;
        let tier = if recent && to.saturating_sub(from) <= 2 * DAY { FINE } else { COARSE };
        let wanted = to.saturating_sub(from) / points.unwrap_or(usize::MAX).max(1) as u64;
        let step = tier.step * wanted.div_ceil(tier.step).max(1);
        // Lowest, sum, highest and number of rows, for each sensor in each slot.
        let mut slots: BTreeMap<u64, Vec<(f32, f64, f32, u32)>> = BTreeMap::new();
        for day in from / DAY..=to / DAY {
            let bytes = self.read(tier, day);
            let mut columns: Vec<Option<usize>> = Vec::new();
            for (kind, payload) in records(&bytes).0 {
                match kind {
                    DEFINITION => {
                        let id = serde_json::from_slice::<Meta>(payload).ok().map(|m| m.id);
                        columns.push(id.and_then(|id| ids.iter().position(|i| *i == id)));
                    }
                    VALUES => {
                        let Some(time) = u64_at(payload, 0).filter(|t| (from..to).contains(t)) else { continue };
                        let empty = || vec![(f32::INFINITY, 0.0, f32::NEG_INFINITY, 0); ids.len()];
                        let row = slots.entry(time / step).or_insert_with(empty);
                        for (index, [low, mean, high]) in values(payload) {
                            if let Some(Some(column)) = columns.get(index) {
                                let c = &mut row[*column];
                                *c = (c.0.min(low), c.1 + f64::from(mean), c.2.max(high), c.3 + 1);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = Stored { times: Vec::new(), series: ids.iter().map(|id| (id.clone(), Vec::new())).collect() };
        let mut last = None;
        for (slot, row) in slots {
            if points.is_some() && last.is_some_and(|l| slot > l + 1) {
                out.times.push((last.unwrap_or(slot) + 1) * step);
                out.series.values_mut().for_each(|s| s.push(None));
            }
            last = Some(slot);
            out.times.push(slot * step);
            for (id, (low, sum, high, n)) in ids.iter().zip(row) {
                let value = (n > 0).then(|| [low, (sum / f64::from(n)) as f32, high]);
                if let Some(series) = out.series.get_mut(id) {
                    series.push(value);
                }
            }
        }
        out
    }

    /// Which programs were busy at `time`, if anything was recorded then.
    pub fn programs(&self, time: u64) -> Option<Programs> {
        for tier in [FINE, COARSE] {
            for day in [time / DAY, (time / DAY).saturating_sub(1)] {
                let bytes = self.read(tier, day);
                let found = records(&bytes)
                    .0
                    .into_iter()
                    .filter(|(kind, _)| *kind == PROGRAMS)
                    .filter_map(|(_, p)| serde_json::from_slice::<Programs>(p).ok())
                    .rfind(|p| p.time <= time && time < p.time + 2 * tier.step);
                if found.is_some() {
                    return found;
                }
            }
        }
        None
    }

    /// All records of the busiest programs from `from` up to but not including
    /// `to`, oldest first, in the resolution that fits.
    pub fn programs_between(&self, from: u64, to: u64, now: u64) -> Vec<Programs> {
        let recent = from + (MINUTE_DAYS - 1) * DAY >= now;
        let tier = if recent && to.saturating_sub(from) <= 2 * DAY { FINE } else { COARSE };
        let mut out: Vec<Programs> = Vec::new();
        for day in from / DAY..=to / DAY {
            let bytes = self.read(tier, day);
            let list = records(&bytes).0.into_iter().filter(|(kind, _)| *kind == PROGRAMS);
            let list = list.filter_map(|(_, p)| serde_json::from_slice::<Programs>(p).ok());
            out.extend(list.filter(|p| (from..to).contains(&p.time)));
        }
        out.sort_by_key(|p| p.time);
        out
    }

    /// The last recording before `time`, at most `within` milliseconds older.
    pub fn before(&self, time: u64, within: u64) -> Option<Moment> {
        let earliest = time.saturating_sub(within);
        for tier in [FINE, COARSE] {
            for day in (earliest / DAY..=time / DAY).rev() {
                let bytes = self.read(tier, day);
                let mut metas: Vec<Option<Meta>> = Vec::new();
                let mut last: Option<(u64, &[u8], usize)> = None;
                let mut programs = Vec::new();
                for (kind, payload) in records(&bytes).0 {
                    match kind {
                        DEFINITION => metas.push(serde_json::from_slice(payload).ok()),
                        VALUES => {
                            if let Some(t) = u64_at(payload, 0).filter(|t| (earliest..time).contains(t)) {
                                last = Some((t, payload, metas.len()));
                            }
                        }
                        PROGRAMS => programs.extend(serde_json::from_slice::<Programs>(payload)),
                        _ => {}
                    }
                }
                let Some((at, payload, known)) = last else { continue };
                let named = |(i, span): (usize, Span)| Some((metas[..known].get(i)?.clone()?, span));
                return Some(Moment {
                    time: at,
                    values: values(payload).filter_map(named).collect(),
                    programs: programs.into_iter().rfind(|p| p.time == at).map(|p| p.programs).unwrap_or_default(),
                });
            }
        }
        None
    }
}

struct Column {
    meta: Meta,
    low: f64,
    sum: f64,
    high: f64,
    count: u32,
}

#[derive(Default)]
struct Usage {
    cpu: f32,
    memory: u64,
    gpu: Option<f32>,
    gpu_memory: Option<u64>,
}

/// The slot being filled, and the file it goes to.
struct Writer {
    tier: Tier,
    slot: u64,
    columns: HashMap<String, Column>,
    programs: HashMap<String, Usage>,
    looks: u32,
    file: Option<(u64, File, Vec<Meta>)>,
}

impl Writer {
    fn new(tier: Tier) -> Self {
        Self { tier, slot: 0, columns: HashMap::new(), programs: HashMap::new(), looks: 0, file: None }
    }

    fn add(&mut self, readings: &[&Reading], processes: Option<&[ProcessInfo]>) {
        for r in readings {
            match self.columns.get_mut(&r.id) {
                Some(c) => {
                    (c.low, c.high) = (c.low.min(r.value), c.high.max(r.value));
                    c.sum += r.value;
                    c.count += 1;
                }
                None => {
                    let meta = Meta {
                        id: r.id.clone(),
                        device: r.device.clone(),
                        name: r.name.clone(),
                        category: r.category,
                        kind: r.kind,
                    };
                    let c = Column { meta, low: r.value, sum: r.value, high: r.value, count: 1 };
                    self.columns.insert(r.id.clone(), c);
                }
            }
        }
        if let Some(list) = processes {
            self.looks += 1;
            for p in list {
                let u = self.programs.entry(p.label()).or_default();
                u.cpu += p.cpu;
                u.memory += p.held();
                if let Some(g) = p.gpu {
                    *u.gpu.get_or_insert(0.0) += g;
                }
                if let Some(m) = p.gpu_memory {
                    *u.gpu_memory.get_or_insert(0) += m;
                }
            }
        }
    }

    /// The busiest programs of the slot so far.
    fn busiest(&self) -> Programs {
        let looks = self.looks.max(1);
        let mut all: Vec<Program> = self
            .programs
            .iter()
            .map(|(name, u)| Program {
                name: name.clone(),
                cpu: u.cpu / looks as f32,
                memory: u.memory / u64::from(looks),
                gpu: u.gpu.map(|g| g / looks as f32),
                gpu_memory: u.gpu_memory.map(|m| m / u64::from(looks)),
            })
            .collect();
        let mut keep: Vec<String> = Vec::new();
        let mut top = |list: &[Program], n: usize| keep.extend(list.iter().take(n).map(|p| p.name.clone()));
        all.sort_by_key(|p| std::cmp::Reverse(p.memory));
        top(&all, 5);
        all.sort_by_key(|p| std::cmp::Reverse(p.gpu_memory));
        top(&all.iter().filter(|p| p.gpu_memory.is_some_and(|m| m >= 1 << 20)).cloned().collect::<Vec<_>>(), 4);
        all.sort_by(|a, b| b.gpu.unwrap_or(0.0).total_cmp(&a.gpu.unwrap_or(0.0)));
        top(&all.iter().filter(|p| p.gpu.is_some_and(|g| g >= 1.0)).cloned().collect::<Vec<_>>(), 3);
        all.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        top(&all, 6);
        all.retain(|p| keep.contains(&p.name));
        Programs { time: self.slot * self.tier.step, step: self.tier.step, programs: all }
    }

    /// Write the slot out and start an empty one.
    fn flush(&mut self, archive: &Archive) -> Result<()> {
        let programs = self.busiest();
        let columns = std::mem::take(&mut self.columns);
        self.programs.clear();
        self.looks = 0;
        if columns.is_empty() {
            return Ok(());
        }
        let result = self.write(archive, programs, columns);
        if result.is_err() {
            // Reopening cuts off whatever was half written.
            self.file = None;
        }
        result
    }

    fn write(&mut self, archive: &Archive, programs: Programs, columns: HashMap<String, Column>) -> Result<()> {
        let day = programs.time / DAY;
        if self.file.as_ref().is_none_or(|f| f.0 != day) {
            let path = archive.file(self.tier, day);
            let bytes = std::fs::read(&path).unwrap_or_default();
            let (known, end) = records(&bytes);
            let metas = known.iter().filter(|(kind, _)| *kind == DEFINITION);
            let metas = metas.map(|(_, p)| serde_json::from_slice(p)).collect::<Result<Vec<Meta>, _>>()?;
            let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
            file.set_len(end as u64)?;
            file.seek(SeekFrom::End(0))?;
            self.file = Some((day, file, metas));
        }
        let Some((_, file, metas)) = &mut self.file else { bail!("no history file") };
        let mut out = Vec::new();
        let mut row = programs.time.to_le_bytes().to_vec();
        let mut index: HashMap<String, usize> = metas.iter().enumerate().map(|(i, m)| (m.id.clone(), i)).collect();
        for (id, c) in columns {
            let same = |m: &Meta| m.name == c.meta.name && m.device == c.meta.device && m.kind == c.meta.kind;
            let at = match index.get(&id).copied().filter(|i| same(&metas[*i])) {
                Some(i) => i,
                None => {
                    out.extend(record(DEFINITION, &serde_json::to_vec(&c.meta)?));
                    metas.push(c.meta);
                    index.insert(id, metas.len() - 1);
                    metas.len() - 1
                }
            };
            let Ok(at) = u16::try_from(at) else { continue };
            row.extend(at.to_le_bytes());
            for v in [c.low, c.sum / f64::from(c.count), c.high] {
                row.extend((v as f32).to_le_bytes());
            }
        }
        out.extend(record(VALUES, &row));
        out.extend(record(PROGRAMS, &serde_json::to_vec(&programs)?));
        file.write_all(&out)?;
        Ok(())
    }
}

/// How long a lock may be held by what is not another System Monitor.
const PATIENCE: Duration = Duration::from_millis(500);

/// Fills the archive. Only one program at a time may do so.
pub struct Recorder {
    pub archive: Archive,
    days: u64,
    writers: [Writer; 2],
    pruned: u64,
    _lock: File,
}

impl Recorder {
    pub fn open(data_dir: &Path, days: u64) -> Result<Self> {
        let archive = Archive::new(data_dir);
        std::fs::create_dir_all(&archive.dir).with_context(|| format!("could not create {}", archive.dir.display()))?;
        let lock = File::create(archive.dir.join("lock"))?;
        // On Unix, a helper program that is just being started holds a copy of the lock for a moment.
        let begin = Instant::now();
        while lock.try_lock().is_err() {
            ensure!(begin.elapsed() < PATIENCE, "another System Monitor is already recording the history");
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(Self { archive, days, writers: [FINE, COARSE].map(Writer::new), pruned: 0, _lock: lock })
    }

    pub fn add(&mut self, now: u64, readings: &[&Reading], processes: Option<&[ProcessInfo]>) -> Result<()> {
        let mut result = Ok(());
        for w in &mut self.writers {
            let slot = now / w.tier.step;
            if slot != w.slot {
                result = result.and(w.flush(&self.archive));
                w.slot = slot;
            }
            w.add(readings, processes);
        }
        if now / DAY != self.pruned {
            self.pruned = now / DAY;
            self.prune(now);
        }
        result
    }

    pub fn flush(&mut self) {
        for w in &mut self.writers {
            let _ = w.flush(&self.archive);
        }
    }

    /// The programs seen so far in the current minute.
    pub fn current(&self) -> Programs {
        self.writers[0].busiest()
    }

    /// Delete days that are too old. Only files named like ours are touched.
    fn prune(&self, now: u64) {
        for (tier, days) in [(FINE, MINUTE_DAYS.min(self.days)), (COARSE, self.days)] {
            let oldest = self.archive.file(tier, (now / DAY).saturating_sub(days));
            let Some(oldest) = oldest.file_name().and_then(|n| n.to_str()) else { continue };
            for e in std::fs::read_dir(&self.archive.dir).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let date = name.strip_prefix(tier.name).and_then(|n| n.strip_prefix('-')?.strip_suffix(".bin"));
                let ours = date.is_some_and(|d| d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()));
                if ours && name.as_str() < oldest {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 20_000 * DAY;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("system-monitor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn reading(v: f64) -> Reading {
        Reading::new("cpu/t", "CPU", "Package", Category::Cpu, Kind::Temperature, v)
    }

    fn process(name: &str, cpu: f32) -> ProcessInfo {
        ProcessInfo { pid: 1, name: name.into(), cpu, memory: 1 << 20, ..Default::default() }
    }

    #[test]
    fn survives_a_restart_and_a_torn_write() {
        let dir = folder("archive");
        let ids = ["cpu/t".to_string()];
        let mut r = Recorder::open(&dir, 30).unwrap();
        assert!(Recorder::open(&dir, 30).is_err(), "one recorder at a time");
        for s in 0..120 {
            let list = [process("game", 40.0), process("game", 10.0), process("shell", 1.0)];
            r.add(START + s * 1000, &[&reading(s as f64)], Some(&list)).unwrap();
        }
        r.flush();
        drop(r);
        let file = dir.join("history").read_dir().unwrap().flatten().map(|e| e.path());
        let file = file.into_iter().find(|p| p.to_string_lossy().contains("1m-")).unwrap();
        OpenOptions::new().append(true).open(&file).unwrap().write_all(&[9, 0, 0, 0, 2, 1]).unwrap();

        let mut r = Recorder::open(&dir, 30).unwrap();
        r.add(START + 5 * MINUTE, &[&reading(500.0)], None).unwrap();
        r.flush();
        let now = START + 10 * MINUTE;
        let got = r.archive.query(&ids, START, now, now, None);
        assert_eq!(got.times, [START, START + MINUTE, START + 5 * MINUTE]);
        assert_eq!(got.series["cpu/t"][0], Some([0.0, 29.5, 59.0]));
        assert_eq!(got.series["cpu/t"][2], Some([500.0; 3]));
        // For a chart the pause shows, and few points are merged from many.
        let chart = r.archive.query(&ids, START, now, now, Some(1000));
        assert_eq!(chart.series["cpu/t"][2], None);
        let merged = r.archive.query(&ids, START, now, now, Some(1));
        assert_eq!(merged.series["cpu/t"], [Some([0.0, (29.5 + 89.5 + 500.0) / 3.0, 500.0])]);

        let p = r.archive.programs(START + 61_000).unwrap();
        assert_eq!((p.time, p.programs[0].name.as_str(), p.programs[0].cpu), (START + MINUTE, "game", 50.0));
        assert!(r.archive.programs(START + 20 * DAY).is_none());
        let all = r.archive.programs_between(START, now, now);
        assert_eq!(all.iter().map(|p| p.time).collect::<Vec<_>>(), [START, START + MINUTE, START + 5 * MINUTE]);
        assert_eq!(r.archive.programs_between(START + MINUTE, START + 2 * MINUTE, now).len(), 1);
        let m = r.archive.before(START + 3 * MINUTE, DAY).unwrap();
        assert_eq!((m.time, m.values[0].1[2], m.programs.len()), (START + MINUTE, 119.0, 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_days_are_removed_but_nothing_else() {
        let dir = folder("prune");
        let mut r = Recorder::open(&dir, 30).unwrap();
        r.add(START, &[&reading(1.0)], None).unwrap();
        r.flush();
        std::fs::write(dir.join("history/1m-notes.bin"), "mine").unwrap();
        r.add(START + 10 * DAY, &[&reading(2.0)], None).unwrap();
        let left = |r: &Recorder| {
            let mut names: Vec<_> = r.archive.dir.read_dir().unwrap().flatten().map(|e| e.file_name()).collect();
            names.sort();
            names.into_iter().map(|n| n.into_string().unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(left(&r), ["15m-20241004.bin", "1m-notes.bin", "lock"]);
        r.add(START + 40 * DAY, &[&reading(3.0)], None).unwrap();
        assert!(!left(&r).contains(&"15m-20241004.bin".to_string()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
