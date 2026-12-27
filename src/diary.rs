//! Notes the monitor makes for later: when the PC slept, which drivers changed,
//! and when a test ran. The crash timeline reads them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::drivers::Device;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "kebab-case")]
pub enum Entry {
    Sleep {
        from: u64,
        to: u64,
        /// Battery charge around it, in percent.
        before: Option<f64>,
        after: Option<f64>,
    },
    Drivers {
        time: u64,
        title: String,
        detail: String,
    },
    TestStart {
        time: u64,
        name: String,
    },
    /// The test that began at `started` came to an end.
    TestEnd {
        started: u64,
    },
}

const FILE: &str = "diary.jsonl";

/// Written through to the disk, because a crash may be next.
pub fn append(dir: &Path, entry: &Entry) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut line = serde_json::to_vec(entry)?;
    line.push(b'\n');
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(FILE))?;
    file.write_all(&line)?;
    file.sync_data().context("could not save the diary")
}

pub fn read(dir: &Path) -> Vec<Entry> {
    let text = std::fs::read(dir.join(FILE)).unwrap_or_default();
    String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Drop the oldest entries once there are very many.
pub fn trim(dir: &Path) {
    let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() > 5000 {
        let _ = std::fs::write(dir.join(FILE), lines[lines.len() - 2500..].join("\n") + "\n");
    }
}

/// Compare the drivers with those of the last start, and note what is new.
pub fn note_drivers(dir: &Path, devices: &[Device], now: u64) -> Result<()> {
    let path = dir.join("drivers.json");
    let old: Option<BTreeMap<String, String>> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let mut known = old.clone().unwrap_or_default();
    // Unplugged devices stay known, so that plugging them in is no change.
    known.extend(versions(devices));
    if let Some(old) = &old {
        for (title, detail) in changes(old, &known) {
            append(dir, &Entry::Drivers { time: now, title, detail })?;
        }
    }
    if old.as_ref() != Some(&known) {
        std::fs::create_dir_all(dir)?;
        std::fs::write(path, serde_json::to_vec_pretty(&known)?)?;
    }
    Ok(())
}

/// "driver · device" and its version.
fn versions(devices: &[Device]) -> BTreeMap<String, String> {
    let one = |d: &Device| Some((format!("{} · {}", d.driver.as_ref()?, d.name), d.version.clone()?));
    devices.iter().filter_map(one).collect()
}

/// Title and detail per change. A new kernel changes dozens at once, which is one change.
fn changes(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut groups: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for (key, version) in new {
        if let Some(before) = old.get(key).filter(|b| *b != version) {
            // "3.0 (kernel 6.8.0)" belongs with the plain "kernel 6.8.0".
            let kernel = |v: &str| v.find("kernel ").map(|i| v[i..].trim_end_matches(')').to_string());
            let step = match (kernel(before), kernel(version)) {
                (Some(a), Some(b)) if a != b => format!("{a} to {b}"),
                _ => format!("{before} to {version}"),
            };
            groups.entry(step).or_default().insert(key.split(" · ").next().unwrap_or(key));
        }
    }
    let text = |(step, names): (String, BTreeSet<&str>)| {
        let list: Vec<&str> = names.into_iter().collect();
        let title = if list.len() > 3 { format!("{} drivers", list.len()) } else { list.join(", ") };
        (format!("{title} changed"), step)
    };
    groups.into_iter().map(text).collect()
}

/// Seconds the system has spent asleep since it started; None where it does not tell.
pub fn asleep() -> Option<f64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let read = |clock| {
            let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            // SAFETY: `t` is a valid place for the answer.
            (unsafe { libc::clock_gettime(clock, &mut t) } == 0).then(|| t.tv_sec as f64 + t.tv_nsec as f64 / 1e9)
        };
        Some(read(libc::CLOCK_BOOTTIME)? - read(libc::CLOCK_MONOTONIC)?)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    None
}

/// Notices from gaps between polls that the PC slept.
#[derive(Default)]
pub struct SleepWatch {
    /// Time, seconds asleep so far, and battery charge at the last poll.
    last: Option<(u64, Option<f64>, Option<f64>)>,
    woke: Option<(u64, u64, Option<f64>)>,
}

impl SleepWatch {
    pub fn poll(&mut self, now: u64, asleep: Option<f64>, charge: Option<f64>) -> Option<Entry> {
        let last = self.last.replace((now, asleep, charge));
        if let Some((time, slept_before, before)) = last
            && now.saturating_sub(time) > 120_000
        {
            // A changed clock looks the same, except where the system counts its sleep.
            let real = match (slept_before, asleep) {
                (Some(a), Some(b)) => b - a > 60.0,
                _ => true,
            };
            if real {
                self.woke = Some((time, now, before));
            }
        }
        // The battery takes a few seconds to report its new charge.
        let (from, to, before) = self.woke.filter(|(_, to, _)| now.saturating_sub(*to) >= 15_000)?;
        self.woke = None;
        Some(Entry::Sleep { from, to, before, after: charge })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_is_told_from_a_changed_clock() {
        let mut w = SleepWatch::default();
        assert_eq!(w.poll(0, Some(5.0), Some(80.0)), None);
        assert_eq!(w.poll(3_600_000, Some(3605.0), Some(80.0)), None, "waits for the battery");
        let slept = Entry::Sleep { from: 0, to: 3_600_000, before: Some(80.0), after: Some(77.0) };
        assert_eq!(w.poll(3_616_000, Some(3605.0), Some(77.0)), Some(slept));
        assert_eq!(w.poll(9_000_000, Some(3605.0), Some(77.0)), None);
        assert_eq!(w.poll(9_020_000, Some(3605.0), Some(77.0)), None, "only the clock moved");
    }

    #[test]
    fn a_new_kernel_is_one_change() {
        let set = |list: &[(&str, &str)]| list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let old = set(&[
            ("a · x", "kernel 1"),
            ("b · x", "3.0 (kernel 1)"),
            ("c · x", "kernel 1"),
            ("d · x", "kernel 1"),
            ("nvidia · GPU", "550"),
        ]);
        let new = set(&[
            ("a · x", "kernel 2"),
            ("b · x", "3.0 (kernel 2)"),
            ("c · x", "kernel 2"),
            ("d · x", "kernel 2"),
            ("nvidia · GPU", "560"),
            ("new · stick", "1"),
        ]);
        let got = changes(&old, &new);
        assert_eq!(
            got,
            [
                ("nvidia changed".to_string(), "550 to 560".to_string()),
                ("4 drivers changed".into(), "kernel 1 to kernel 2".into())
            ]
        );
    }
}
