//! Which programs used the processor, the graphics card and the memory over time.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::archive::Program;
use crate::providers::ProcessInfo;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    Cpu,
    Memory,
    Gpu,
    GpuMemory,
}

/// What one program used at one moment, by `Measure`.
type Use = (Arc<str>, [f32; 4]);

/// One row for a moment, with the programs that mattered then.
pub struct Row {
    pub time: u64,
    /// How much time it stands for, in milliseconds.
    pub step: u64,
    uses: Vec<Use>,
}

impl Row {
    pub fn recorded(time: u64, step: u64, list: Vec<Program>) -> Self {
        let one = |p: Program| {
            let gpu_memory = p.gpu_memory.unwrap_or(0) as f32;
            (p.name.into(), [p.cpu, p.memory as f32, p.gpu.unwrap_or(0.0), gpu_memory])
        };
        Self { time, step, uses: list.into_iter().map(one).collect() }
    }
}

const KEEP_MS: u64 = 3_600_000;
/// Programs kept per moment and measure.
const TOP: usize = 10;

/// The last hour, look by look.
#[derive(Default)]
pub struct Recent {
    rows: VecDeque<Row>,
    names: HashMap<String, Arc<str>>,
}

impl Recent {
    pub fn add(&mut self, time: u64, processes: &[ProcessInfo]) {
        let mut sums: HashMap<String, [f32; 4]> = HashMap::new();
        for p in processes {
            let s = sums.entry(p.label()).or_default();
            let gpu_memory = p.gpu_memory.unwrap_or(0) as f32;
            for (s, v) in s.iter_mut().zip([p.cpu, p.held() as f32, p.gpu.unwrap_or(0.0), gpu_memory]) {
                *s += v;
            }
        }
        let mut all: Vec<(String, [f32; 4])> = sums.into_iter().collect();
        let mut keep = 0;
        // Move the top of every measure to the front.
        for measure in 0..4 {
            all[keep..].sort_by(|a, b| b.1[measure].total_cmp(&a.1[measure]));
            keep += all[keep..].iter().take(TOP).filter(|p| p.1[measure] > 0.0).count();
        }
        all.truncate(keep);
        let step = self.rows.back().map_or(3000, |r| time.saturating_sub(r.time)).clamp(1000, 60_000);
        let names = &mut self.names;
        let uses =
            all.into_iter().map(|(name, v)| (names.entry(name).or_insert_with_key(|n| n.as_str().into()).clone(), v));
        let row = Row { time, step, uses: uses.collect() };
        self.rows.push_back(row);
        while self.rows.front().is_some_and(|r| r.time + KEEP_MS < time) {
            self.rows.pop_front();
        }
        if self.names.len() > 4000 {
            self.names.retain(|_, name| Arc::strong_count(name) > 1);
        }
    }

    pub fn first(&self) -> Option<u64> {
        self.rows.front().map(|r| r.time)
    }

    pub fn since(&self, from: u64) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(move |r| r.time >= from)
    }
}

#[derive(Debug, Serialize)]
pub struct Line {
    pub name: String,
    pub values: Vec<Option<f32>>,
}

#[derive(Debug, Default, Serialize)]
pub struct Course {
    pub times: Vec<u64>,
    /// The programs that used most, the biggest first.
    pub programs: Vec<Line>,
    /// All others together.
    pub other: Vec<Option<f32>>,
}

/// Merge rows into at most about `points` moments and pick the biggest programs.
pub fn course<'a>(
    rows: impl Iterator<Item = &'a Row>,
    measure: Measure,
    seconds: u64,
    points: usize,
    most: usize,
) -> Course {
    let at = measure as usize;
    let wide = (seconds * 1000 / points.max(1) as u64).max(1);
    let mut slots: BTreeMap<u64, (u32, u64, HashMap<&str, f32>)> = BTreeMap::new();
    let mut totals: HashMap<&str, f64> = HashMap::new();
    for r in rows {
        let slot = slots.entry(r.time / wide.max(r.step) * wide.max(r.step)).or_default();
        slot.0 += 1;
        slot.1 = slot.1.max(wide.max(r.step));
        for (name, v) in &r.uses {
            *slot.2.entry(name).or_default() += v[at];
            *totals.entry(name).or_default() += f64::from(v[at]) * r.step as f64;
        }
    }
    let mut names: Vec<(&str, f64)> = totals.into_iter().filter(|t| t.1 > 0.0).collect();
    names.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    names.truncate(most);
    let mut out = Course::default();
    out.programs.extend(names.iter().map(|(n, _)| Line { name: n.to_string(), values: Vec::new() }));
    let mut end = None;
    for (time, (n, step, uses)) in slots {
        // A pause in the recording is a gap, not a slope.
        if let Some(end) = end.filter(|e| time > e + 2 * step) {
            out.times.push(end);
            out.programs.iter_mut().for_each(|p| p.values.push(None));
            out.other.push(None);
        }
        end = Some(time + step);
        out.times.push(time);
        let mut rest: f32 = uses.values().sum::<f32>() / n as f32;
        for p in &mut out.programs {
            let v = uses.get(p.name.as_str()).copied().unwrap_or(0.0) / n as f32;
            rest -= v;
            p.values.push(Some(v));
        }
        out.other.push(Some(rest.max(0.0)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(name: &str, cpu: f32, memory: u64) -> ProcessInfo {
        ProcessInfo { name: name.into(), cpu, memory, ..Default::default() }
    }

    #[test]
    fn the_biggest_programs_are_named_and_the_rest_added_up() {
        let mut r = Recent::default();
        r.add(3000, &[process("a", 10.0, 5), process("a", 20.0, 5), process("b", 5.0, 100), process("c", 1.0, 1)]);
        r.add(6000, &[process("a", 10.0, 5), process("b", 50.0, 100)]);
        r.add(600_000, &[process("b", 2.0, 100)]);
        let c = course(r.since(0), Measure::Cpu, 600, 600, 2);
        assert_eq!(c.programs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(c.programs[0].values, [Some(5.0), Some(50.0), None, Some(2.0)], "the pause is a gap");
        assert_eq!(c.programs[1].values[0], Some(30.0), "processes of one name are added up");
        assert_eq!(c.other, [Some(1.0), Some(0.0), None, Some(0.0)]);
        let c = course(r.since(0), Measure::Memory, 600, 600, 1);
        assert_eq!((c.programs[0].name.as_str(), c.other[0]), ("b", Some(11.0)));
        // Merged into few points, a value is the average.
        let c = course(r.since(0), Measure::Cpu, 10_000, 1, 1);
        assert_eq!(c.programs[0].values, [Some(19.0)]);
    }

    #[test]
    fn only_an_hour_is_kept() {
        let mut r = Recent::default();
        for i in 0..2000 {
            r.add(i * 3000, &[process(&format!("p{i}"), 1.0, 1)]);
        }
        assert_eq!(r.rows.len(), 1201);
        assert_eq!(r.first(), Some(799 * 3000));
        assert_eq!(course(r.since(0), Measure::GpuMemory, 60, 100, 5).programs.len(), 0);
    }
}
