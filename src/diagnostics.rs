//! What each part of the PC reports about its own condition: error counters, throttling, wear, and
//! what the kernel wrote about it. A part that reports nothing is said to do so.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::details::Details;
use crate::model::{Kind, format_value};
use crate::util::{read as text, read_num, run};

const LIMIT: Duration = Duration::from_secs(10);
/// Messages of the log that are shown.
const LINES: usize = 12;

type Rows = Vec<(String, Option<String>)>;

fn row(key: &str, value: Option<String>) -> (String, Option<String>) {
    (key.into(), value)
}
fn count(path: impl AsRef<Path>) -> Option<u64> {
    text(path)?.parse().ok()
}
fn entries(path: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}
fn base(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
fn time(ms: u64) -> String {
    match ms / 1000 {
        s if s >= 7200 => format!("{} hours", s / 3600),
        s if s >= 120 => format!("{} minutes", s / 60),
        s => format!("{s} s"),
    }
}

/// `d.nodes` still has all names of the device, such as its PCI address.
pub fn add(d: &mut Details) {
    let mut rows = Rows::new();
    let mut words: Vec<String> = Vec::new();
    for node in &d.nodes {
        if let Some(port) = node.strip_prefix("usb ") {
            words.push(port.into());
            usb(port, &mut rows, &mut d.worries);
        } else if node.contains(':') {
            words.push(node.clone());
            express(&Path::new("/sys/bus/pci/devices").join(node), &mut rows, &mut d.worries);
        }
    }
    match d.section.as_str() {
        "System" => system(&mut rows),
        "Processor" => {
            words.extend(["mce", "Machine Check", "Machine check", "microcode", "clock throttled"].map(String::from));
            processor(&mut rows, &mut d.worries);
        }
        "Memory" | "Memory modules" => {
            words.extend(["EDAC", "Out of memory", "page allocation failure", "Memory failure"].map(String::from));
            memory(&mut rows, &mut d.worries, d.section == "Memory");
        }
        "Motherboard" => words.extend(["Hardware Error", "GHES"].map(String::from)),
        "BIOS" => words.extend(["ACPI Error", "ACPI BIOS Error", "Firmware Bug", "ACPI Warning"].map(String::from)),
        "Graphics" => {
            for address in d.nodes.iter().filter(|n| n.contains(':')) {
                nvidia(address, &mut rows, &mut d.worries);
                amd(&Path::new("/sys/bus/pci/devices").join(address), &mut rows, &mut d.worries);
            }
        }
        "Network" => {
            words.push(d.name.clone());
            network(&d.name, &mut rows);
        }
        "Drives" => {
            words.push(d.name.clone());
            // Its own diagnostics are read apart, since they can need a password.
            let busy = drive(&d.name);
            d.group("Since the PC started", busy.iter().map(|(k, v)| (k.as_str(), v.clone())).collect());
        }
        "Monitors" => monitor(&d.name, &mut rows, &mut d.worries),
        "Batteries" => battery(&d.name, &mut rows, &mut d.worries),
        _ => {}
    }
    let said = if words.is_empty() { Ok(Vec::new()) } else { log(&words) };
    let since = if words.is_empty() { String::new() } else { reach() };
    if rows.iter().all(|(_, v)| v.is_none()) && d.section != "Drives" {
        rows = vec![row("Own counters", Some("none; this part reports none to the system".into()))];
    }
    match &said {
        Err(e) => rows.push(row("System's log", Some(format!("could not be read: {e:#}")))),
        Ok(l) if l.is_empty() && !words.is_empty() => {
            rows.push(row("Warnings in the system's log", Some(format!("none {since}"))));
        }
        _ => {}
    }
    let title = if d.section == "Drives" { "The system about it" } else { "Diagnostics" };
    d.group(title, rows.iter().map(|(k, v)| (k.as_str(), v.clone())).collect());
    let said = said.unwrap_or_default();
    d.group(
        &format!("Warnings in the system's log {since}"),
        said.iter().map(|(t, m)| (t.as_str(), Some(m.clone()))).collect(),
    );
}

// ---------------------------------------------------------------- the log

fn log(words: &[String]) -> anyhow::Result<Vec<(String, String)>> {
    let query = ["-k", "-b", "-p", "warning", "--no-pager", "-q", "-o", "short-iso"];
    Ok(pick(&run("journalctl", &query, LIMIT)?, words))
}

/// How far back the log goes: old messages are thrown away when it grows too large.
fn reach() -> String {
    let first = run("journalctl", &["-b", "--no-pager", "-q", "-o", "short-unix", "-n", "+1"], LIMIT);
    let first = first.ok().and_then(|t| t.split('.').next()?.trim().parse::<u64>().ok());
    span_of_log(first, sysinfo::System::boot_time().ok())
}
fn span_of_log(first: Option<u64>, start: Option<u64>) -> String {
    match first.zip(start) {
        Some((f, s)) if f <= s + 600 => "since the PC started".into(),
        Some((f, _)) => {
            let day = chrono::DateTime::from_timestamp(f as i64, 0).unwrap_or_default().with_timezone(&chrono::Local);
            format!("since {}; older ones are gone", day.format("%m-%d %H:%M"))
        }
        None => "as far as it goes back".into(),
    }
}

/// The last messages that name one of the words; the same one again is only counted.
fn pick(text: &str, words: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String, u32)> = Vec::new();
    for line in text.lines() {
        let Some((stamp, message)) = line.split_once(" kernel: ") else { continue };
        // What a firewall turned away is no fault of the network card.
        let wall = message.contains(" IN=") && message.contains(" OUT=");
        if wall || !words.iter().any(|w| mentions(message, w)) {
            continue;
        }
        // 2026-12-29T15:40:12+01:00 name
        let when = stamp.get(5..16).unwrap_or(stamp).replace('T', " ");
        match out.iter().position(|(_, m, _)| m == message) {
            Some(i) => {
                let (_, m, n) = out.remove(i);
                out.push((when, m, n + 1));
            }
            None => out.push((when, message.to_string(), 1)),
        }
    }
    let skip = out.len().saturating_sub(LINES);
    out.into_iter().skip(skip).map(|(t, m, n)| (t, if n > 1 { format!("{m} ({n} times)") } else { m })).collect()
}

/// Whether a message names a device: "1-2" is neither in "1-2.4" nor in "11-2", and "sda" not in "sdab".
fn mentions(message: &str, word: &str) -> bool {
    message.match_indices(word).any(|(at, _)| {
        let before = message[..at].chars().next_back();
        let mut after = message[at + word.len()..].chars();
        let (next, second) = (after.next(), after.next());
        let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '-');
        !(part(before)
            || part(next)
            || before == Some('.')
            || (next == Some('.') && second.is_some_and(|c| c.is_ascii_digit())))
    })
}

// ---------------------------------------------------------------- the parts

fn system(rows: &mut Rows) {
    const MARKS: [(u32, &str); 9] = [
        (0, "a driver that is not open source"),
        (1, "a driver was forced in"),
        (4, "the processor reported a hardware error"),
        (5, "a damaged page of memory was met"),
        (7, "the kernel crashed partly"),
        (9, "the kernel warned of a fault"),
        (12, "a driver from outside of the kernel"),
        (13, "a driver without a signature"),
        (14, "a processor hung for a while"),
    ];
    if let Some(marks) = count("/proc/sys/kernel/tainted") {
        let set: Vec<_> = MARKS.iter().filter(|(bit, _)| marks >> bit & 1 == 1).map(|(_, m)| *m).collect();
        rows.push(row("Marks on the kernel", Some(if set.is_empty() { "none".into() } else { set.join(", ") })));
    }
    for (file, name) in [("cpu", "processor"), ("memory", "memory"), ("io", "drives")] {
        rows.push((format!("Time spent waiting for the {name}"), pressure(file)));
    }
}

/// How much of the last five minutes something had to wait.
fn pressure(what: &str) -> Option<String> {
    let all = fs::read_to_string(format!("/proc/pressure/{what}")).ok()?;
    let share = all.lines().next()?.split_whitespace().find_map(|w| w.strip_prefix("avg300="))?.to_string();
    Some(format!("{share} % of the last 5 minutes"))
}

fn processor(rows: &mut Rows, worries: &mut Vec<String>) {
    let cores = entries("/sys/devices/system/cpu").into_iter().map(|p| p.join("thermal_throttle"));
    let cores: Vec<_> = cores.filter(|p| p.exists()).collect();
    let most = |file: &str| cores.iter().filter_map(|c| count(c.join(file))).max();
    let slowed = |times: Option<u64>, ms: Option<u64>| {
        let times = times?;
        Some(match ms.filter(|ms| *ms > 0) {
            Some(ms) => format!("{times} times, {} altogether", time(ms)),
            None => format!("{times} times"),
        })
    };
    rows.push(row(
        "Slowed down by heat, whole chip",
        slowed(most("package_throttle_count"), most("package_throttle_total_time_ms")),
    ));
    rows.push(row(
        "Slowed down by heat, worst core",
        slowed(most("core_throttle_count"), most("core_throttle_total_time_ms")),
    ));
    let up = sysinfo::System::uptime().unwrap_or(0) * 1000;
    if let Some(ms) = most("package_throttle_total_time_ms").filter(|ms| *ms > 600_000 && ms * 20 > up) {
        let share = ms as f64 * 100.0 / up.max(1) as f64;
        worries.push(format!(
            "Heat slowed the processor down for {share:.0} % of the {} since the PC started. Clean the fans, or renew the thermal paste.", time(up)
        ));
    }
    let faults = fs::read_to_string("/proc/interrupts").unwrap_or_default();
    let faults = faults.lines().find_map(|l| l.trim_start().strip_prefix("MCE:"));
    let faults = faults.map(|l| l.split_whitespace().map_while(|w| w.parse::<u64>().ok()).sum::<u64>());
    if let Some(n) = faults.filter(|n| *n > 0) {
        worries.push(format!("The processor reported {n} hardware errors since the start."));
    }
    rows.push(row("Hardware errors reported", faults.map(|n| n.to_string())));
    rows.push(row("Programs waited for it", pressure("cpu")));
}

fn memory(rows: &mut Rows, worries: &mut Vec<String>, whole: bool) {
    let controllers = entries("/sys/devices/system/edac/mc");
    let controllers: Vec<_> = controllers.into_iter().filter(|p| p.join("ce_count").exists()).collect();
    if controllers.is_empty() {
        rows.push(row(
            "Memory errors",
            Some("not counted: this memory has no error correction (ECC), or no driver for it".into()),
        ));
    }
    let sum = |file: &str| controllers.iter().filter_map(|c| count(c.join(file))).sum::<u64>();
    if !controllers.is_empty() {
        let (mended, lost) = (sum("ce_count"), sum("ue_count"));
        rows.push(row("Errors corrected", Some(mended.to_string())));
        rows.push(row("Errors not corrected", Some(lost.to_string())));
        if mended + lost > 0 {
            worries.push(format!("The memory had {mended} corrected errors and {lost} others since the start."));
        }
        for dimm in controllers.iter().flat_map(entries).filter(|p| p.join("dimm_ce_count").exists()) {
            let name = text(dimm.join("dimm_label")).unwrap_or_else(|| base(&dimm));
            let n = count(dimm.join("dimm_ce_count")).zip(count(dimm.join("dimm_ue_count")));
            rows.push((format!("Module {name}"), n.map(|(c, u)| format!("{c} corrected, {u} not corrected"))));
        }
    }
    if !whole {
        return;
    }
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let broken =
        info.lines().find_map(|l| l.strip_prefix("HardwareCorrupted:")?.split_whitespace().next()?.parse::<f64>().ok());
    if let Some(k) = broken.filter(|k| *k > 0.0) {
        worries.push(format!("{} of memory is broken and was taken out of use.", format_value(Kind::Data, k * 1024.0)));
    }
    rows.push(row("Taken out of use as broken", broken.map(|k| format_value(Kind::Data, k * 1024.0))));
    let counts = fs::read_to_string("/proc/vmstat").unwrap_or_default();
    let get = |key: &str| counts.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(' ')?.parse::<u64>().ok());
    rows.push(row("Programs ended because it was full", get("oom_kill").map(|n| n.to_string())));
    let pages = |key: &str| get(key).map(|n| format_value(Kind::Data, n as f64 * 4096.0));
    rows.push(row("Moved to the drive since the start", pages("pswpout")));
    rows.push(row("Fetched back from the drive", pages("pswpin")));
    rows.push(row("Programs waited for it", pressure("memory")));
}

/// Errors on the PCI Express link, which its two ends count.
fn express(dir: &Path, rows: &mut Rows, worries: &mut Vec<String>) {
    for (file, name, serious) in [
        ("aer_dev_correctable", "Link errors, corrected", false),
        ("aer_dev_nonfatal", "Link errors, data lost", true),
        ("aer_dev_fatal", "Link errors, link lost", true),
    ] {
        let Some(all) = fs::read_to_string(dir.join(file)).ok() else { continue };
        let Some((sum, kinds)) = errors(&all) else { continue };
        if sum > 0 && (serious || sum > 1000) {
            worries.push(format!(
                "{sum} errors on its PCI Express link{}. Reseat the card, or try another slot.",
                if serious { ", with data lost" } else { "" }
            ));
        }
        rows.push(row(name, Some(if kinds.is_empty() { sum.to_string() } else { format!("{sum} ({kinds})") })));
    }
}

/// Lines such as "RxErr 3", with their sum at the end.
fn errors(all: &str) -> Option<(u64, String)> {
    let mut lines: Vec<(&str, u64)> =
        all.lines().filter_map(|l| l.split_once(' ')).filter_map(|(k, n)| Some((k, n.trim().parse().ok()?))).collect();
    let (_, sum) = lines.pop().filter(|(k, _)| k.starts_with("TOTAL"))?;
    let kinds: Vec<_> = lines.iter().filter(|(_, n)| *n > 0).map(|(k, n)| format!("{k} {n}")).collect();
    Some((sum, kinds.join(", ")))
}

const NVIDIA: [(&str, &str, bool); 14] = [
    ("ecc.mode.current", "Error correction (ECC)", false),
    ("ecc.errors.corrected.volatile.total", "Memory errors corrected since the start", false),
    ("ecc.errors.uncorrected.volatile.total", "Memory errors not corrected since the start", true),
    ("ecc.errors.corrected.aggregate.total", "Memory errors corrected in its life", false),
    ("ecc.errors.uncorrected.aggregate.total", "Memory errors not corrected in its life", true),
    ("retired_pages.single_bit_ecc.count", "Memory pages retired after repeated errors", true),
    ("retired_pages.double_bit.count", "Memory pages retired after data was lost", true),
    ("retired_pages.pending", "Pages that wait for a restart to be retired", false),
    ("clocks_throttle_reasons.sw_power_cap", "Held back by its power limit now", false),
    ("clocks_throttle_reasons.hw_slowdown", "Slowed down by the hardware now", false),
    ("clocks_throttle_reasons.hw_thermal_slowdown", "Slowed down by heat, hardware, now", false),
    ("clocks_throttle_reasons.sw_thermal_slowdown", "Slowed down by heat, driver, now", false),
    ("vbios_version", "Its own BIOS", false),
    ("pstate", "Performance state", false),
];

fn nvidia(address: &str, rows: &mut Rows, worries: &mut Vec<String>) {
    if text(Path::new("/sys/bus/pci/devices").join(address).join("vendor")).as_deref() != Some("0x10de") {
        return;
    }
    let fields = NVIDIA.map(|(f, ..)| f).join(",");
    let args = [format!("--id={address}"), format!("--query-gpu={fields}"), "--format=csv,noheader,nounits".into()];
    let Ok(out) = run("nvidia-smi", &args.each_ref().map(String::as_str), LIMIT) else { return };
    nvidia_line(out.lines().next().unwrap_or(""), rows, worries);
}

fn nvidia_line(line: &str, rows: &mut Rows, worries: &mut Vec<String>) {
    let values: Vec<&str> = line.split(',').map(str::trim).collect();
    if values.len() != NVIDIA.len() {
        return;
    }
    let mut unknown = 0;
    for ((_, name, serious), value) in NVIDIA.iter().zip(values) {
        // Cards for games do not count these.
        if value.starts_with('[') || value == "N/A" {
            unknown += 1;
            continue;
        }
        if *serious && value.parse::<u64>().is_ok_and(|n| n > 0) {
            worries.push(format!("{name}: {value}. The memory of this card is failing."));
        }
        let value = match value {
            "Not Active" | "No" => "no",
            "Active" | "Yes" => "yes",
            "Enabled" => "on",
            "Disabled" => "off",
            v => v,
        };
        rows.push(row(name, Some(value.into())));
    }
    if unknown >= 5 {
        rows.push(row("Memory errors", Some("not counted: this card has no error correction (ECC)".into())));
    }
}

fn amd(dir: &Path, rows: &mut Rows, worries: &mut Vec<String>) {
    for file in entries(dir.join("ras")).into_iter().filter(|p| base(p).ends_with("_err_count")) {
        let all = fs::read_to_string(&file).unwrap_or_default();
        let get = |key: &str| all.lines().find_map(|l| l.strip_prefix(key)?.trim().parse::<u64>().ok());
        let Some((lost, mended)) = get("ue:").zip(get("ce:")) else { continue };
        let part = base(&file).trim_end_matches("_err_count").to_string();
        if lost > 0 {
            worries.push(format!("{lost} errors in the {part} of this card could not be corrected."));
        }
        rows.push((format!("Errors in {part}"), Some(format!("{mended} corrected, {lost} not corrected"))));
    }
}

fn usb(port: &str, rows: &mut Rows, worries: &mut Vec<String>) {
    let over = count(Path::new("/sys/bus/usb/devices").join(port).join("port/over_current_count"));
    if let Some(n) = over.filter(|n| *n > 0) {
        worries.push(format!("Its USB port was overloaded {n} times. Try a hub with a power supply of its own."));
    }
    rows.push(row("Times its port was overloaded", over.map(|n| n.to_string())));
}

fn network(name: &str, rows: &mut Rows) {
    let dir = Path::new("/sys/class/net").join(name).join("statistics");
    for (file, label) in [
        ("rx_crc_errors", "Damaged packets"),
        ("rx_frame_errors", "Packets out of step"),
        ("rx_missed_errors", "Packets missed, too busy"),
        ("collisions", "Collisions"),
        ("tx_carrier_errors", "Link lost while sending"),
    ] {
        rows.push(row(label, count(dir.join(file)).map(|n| n.to_string())));
    }
    let radio = fs::read_to_string("/proc/net/wireless").unwrap_or_default();
    let line = radio.lines().find_map(|l| l.trim_start().strip_prefix(name)?.strip_prefix(':').map(String::from));
    if let Some(line) = line {
        let v: Vec<f64> =
            line.split_whitespace().skip(1).map(|w| w.trim_end_matches('.').parse().unwrap_or(0.0)).collect();
        if let [quality, level, _, _, _, _, retry, other, beacon, ..] = v[..] {
            rows.push(row("Radio signal", Some(format!("{level:.0} dBm, quality {quality:.0}"))));
            rows.push(row("Radio packets given up", Some(format!("{:.0}", retry + other))));
            rows.push(row("Radio beacons missed", Some(format!("{beacon:.0}"))));
        }
    }
}

fn drive(name: &str) -> Rows {
    let all = text(Path::new("/sys/block").join(name).join("stat")).unwrap_or_default();
    let v: Vec<f64> = all.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    let data = |sectors: f64| Some(format_value(Kind::Data, sectors * 512.0));
    let [reads, _, read, _, writes, _, written, _, _, busy, ..] = v[..] else { return Rows::new() };
    vec![
        row("Read", data(read)),
        row("Written", data(written)),
        row("Requests", Some(format!("{reads:.0} reading, {writes:.0} writing"))),
        row("Busy", Some(time(busy as u64))),
    ]
}

fn monitor(port: &str, rows: &mut Rows, worries: &mut Vec<String>) {
    let dir = entries("/sys/class/drm").into_iter().find(|p| base(p).split_once('-').is_some_and(|(_, n)| n == port));
    let about = dir.and_then(|d| fs::read(d.join("edid")).ok()).filter(|e| e.len() >= 128);
    let Some(about) = about else { return };
    let good = about.as_chunks::<128>().0.iter().all(|b| b.iter().fold(0u8, |s, x| s.wrapping_add(*x)) == 0);
    if !good {
        worries.push("Its description (EDID) arrives damaged. Try another cable.".into());
    }
    rows.push(row("Its description (EDID)", Some(if good { "arrives whole" } else { "arrives damaged" }.into())));
}

fn battery(name: &str, rows: &mut Rows, worries: &mut Vec<String>) {
    let dir = Path::new("/sys/class/power_supply").join(name);
    let get = |a: &str| read_num(dir.join(format!("energy_{a}"))).or_else(|| read_num(dir.join(format!("charge_{a}"))));
    if let Some((full, new)) = get("full").zip(get("full_design")).filter(|(_, n)| *n > 0.0) {
        let left = (full / new * 100.0).min(100.0);
        rows.push(row("Capacity left of when it was new", Some(format!("{left:.0} %"))));
        if left < 70.0 {
            worries.push(format!("The battery holds only {left:.0} % of what it held when it was new."));
        }
    }
    // Many batteries say 0 for "not counted".
    let cycles = count(dir.join("cycle_count")).map(|n| if n == 0 { "not counted".into() } else { n.to_string() });
    rows.push(row("Times charged", cycles));
    let health = text(dir.join("health")).filter(|h| h != "Unknown");
    if let Some(h) = health.as_ref().filter(|h| *h != "Good") {
        worries.push(format!("The battery reports: {h}."));
    }
    rows.push(row("Its own verdict", health));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_not_found_inside_of_another() {
        assert!(mentions("usb 1-2: device descriptor read", "1-2") && mentions("[sda] tag#1", "sda"));
        assert!(mentions("nvidia 0000:01:00.0: AER", "0000:01:00.0"));
        for (message, word) in
            [("usb 1-2.4: reset", "1-2"), ("usb 11-2: x", "1-2"), ("sdab: x", "sda"), ("usb 1-2-1: x", "1-2")]
        {
            assert!(!mentions(message, word), "{message} {word}");
        }
        assert!(mentions("Error at sda.", "sda"));
    }

    #[test]
    fn the_log_is_shortened() {
        let line = |m: &str| format!("2026-12-29T15:40:12+01:00 pc kernel: {m}\n");
        let mut all = line("usb 1-2: reset").repeat(3) + &line("usb 1-3: other");
        assert_eq!(pick(&all, &["1-2".into()]), [("12-29 15:40".to_string(), "usb 1-2: reset (3 times)".to_string())]);
        (0..40).for_each(|i| all += &line(&format!("usb 1-2: message {i}")));
        assert_eq!(pick(&all, &["1-2".into()]).len(), LINES);
    }

    #[test]
    fn the_log_does_not_claim_more_than_it_holds() {
        assert_eq!(span_of_log(Some(1000), Some(990)), "since the PC started");
        assert!(span_of_log(Some(400_000), Some(990)).contains("older ones are gone"));
        let wall = "2026-12-29T15:40:12+01:00 pc kernel: [UFW BLOCK] IN=wlp7s0 OUT= MAC=01\n";
        assert!(pick(wall, &["wlp7s0".into()]).is_empty());
    }

    #[test]
    fn counters_of_links_and_cards() {
        assert_eq!(errors("RxErr 2\nBadTLP 0\nTOTAL_ERR_COR 2\n"), Some((2, "RxErr 2".into())));
        assert_eq!(errors("nonsense"), None);
        let (mut rows, mut worries) = (Rows::new(), Vec::new());
        nvidia_line(
            "Enabled, 0, 0, 7, 1, 0, 0, No, Not Active, Active, Not Active, Not Active, 88.00.7E, P0",
            &mut rows,
            &mut worries,
        );
        assert_eq!((rows.len(), worries.len()), (14, 1));
        rows.clear();
        nvidia_line(&["[N/A]"; 14].join(", "), &mut rows, &mut worries);
        assert!(rows.len() == 1 && rows[0].1.as_ref().unwrap().contains("ECC"));
    }
}
