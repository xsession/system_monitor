//! Reads the sensors and logs the way a technician would: is a drive about to
//! fail, why does the PC slow down, and what led up to a crash.

use serde::Serialize;

use crate::diary::{self, Entry};
use crate::disks::drive::{FsState, Layout, Partition};
use crate::disks::surface::Check;
use crate::drivers::{Finding, Fix, Status};
use crate::hub::{Hub, SensorView};
use crate::incidents::{self, Incident};
use crate::model::{Category, Kind, format_value};
use crate::util::now_ms;

const DAY: u64 = 86_400_000;

#[derive(Debug, Serialize)]
pub struct Health {
    pub time: u64,
    pub drives: Vec<Finding>,
    pub slowdowns: Vec<Finding>,
    pub setup: Vec<Finding>,
    pub services: Vec<Finding>,
    pub incidents: Vec<Incident>,
    pub notes: Vec<String>,
}

impl Health {
    pub fn problems(&self) -> usize {
        let findings = self.drives.iter().chain(&self.slowdowns).chain(&self.setup).chain(&self.services);
        findings.filter(|f| f.status <= Status::Warning).count()
            + self.incidents.iter().filter(|i| i.kind == incidents::Kind::Restart).count()
    }
}

pub fn check(hub: &Hub) -> Health {
    let sensors: Vec<SensorView> =
        hub.snapshot().sensors.into_iter().filter(|s| s.value.is_some() && !s.id.starts_with("remote/")).collect();
    let diary = diary::read(&hub.config.data_dir);
    let (mut incidents, mut notes) = incidents::collect(&diary);
    explain_restarts(hub, &diary, &mut incidents);
    let mut drives = drives(hub, &sensors);
    if drives.is_empty() && !cfg!(target_os = "android") {
        let how = if cfg!(windows) { "as administrator" } else { "as root" };
        notes
            .push(format!("No drive tells its condition. That needs smartmontools, and System Monitor started {how}."));
    }
    drives.extend(hub.disks.surface.past().iter().filter_map(unreadable));
    drives.extend(hub.disks.book.file_systems().unwrap_or_default().iter().flat_map(file_systems));
    let slowdowns = slowdowns(hub, &sensors, &mut notes);
    let shaky = |i: &Incident| {
        i.kind == incidents::Kind::Restart || (i.kind == incidents::Kind::Hardware && i.status <= Status::Warning)
    };
    let setup = crate::setup::check(hub, &sensors, incidents.iter().any(shaky));
    Health { time: now_ms(), drives, slowdowns, setup, services: services(), incidents, notes }
}

// ---------------------------------------------------------------- drives

/// Counts that should be zero, and what they mean.
const SIGNS: [(&str, &str); 5] = [
    ("pending", "sectors it currently cannot read"),
    ("uncorrectable", "sectors it could not repair"),
    ("reported", "errors it could not correct"),
    ("reallocated", "worn-out sectors it has replaced"),
    ("media-errors", "data errors it could not correct"),
];

fn drives(hub: &Hub, sensors: &[SensorView]) -> Vec<Finding> {
    let mut keys: Vec<&str> = sensors.iter().filter_map(|s| s.id.strip_prefix("smart/")?.split('/').next()).collect();
    keys.sort();
    keys.dedup();
    let now = now_ms();
    let drive = |key: &&str| {
        let id = |k: &str| format!("smart/{key}/{k}");
        let get = |k: &str| sensors.iter().find(|s| s.id == id(k));
        let value = |k: &str| get(k).and_then(|s| s.value);
        let name = sensors.iter().find(|s| s.id.starts_with(&id(""))).map(|s| s.device.clone())?;
        let mut ids: Vec<String> = SIGNS.iter().map(|(k, _)| id(k)).collect();
        ids.extend([id("wear"), id("crc")]);
        let past = hub.archive().query(&ids, now.saturating_sub(90 * DAY), now, now, None);
        // The oldest recorded value, and how many days ago that was.
        let oldest = |k: &str| {
            let series = past.series.get(&id(k))?;
            let (time, v) = past.times.iter().zip(series).find_map(|(t, v)| Some((*t, (*v)?)))?;
            Some((f64::from(v[0]), now.saturating_sub(time) as f64 / DAY as f64))
        };
        Some(judge(name, &value, &oldest))
    };
    keys.iter().filter_map(drive).collect()
}

/// `value` gives a drive's current figure, `oldest` the first one on record.
fn judge(name: String, value: &dyn Fn(&str) -> Option<f64>, oldest: &dyn Fn(&str) -> Option<(f64, f64)>) -> Finding {
    let (mut status, mut lines, mut fixes) = (Status::Ok, Vec::new(), Vec::new());
    let backup = || Fix::text("Back up this drive now, then replace it.");
    if value("failing").is_some_and(|v| v > 0.0) {
        status = Status::Failed;
        lines.push("The drive itself predicts that it will fail.".to_string());
    }
    if value("warnings").is_some_and(|v| v > 0.0) {
        status = Status::Failed;
        lines.push(
            "The drive reports a critical condition: worn out, too hot, read-only or out of spare blocks.".into(),
        );
    }
    for (key, meaning) in SIGNS {
        let Some(n) = value(key).filter(|n| *n > 0.0) else { continue };
        let grown = oldest(key).filter(|(before, _)| n > *before);
        let growth = grown.map_or(String::new(), |(before, days)| {
            format!(", {:.0} more than {:.0} days ago", n - before, days.max(1.0))
        });
        // A few replaced sectors that stay the same are ordinary ageing.
        let worse = if grown.is_some() || matches!(key, "pending" | "uncorrectable") {
            Status::Failed
        } else {
            Status::Warning
        };
        status = status.min(worse);
        lines.push(format!("It has {n:.0} {meaning}{growth}."));
    }
    match status {
        Status::Failed => fixes.push(backup()),
        Status::Warning => fixes.push(Fix::text("Keep a current backup and watch whether the count grows.")),
        _ => {}
    }
    if let (Some(spare), Some(limit)) = (value("spare"), value("spare-limit"))
        && spare <= limit
    {
        status = Status::Failed;
        lines.push(format!("Only {spare:.0} % of its spare blocks are left."));
        fixes = vec![backup()];
    }
    if let Some(wear) = value("wear") {
        lines.push(format!("{wear:.0} % of its rated write endurance is used."));
        if let Some((before, days)) = oldest("wear").filter(|(b, d)| wear - b >= 2.0 && *d >= 7.0) {
            let left = (100.0 - wear).max(0.0) / ((wear - before) / days);
            lines.push(format!("At the pace of the last {days:.0} days, the rest lasts about {}.", span(left)));
        }
        if wear >= 90.0 {
            status = status.min(Status::Warning);
            fixes
                .push(Fix::text("Plan a replacement. Drives often outlive their rating, but the warranty ends there."));
        }
    }
    if let (Some(n), Some((before, _))) = (value("crc"), oldest("crc"))
        && n > before
    {
        status = status.min(Status::Warning);
        lines.push(format!("{:.0} new transfer errors between drive and PC.", n - before));
        fixes.push(Fix::text("Replace or reseat the SATA cable. The drive itself may be fine."));
    }
    if status == Status::Ok {
        // Over half of the failed drives in one large study had shown nothing.
        lines.insert(0, "No warning signs. Drives can fail without any, so keep backups.".into());
    }
    Finding { title: name, status, detail: lines.join(" "), fixes }
}

/// What the last search for bad sectors found on a drive.
fn unreadable(check: &Check) -> Option<Finding> {
    let when = chrono::DateTime::from_timestamp_millis(check.started as i64)?.with_timezone(&chrono::Local);
    let bytes = format_value(Kind::Data, check.bad_bytes as f64);
    (check.bad_bytes > 0).then(|| Finding {
        title: format!("{} ({})", check.name, check.drive),
        status: Status::Failed,
        detail: format!("The search for bad sectors on {} could not read {bytes} of it.", when.format("%Y-%m-%d")),
        fixes: vec![Fix::text("Back up this drive now, then replace it.")],
    })
}

/// File systems of a drive that have errors on record, or were not closed properly.
fn file_systems(l: &Layout) -> Vec<Finding> {
    let one = |p: &Partition| {
        let status = match p.check.state {
            FsState::Errors => Status::Failed,
            FsState::Dirty => Status::Warning,
            _ => return None,
        };
        let kind = p.fs.clone().unwrap_or_default();
        let place = p.mounts.first().cloned().or_else(|| p.label.clone());
        let place = place.map_or(String::new(), |m| format!(", {m}"));
        let last = p.check.last.and_then(|t| chrono::DateTime::from_timestamp_millis(t as i64));
        let last = last.map_or(String::new(), |t| {
            format!(" The last one was on {}.", t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M"))
        });
        let node = format!("/dev/{}", p.name);
        let fix = match kind.to_lowercase().as_str() {
            "ntfs" => Fix::text("Back up what matters, then run chkdsk /f on it in Windows."),
            _ if p.mounts.iter().any(|m| m == "/") => {
                Fix::command("Have it checked at the next start of the PC.", "sudo tune2fs -c 1 ".to_string() + &node)
            }
            k if k.starts_with("ext") => Fix::command(
                "Back up what matters. Unmount it, then check and repair it.",
                format!("sudo e2fsck -f {node}"),
            ),
            k if k.starts_with("fat") || k == "vfat" => Fix::command(
                "Back up what matters. Unmount it, then check and repair it.",
                format!("sudo fsck.vfat -a {node}"),
            ),
            _ => Fix::text("Back up what matters, then unmount and check it."),
        };
        let title = format!("File system {kind} on {} ({node}{place})", l.model);
        Some(Finding { title, status, detail: format!("{}{last}", p.check.text), fixes: vec![fix] })
    };
    l.parts.iter().filter_map(one).collect()
}

fn span(days: f64) -> String {
    match days {
        d if d < 60.0 => format!("{d:.0} days"),
        d if d < 730.0 => format!("{:.0} months", d / 30.4),
        d if d < 7300.0 => format!("{:.0} years", d / 365.0),
        _ => "more than 20 years".into(),
    }
}

// ---------------------------------------------------------------- slowing down

/// What held a clock back over the last hour, per device.
struct Brake {
    /// Matches the end of a sensor id.
    key: &'static str,
    /// Counts events rather than being 0 or 1.
    counter: bool,
    cause: &'static str,
    /// Whether it means that something can be improved.
    fault: bool,
}

const BRAKES: [Brake; 5] = [
    Brake { key: "/throttle-thermal", counter: false, cause: "heat", fault: true },
    Brake { key: "/throttle-power", counter: false, cause: "its power limit", fault: false },
    Brake { key: "/throttle-brake", counter: false, cause: "a power warning from the PC or power supply", fault: true },
    Brake { key: "cpu/throttle-package", counter: true, cause: "heat", fault: true },
    Brake { key: "cpu/throttle-core", counter: true, cause: "heat in a single core", fault: true },
];

/// Share of the polls in which the brake was on. Percent.
fn share(values: &[Option<f32>], busy: Option<&[Option<f32>]>, counter: bool) -> Option<f64> {
    let (mut on, mut all) = (0u32, 0u32);
    let mut last = None;
    for (i, v) in values.iter().enumerate() {
        let Some(v) = v else {
            last = None;
            continue;
        };
        let before = last.replace(*v);
        // An idle GPU slows down on purpose and reports odd reasons for it.
        let working = busy.is_none_or(|b| b.get(i).copied().flatten().is_some_and(|l| l >= 30.0));
        let braked = if counter { before.map(|b| *v > b) } else { Some(*v > 0.0) };
        if let (Some(braked), true) = (braked, working) {
            all += 1;
            on += u32::from(braked);
        }
    }
    (all >= 20).then(|| f64::from(on) / f64::from(all) * 100.0)
}

/// Average clock while the brake was on.
fn slowed_to(
    values: &[Option<f32>],
    clock: &[Option<f32>],
    busy: Option<&[Option<f32>]>,
    counter: bool,
) -> Option<f64> {
    let on = |i: usize| match (values[i], i.checked_sub(1).and_then(|p| values[p])) {
        (Some(v), before) if counter => before.is_some_and(|b| v > b),
        (Some(v), _) => v > 0.0,
        _ => false,
    };
    let working = |i: usize| busy.is_none_or(|b| b.get(i).copied().flatten().is_some_and(|l| l >= 30.0));
    let list: Vec<f64> = (0..values.len())
        .filter(|i| on(*i) && working(*i))
        .filter_map(|i| Some(f64::from((*clock.get(i)?)?)))
        .collect();
    (!list.is_empty()).then(|| list.iter().sum::<f64>() / list.len() as f64)
}

fn slowdowns(hub: &Hub, sensors: &[SensorView], notes: &mut Vec<String>) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    let mut watched = false;
    for s in sensors {
        let Some(brake) = BRAKES.iter().find(|b| s.id.ends_with(b.key)) else { continue };
        let cpu = s.id.starts_with("cpu/");
        let near = |kind, name: &str| {
            let own = |o: &&SensorView| if cpu { o.category == Category::Cpu } else { o.device == s.device };
            sensors.iter().filter(own).find(|o| o.kind == kind && o.name.contains(name))
        };
        let load = if cpu { None } else { near(Kind::Load, "Core") };
        let hottest = sensors
            .iter()
            .filter(|o| {
                o.kind == Kind::Temperature && if cpu { o.category == Category::Cpu } else { o.device == s.device }
            })
            .max_by(|a, b| a.max.total_cmp(&b.max));
        let clock = near(Kind::Clock, if cpu { "Average" } else { "Core" });
        let ids: Vec<String> = [Some(s), load, clock].into_iter().flatten().map(|s| s.id.clone()).collect();
        let past = hub.history(&ids, 3600);
        let busy = load.and_then(|l| past.series.get(&l.id)).map(Vec::as_slice);
        let Some(share) = past.series.get(&s.id).and_then(|v| share(v, busy, brake.counter)) else { continue };
        watched = true;
        if share < 1.0 {
            continue;
        }
        // A flag alone means little; it has to cost speed.
        let speeds = clock.and_then(|c| past.series.get(&c.id));
        if let (Some(c), Some(slowed)) =
            (clock, speeds.and_then(|v| slowed_to(&past.series[&s.id], v, busy, brake.counter)))
            && slowed > c.limit.unwrap_or(c.max) * 0.97
        {
            continue;
        }
        let who = if cpu { "The processor".to_string() } else { s.device.clone() };
        let minutes = past.times.last().zip(past.times.first()).map_or(0, |(b, a)| (b - a) / 60_000).max(1);
        let when = if busy.is_some() { "of the time it was busy" } else { "of the time" };
        let mut detail = format!("{share:.0} % {when} in the last {minutes} min, {} held it back.", brake.cause);
        if let Some(t) = hottest.filter(|_| brake.cause.starts_with("heat")) {
            detail += &format!(" It reached {}.", format_value(t.kind, t.max));
        }
        if let Some(c) = clock {
            detail += &format!(
                " Its clock is {} now and was {} at best.",
                format_value(c.kind, c.value.unwrap_or(0.0)),
                format_value(c.kind, c.max)
            );
        }
        let heat = brake.cause.starts_with("heat");
        let mut fixes = Vec::new();
        if heat {
            fixes.push(Fix::text("Clean the fans and vents, and give the PC room to breathe."));
            fixes.push(Fix::text("On a PC a few years old, renew the thermal paste."));
            fixes
                .push(Fix::text("If it is hot when idle, look on the Overview page for a program that keeps it busy."));
        } else if brake.fault {
            fixes.push(Fix::text("Check the GPU's power cables, the power supply, or the laptop's charger."));
        } else {
            detail += " That is normal at full load.";
        }
        let status = if !brake.fault { Status::Info } else { Status::Warning };
        out.push(Finding { title: format!("{who} slows down because of {}", brake.cause), status, detail, fixes });
    }
    // Heat in the whole processor includes heat in one core.
    if out.iter().any(|f| f.title == "The processor slows down because of heat") {
        out.retain(|f| !f.title.ends_with("single core"));
    }
    if out.is_empty() {
        if watched {
            let detail = "Nothing held the processor or GPU back in the last hour, as far as their sensors tell.";
            out.push(Finding { title: "No slowdown".into(), status: Status::Ok, detail: detail.into(), fixes: vec![] });
        } else {
            notes.push(
                "Whether the hardware slows itself down shows after 20 seconds of measuring, and only where the \
                 system tells: for NVIDIA GPUs, and for Intel processors and GPUs on Linux."
                    .into(),
            );
        }
    }
    out.sort_by_key(|f| f.status);
    out
}

// ---------------------------------------------------------------- crashes

/// Add what the PC was doing before it went down.
fn explain_restarts(hub: &Hub, diary: &[Entry], incidents: &mut [Incident]) {
    let starts: Vec<u64> = incidents
        .iter()
        .filter(|i| i.title == "Started" || i.kind == incidents::Kind::Restart)
        .map(|i| i.time)
        .collect();
    let drivers: Vec<(u64, String)> = incidents
        .iter()
        .filter(|i| i.kind == incidents::Kind::Driver)
        .map(|i| (i.time, i.title.trim_end_matches(" changed").to_string()))
        .collect();
    for i in incidents.iter_mut().filter(|i| i.kind == incidents::Kind::Restart) {
        if let Some(m) = hub.archive().before(i.time, 7 * DAY) {
            let local = crate::export::local(m.time).format("%Y-%m-%d %H:%M");
            let top = |c, k| {
                let own = m
                    .values
                    .iter()
                    .filter(move |(m, _)| m.category == c && m.kind == k && !m.id.starts_with("remote/"));
                own.map(|(_, v)| f64::from(v[2])).max_by(f64::total_cmp)
            };
            let mut seen = Vec::new();
            for (c, name) in [(Category::Cpu, "CPU"), (Category::Gpu, "GPU")] {
                seen.extend(top(c, Kind::Temperature).map(|t| format!("{name} up to {t:.0} °C")));
            }
            seen.extend(top(Category::Cpu, Kind::Load).map(|l| format!("CPU load up to {l:.0} %")));
            seen.extend(
                m.programs.iter().filter(|p| p.cpu >= 2.0).take(3).map(|p| format!("{} {:.0} %", p.name, p.cpu)),
            );
            i.detail += &format!(" Last recording, {local}: {}.", seen.join(", "));
        }
        if let Some(test) = interrupted(diary, &starts, i.time) {
            i.detail += &format!(
                " This program was running a test then: {test}. Suspect the cooling, the power supply or an overclock before any driver."
            );
        }
        let recent = drivers.iter().filter(|(t, _)| *t < i.time && i.time - t < 3 * DAY).map(|(_, n)| n.as_str());
        let mut recent: Vec<&str> = recent.collect();
        recent.sort();
        recent.dedup();
        if !recent.is_empty() {
            i.detail += &format!(" Changed in the three days before: {}.", recent.join(", "));
        }
    }
}

/// The test that was still running when the PC went down before `restart`.
fn interrupted<'a>(diary: &'a [Entry], starts: &[u64], restart: u64) -> Option<&'a str> {
    let since = starts.iter().copied().filter(|t| *t < restart).max().unwrap_or(0);
    let ended = |time: u64| diary.iter().any(|e| matches!(e, Entry::TestEnd { started } if *started == time));
    diary.iter().rev().find_map(|e| match e {
        Entry::TestStart { time, name } if (since..restart).contains(time) && !ended(*time) => Some(name.as_str()),
        _ => None,
    })
}

// ---------------------------------------------------------------- services

#[cfg(target_os = "linux")]
fn services() -> Vec<Finding> {
    let args = ["list-units", "--failed", "--plain", "--no-legend", "--no-pager"];
    let text = crate::util::run("systemctl", &args, std::time::Duration::from_secs(10)).unwrap_or_default();
    let read = |line: &str| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let unit = *words.first()?;
        Some(Finding {
            title: format!("{} failed", unit.trim_end_matches(".service")),
            status: Status::Warning,
            detail: words.get(4..).unwrap_or_default().join(" "),
            fixes: vec![Fix::command("See why:", format!("systemctl status {unit}"))],
        })
    };
    text.lines().filter_map(read).collect()
}

#[cfg(not(target_os = "linux"))]
fn services() -> Vec<Finding> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(now: &[(&str, f64)], before: &[(&str, f64)]) -> Finding {
        let find = |list: &[(&str, f64)], k: &str| list.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
        judge("Disk".into(), &|k| find(now, k), &|k| find(before, k).map(|v| (v, 30.0)))
    }

    #[test]
    fn drives_are_judged_by_signs_and_growth() {
        let fine = drive(&[("failing", 0.0), ("reallocated", 0.0), ("spare", 100.0), ("spare-limit", 10.0)], &[]);
        assert!(fine.status == Status::Ok && fine.detail.contains("without any"));
        assert_eq!(drive(&[("reallocated", 8.0)], &[("reallocated", 8.0)]).status, Status::Warning);
        let worse = drive(&[("reallocated", 8.0)], &[("reallocated", 5.0)]);
        assert!(worse.status == Status::Failed && worse.detail.contains("3 more than 30 days ago"), "{}", worse.detail);
        assert_eq!(drive(&[("pending", 1.0)], &[]).status, Status::Failed);
        assert_eq!(drive(&[("spare", 9.0), ("spare-limit", 10.0)], &[]).status, Status::Failed);
        let wear = drive(&[("wear", 40.0)], &[("wear", 37.0)]);
        assert!(wear.status == Status::Ok && wear.detail.contains("about 20 months"), "{}", wear.detail);
        assert_eq!(drive(&[("crc", 5.0)], &[("crc", 5.0)]).status, Status::Ok);
    }

    #[test]
    fn a_crash_during_a_test_is_recognised() {
        let start = |time| Entry::TestStart { time, name: format!("test {time}") };
        let diary = [start(10), Entry::TestEnd { started: 10 }, start(20), start(60)];
        assert_eq!(interrupted(&diary, &[5, 30, 70], 30), Some("test 20"));
        assert_eq!(interrupted(&diary, &[5, 30, 50], 50), None, "that one ended an earlier session");
        assert_eq!(interrupted(&diary[..2], &[5], 30), None);
    }

    #[test]
    fn braking_counts_only_while_busy() {
        let flag: Vec<Option<f32>> = (0..40).map(|i| Some(f32::from(u8::from(i % 2 == 0)))).collect();
        assert_eq!(share(&flag, None, false), Some(50.0));
        let idle = vec![Some(5.0); 40];
        assert_eq!(share(&flag, Some(&idle), false), None);
        let count: Vec<Option<f32>> = (0..41).map(|i| Some((i / 4) as f32)).collect();
        assert_eq!(share(&count, None, true), Some(25.0));
        assert_eq!(share(&count[..10], None, true), None, "too little to judge");
        let clock: Vec<Option<f32>> = (0..40).map(|i| Some(if i % 2 == 0 { 600.0 } else { 1300.0 })).collect();
        assert_eq!(slowed_to(&flag, &clock, None, false), Some(600.0));
    }
}
