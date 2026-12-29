//! What went wrong lately, from the system's own logs: restarts nobody asked
//! for, crashes, hardware errors, and the driver changes that came before.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::Path;
#[cfg(any(target_os = "linux", windows))]
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::diary::Entry;
use crate::drivers::Status;

pub const DAYS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The PC went down without shutting down first.
    Restart,
    /// The system started or stopped the way it should.
    Power,
    Hardware,
    /// A driver, the kernel or firmware was changed.
    Driver,
    Program,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Incident {
    pub time: u64,
    pub kind: Kind,
    pub status: Status,
    pub title: String,
    pub detail: String,
    /// How often it happened in a row.
    pub count: u32,
}

fn incident(time: u64, kind: Kind, status: Status, title: impl Into<String>, detail: impl Into<String>) -> Incident {
    Incident { time, kind, status, title: title.into(), detail: detail.into(), count: 1 }
}

/// Newest first, with repeats joined. Notes say what could not be read.
/// `diary` holds what the monitor itself noticed.
pub fn collect(diary: &[Entry]) -> (Vec<Incident>, Vec<String>) {
    #[cfg_attr(target_os = "macos", allow(unused_mut))]
    let mut notes = Vec::new();
    #[cfg(target_os = "linux")]
    let list = linux::collect(&mut notes);
    #[cfg(windows)]
    let list = windows(&mut notes);
    #[cfg(target_os = "macos")]
    let list = macos();
    #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
    let list: Vec<Incident> = {
        notes.push("This system does not let apps read its logs.".into());
        Vec::new()
    };
    let oldest = crate::util::now_ms().saturating_sub(DAYS * 86_400_000);
    let list = list.into_iter().chain(diary.iter().filter_map(noticed));
    (join(list.filter(|i| i.time >= oldest).collect()), notes)
}

/// Turns the monitor's own notes into incidents. For the battery drain in
/// sleep, Microsoft calls 1 % an hour bad and 0.33 % poor.
fn noticed(entry: &Entry) -> Option<Incident> {
    match entry {
        Entry::Drivers { time, title, detail } => Some(incident(
            *time,
            Kind::Driver,
            Status::Info,
            title,
            format!("{detail}, seen when the monitor started."),
        )),
        Entry::Sleep { from, to, before, after } => {
            let hours = to.saturating_sub(*from) as f64 / 3_600_000.0;
            let length = crate::model::format_value(crate::model::Kind::Duration, hours * 3600.0);
            let mut i = incident(*to, Kind::Power, Status::Ok, format!("Woke after {length} of sleep"), "");
            let lost = before.zip(*after).map_or(0.0, |(b, a)| b - a);
            // Charge comes in whole percents, so short naps say nothing.
            if lost >= 2.0 && hours >= 0.5 {
                let rate = lost / hours;
                i.detail = format!("The battery lost {lost:.0} %, or {rate:.1} % an hour.");
                if rate >= 1.0 {
                    i.status = Status::Warning;
                    i.detail += " That is a lot. Something kept the PC partly awake: often a USB device, the network, or an old BIOS.";
                } else if rate >= 0.33 {
                    i.status = Status::Info;
                    i.detail += " Good laptops lose less than 0.3 %.";
                }
            }
            Some(i)
        }
        Entry::TestStart { .. } | Entry::TestEnd { .. } => None,
    }
}

fn join(mut list: Vec<Incident>) -> Vec<Incident> {
    list.sort_by_key(|i| std::cmp::Reverse(i.time));
    let mut out: Vec<Incident> = Vec::new();
    for i in list {
        let same = |o: &&mut Incident| o.title == i.title && o.kind == i.kind && o.time - i.time < 3_600_000;
        match out.iter_mut().rev().take(4).find(same) {
            Some(o) if i.kind != Kind::Restart => o.count += i.count,
            _ => out.push(i),
        }
    }
    out.truncate(300);
    out
}

/// Files that a crash left behind, by when they were written.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn files(folder: &Path, mut make: impl FnMut(u64, &str) -> Option<Incident>) -> Vec<Incident> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let read = |e: std::fs::DirEntry| {
        let time = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        make(time.as_millis() as u64, &e.file_name().to_string_lossy())
    };
    entries.filter_map(read).collect()
}

/// Wall-clock text without a zone, as package logs write it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn local_time(text: &str) -> Option<u64> {
    let t = chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").ok()?;
    Some(t.and_local_timezone(chrono::Local).earliest()?.timestamp_millis().max(0) as u64)
}

/// Whether a Linux package holds a driver, the kernel or firmware.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn is_driver(package: &str) -> bool {
    const PARTS: [&str; 12] = [
        "linux-image",
        "linux-firmware",
        "nvidia-driver",
        "nvidia-dkms",
        "nvidia-utils",
        "akmod",
        "microcode",
        "-dkms",
        "mesa-vulkan-drivers",
        "xserver-xorg-video",
        "kernel-core",
        "xf86-video",
    ];
    // Arch calls its kernels just that.
    PARTS.iter().any(|p| package.contains(p))
        || matches!(package, "linux" | "linux-lts" | "linux-zen" | "nvidia" | "nvidia-open" | "mesa")
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::util::run;

    const LIMIT: Duration = Duration::from_secs(40);

    pub fn collect(notes: &mut Vec<String>) -> Vec<Incident> {
        let mut out = match run("last", &["-x", "--time-format", "iso", "reboot", "shutdown"], LIMIT) {
            Ok(text) if text.contains("system boot") => boots(&text),
            _ => journal_boots(notes),
        };
        let since = format!("--since=-{DAYS}days");
        let query = [
            "_TRANSPORT=kernel",
            &since,
            "--no-pager",
            "-o",
            "json",
            "--output-fields=MESSAGE",
            "-n",
            "400",
            "--grep=Xid|Out of memory: Killed|I/O error, dev|Hardware Error|GPU HANG|ring .* timeout|soft lockup|Oops|nvme.*timeout|(EXT4|XFS|FAT|exFAT|F2FS)-?f?s? .*(error|[Cc]orrupt)|BTRFS (error|critical)",
        ];
        match run("journalctl", &query, LIMIT) {
            Ok(text) => out.extend(text.lines().filter_map(kernel_line)),
            Err(e) => notes.push(format!("The system log could not be read: {e:#}")),
        }
        out.extend(files(Path::new("/var/crash"), |time, name| {
            // The file is named after the whole path, with "_" for "/".
            let path = name.strip_suffix(".crash")?.rsplit_once('.')?.0;
            let folders = ["_usr_bin_", "_usr_sbin_", "_usr_local_bin_", "_usr_libexec_"];
            let plain = folders.iter().find_map(|f| path.strip_prefix(f));
            Some(crashed(time, plain.unwrap_or_else(|| path.rsplit('_').next().unwrap_or(path))))
        }));
        let dumps = run("coredumpctl", &["list", "--no-pager", "--json=short", &since], LIMIT).unwrap_or_default();
        for d in serde_json::from_str::<Value>(&dumps).unwrap_or_default().as_array().into_iter().flatten() {
            if let (Some(us), Some(exe)) = (d["time"].as_u64(), d["exe"].as_str()) {
                out.push(crashed(us / 1000, exe.rsplit('/').next().unwrap_or(exe)));
            }
        }
        for log in ["/var/log/dpkg.log", "/var/log/dpkg.log.1", "/var/log/pacman.log"] {
            out.extend(std::fs::read_to_string(log).unwrap_or_default().lines().filter_map(package_line));
        }
        if Path::new("/var/lib/rpm").exists() || Path::new("/usr/lib/sysimage/rpm").exists() {
            let query = ["-qa", "--qf", "%{INSTALLTIME} %{NAME} %{VERSION}-%{RELEASE}\n"];
            out.extend(run("rpm", &query, LIMIT).unwrap_or_default().lines().filter_map(rpm_line));
        }
        out
    }

    fn crashed(time: u64, program: &str) -> Incident {
        incident(time, Kind::Program, Status::Info, format!("{program} crashed"), "")
    }

    /// `last` lists newest first. A start that follows another start, with no
    /// shutdown in between, means that the PC went down by itself.
    pub fn boots(text: &str) -> Vec<Incident> {
        let entry = |line: &str| {
            let start = line.starts_with("reboot");
            let time = line.split_whitespace().find_map(|w| chrono::DateTime::parse_from_rfc3339(w).ok())?;
            (start || line.starts_with("shutdown")).then(|| (start, time.timestamp_millis() as u64))
        };
        let list: Vec<(bool, u64)> = text.lines().filter_map(entry).collect();
        let before = list.iter().skip(1).map(Some).chain([None]);
        list.iter()
            .zip(before)
            .map(|((start, time), before)| match (start, before) {
                (true, Some((true, _))) => unexpected(*time),
                (true, _) => incident(*time, Kind::Power, Status::Ok, "Started", ""),
                (false, _) => incident(*time, Kind::Power, Status::Ok, "Shut down", ""),
            })
            .collect()
    }

    fn unexpected(time: u64) -> Incident {
        let text =
            "The PC started again without having shut down. It crashed, froze and was switched off, or lost power.";
        incident(time, Kind::Restart, Status::Failed, "Unexpected restart", text)
    }

    /// The same from the journal, for systems without `last`.
    fn journal_boots(notes: &mut Vec<String>) -> Vec<Incident> {
        let list = run("journalctl", &["--list-boots", "--no-pager", "-o", "json"], LIMIT).unwrap_or_default();
        let list: Value = serde_json::from_str(&list).unwrap_or_default();
        let Some(list) = list.as_array().filter(|l| !l.is_empty()) else {
            notes.push("Earlier starts of the PC are not recorded here.".into());
            return Vec::new();
        };
        let mut out = Vec::new();
        for pair in list.windows(2).rev().take(20) {
            let (Some(id), Some(us)) = (pair[0]["boot_id"].as_str(), pair[1]["first_entry"].as_u64()) else { continue };
            let end = run("journalctl", &["-b", id, "-n", "60", "-o", "cat", "--no-pager"], LIMIT).unwrap_or_default();
            let clean = ["Journal stopped", "systemd-shutdown", "Reached target reboot", "Reached target poweroff"];
            let ordinary = || incident(us / 1000, Kind::Power, Status::Ok, "Started", "");
            out.push(if clean.iter().any(|c| end.contains(c)) { ordinary() } else { unexpected(us / 1000) });
        }
        out
    }

    pub fn kernel_line(line: &str) -> Option<Incident> {
        let v: Value = serde_json::from_str(line).ok()?;
        let time = v["__REALTIME_TIMESTAMP"].as_str()?.parse::<u64>().ok()? / 1000;
        let text = v["MESSAGE"].as_str()?;
        let has = |s: &str| text.contains(s);
        let after = |s: &str| text.split(s).nth(1).unwrap_or("").trim().to_string();
        let (kind, status, title) = if has("Xid") {
            let code = after("): ").split(',').next().unwrap_or("").to_string();
            (Kind::Hardware, Status::Warning, format!("NVIDIA GPU error, Xid {code}"))
        } else if has("Killed process") {
            let name = after("(").split(')').next().unwrap_or("").to_string();
            (Kind::Program, Status::Warning, format!("Out of memory, so the system ended {name}"))
        } else if has("I/O error, dev") {
            let drive = after("dev ").split([',', ' ']).next().unwrap_or("").to_string();
            (Kind::Hardware, Status::Failed, format!("Read or write error on drive {drive}"))
        } else if ["EXT4-fs", "XFS (", "FAT-fs", "exFAT-fs", "F2FS-fs", "BTRFS"].iter().any(|f| has(f)) {
            let place =
                after("(").trim_start_matches("device ").split([')', ':', ' ']).next().unwrap_or("").to_string();
            (Kind::Hardware, Status::Failed, format!("File system error on {place}"))
        } else if has("Hardware Error") {
            (Kind::Hardware, Status::Failed, "The hardware reported an error".into())
        } else if has("GPU HANG") || (has("ring") && has("timeout")) {
            (Kind::Hardware, Status::Warning, "The GPU stopped responding".into())
        } else if has("nvme") && has("timeout") {
            (Kind::Hardware, Status::Warning, "An NVMe drive stopped responding".into())
        } else if has("soft lockup") || has("Oops") {
            (Kind::Hardware, Status::Failed, "The kernel hit an error".into())
        } else {
            return None;
        };
        Some(incident(time, kind, status, title, text.chars().take(300).collect::<String>()))
    }

    fn changed(time: u64, package: &str, detail: String) -> Incident {
        incident(time, Kind::Driver, Status::Info, format!("{package} changed"), detail)
    }

    pub fn package_line(line: &str) -> Option<Incident> {
        if let Some(rest) = line.strip_prefix('[') {
            // [2026-12-20T10:00:00+0100] [ALPM] upgraded linux (6.1 -> 6.2)
            let (stamp, rest) = rest.split_once("] [ALPM] ")?;
            let time = chrono::DateTime::parse_from_str(stamp, "%Y-%m-%dT%H:%M:%S%z").ok()?;
            let (action, rest) = rest.split_once(' ')?;
            let (package, versions) = rest.split_once(' ')?;
            let wanted = matches!(action, "upgraded" | "installed" | "downgraded") && is_driver(package);
            return wanted.then(|| changed(time.timestamp_millis() as u64, package, format!("{action} {versions}")));
        }
        // 2026-12-20 10:00:00 upgrade linux-firmware:amd64 1.0 1.1
        let words: Vec<&str> = line.split(' ').collect();
        let [date, clock, "upgrade" | "install", package, old, new] = words[..] else { return None };
        let package = package.split(':').next()?;
        let detail = if old == "<none>" { format!("installed {new}") } else { format!("{old} to {new}") };
        is_driver(package).then_some(())?;
        Some(changed(local_time(&format!("{date} {clock}"))?, package, detail))
    }

    pub fn rpm_line(line: &str) -> Option<Incident> {
        let (time, rest) = line.split_once(' ')?;
        let (package, version) = rest.split_once(' ')?;
        is_driver(package).then_some(())?;
        Some(changed(time.parse::<u64>().ok()? * 1000, package, format!("installed {version}")))
    }
}

/// Crash and power events as JSON: time in milliseconds, id, source, and the
/// event's own fields by name.
#[cfg_attr(not(windows), allow(dead_code))]
const SCRIPT: &str = r#"
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$ProgressPreference = 'SilentlyContinue'
$from = (Get-Date).AddDays(-30)
$filters = @(
  @{LogName='System'; ProviderName='Microsoft-Windows-Kernel-Power'; Id=41; StartTime=$from},
  @{LogName='System'; ProviderName='Microsoft-Windows-WER-SystemErrorReporting'; Id=1001; StartTime=$from},
  @{LogName='System'; ProviderName='EventLog'; Id=6005,6006; StartTime=$from},
  @{LogName='System'; ProviderName='Display'; Id=4101; StartTime=$from},
  @{LogName='System'; ProviderName='Microsoft-Windows-WHEA-Logger'; StartTime=$from},
  @{LogName='System'; ProviderName='disk'; Id=7,51,153; StartTime=$from},
  @{LogName='System'; ProviderName='Microsoft-Windows-UserPnp'; Id=20001,20003; StartTime=$from},
  @{LogName='Application'; ProviderName='Application Error'; Id=1000; StartTime=$from},
  @{LogName='Microsoft-Windows-CodeIntegrity/Operational'; Id=3076,3077; StartTime=$from})
$all = foreach ($f in $filters) {
  Get-WinEvent -FilterHashtable $f -MaxEvents 150 -ErrorAction SilentlyContinue | ForEach-Object {
    $x = [xml]$_.ToXml(); $d = @{}; $n = 0
    foreach ($e in $x.Event.EventData.Data) {
      if ($e -is [string]) { $d["$n"] = $e } elseif ($e.Name) { $d[$e.Name] = $e.'#text' } else { $d["$n"] = $e.'#text' }
      $n++
    }
    @{ time = ([DateTimeOffset]$_.TimeCreated).ToUnixTimeMilliseconds(); id = $_.Id; source = $_.ProviderName; data = $d
       text = "$($_.Message)".Substring(0, [Math]::Min(300, "$($_.Message)".Length)) }
  }
}
ConvertTo-Json @($all) -Depth 4 -Compress
"#;

#[cfg(windows)]
fn windows(notes: &mut Vec<String>) -> Vec<Incident> {
    let args = ["-NoProfile", "-NonInteractive", "-Command", SCRIPT];
    match crate::util::run("powershell.exe", &args, Duration::from_secs(90)) {
        Ok(text) => {
            parse_windows(&serde_json::from_str(text.trim_start_matches('\u{feff}').trim()).unwrap_or_default())
        }
        Err(e) => {
            notes.push(format!("The Windows event log could not be read: {e:#}"));
            Vec::new()
        }
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn parse_windows(events: &Value) -> Vec<Incident> {
    let read = |e: &Value| {
        let time = e["time"].as_u64()?;
        let data = |k: &str| e["data"][k].as_str().unwrap_or("").trim().to_string();
        let number = |k: &str| {
            let text = data(k);
            text.strip_prefix("0x").map_or_else(|| text.parse().ok(), |h| u64::from_str_radix(h, 16).ok()).unwrap_or(0)
        };
        let text = e["text"].as_str().unwrap_or("").to_string();
        let source = e["source"].as_str()?.to_lowercase();
        Some(match (source.as_str(), e["id"].as_u64()?) {
            ("microsoft-windows-kernel-power", _) => {
                let detail = if number("BugcheckCode") != 0 {
                    format!("Windows stopped with blue screen code 0x{:X}.", number("BugcheckCode"))
                } else if number("PowerButtonTimestamp") != 0 {
                    "Someone held the power button, most likely because the PC had frozen.".into()
                } else {
                    "No blue screen was recorded. Possible causes are a power cut, the power supply, overheating, \
                     unstable memory or an overclock."
                        .into()
                };
                incident(time, Kind::Restart, Status::Failed, "Unexpected restart", detail)
            }
            ("microsoft-windows-wer-systemerrorreporting", _) => {
                incident(time, Kind::Hardware, Status::Failed, "Blue screen", text)
            }
            ("eventlog", 6005) => incident(time, Kind::Power, Status::Ok, "Started", ""),
            ("eventlog", _) => incident(time, Kind::Power, Status::Ok, "Shut down", ""),
            ("display", _) => {
                incident(time, Kind::Hardware, Status::Warning, "The graphics driver stopped responding", text)
            }
            ("microsoft-windows-whea-logger", 17) => {
                incident(time, Kind::Hardware, Status::Info, "PCI Express link error, corrected", text)
            }
            ("microsoft-windows-whea-logger", _) => {
                incident(time, Kind::Hardware, Status::Failed, "The hardware reported an error", text)
            }
            ("disk", _) => {
                incident(time, Kind::Hardware, Status::Warning, "A drive had trouble reading or writing", text)
            }
            ("microsoft-windows-userpnp", _) => {
                incident(time, Kind::Driver, Status::Info, "A driver was installed", text)
            }
            ("microsoft-windows-codeintegrity", 3076) => {
                incident(time, Kind::Driver, Status::Warning, "Windows will block a driver in future", text)
            }
            ("microsoft-windows-codeintegrity", _) => {
                incident(time, Kind::Driver, Status::Warning, "Windows blocked a driver", text)
            }
            ("application error", _) => {
                let name = Some(data("AppName")).filter(|n| !n.is_empty()).unwrap_or_else(|| data("0"));
                incident(time, Kind::Program, Status::Info, format!("{name} crashed"), "")
            }
            _ => return None,
        })
    };
    // ConvertTo-Json turns a list of one into the thing itself.
    events.as_array().map_or_else(|| read(events).into_iter().collect(), |l| l.iter().filter_map(read).collect())
}

#[cfg(target_os = "macos")]
fn macos() -> Vec<Incident> {
    let read = |time, name: &str| {
        if name.ends_with(".panic") || name.starts_with("panic") || name.starts_with("Kernel") {
            let text = "macOS restarted after a kernel panic. The file is in /Library/Logs/DiagnosticReports.";
            return Some(incident(time, Kind::Restart, Status::Failed, "Unexpected restart", text));
        }
        let program = name.strip_suffix(".ips")?.split('-').next()?;
        Some(incident(time, Kind::Program, Status::Info, format!("{program} crashed"), ""))
    };
    let mut out = files(Path::new("/Library/Logs/DiagnosticReports"), read);
    if let Some(home) = dirs::home_dir() {
        out.extend(files(&home.join("Library/Logs/DiagnosticReports"), read));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(target_os = "linux")]
    #[test]
    fn tells_a_crash_from_a_restart() {
        let text = "\
reboot   system boot  6.8.0-155-generi 2026-12-23T20:13:05+01:00   still running
reboot   system boot  6.8.0-155-generi 2026-12-21T21:37:33+01:00 - 2026-12-23T19:09:42+01:00 (1+21:32)
shutdown system down  6.8.0-155-generi 2026-12-21T21:36:49+01:00 - 2026-12-21T21:37:33+01:00  (00:00)
reboot   system boot  6.8.0-155-generi 2026-12-20T21:35:59+01:00 - 2026-12-21T21:36:49+01:00 (1+00:00)

wtmp begins 2026-12-20T20:31:26+01:00";
        let kinds: Vec<_> = linux::boots(text).into_iter().map(|i| i.kind).collect();
        assert_eq!(kinds, [Kind::Restart, Kind::Power, Kind::Power, Kind::Power]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_kernel_and_package_logs() {
        let line = |m: &str| json!({ "__REALTIME_TIMESTAMP": "1798370242303964", "MESSAGE": m }).to_string();
        let got =
            linux::kernel_line(&line("NVRM: Xid (PCI:0000:01:00): 79, pid=1, GPU has fallen off the bus.")).unwrap();
        assert_eq!((got.time, got.title.as_str()), (1_798_370_242_303, "NVIDIA GPU error, Xid 79"));
        let got = linux::kernel_line(&line("Out of memory: Killed process 12 (chrome) total-vm:1kB")).unwrap();
        assert_eq!(got.title, "Out of memory, so the system ended chrome");
        let got = linux::kernel_line(&line("blk_update_request: I/O error, dev sda, sector 5")).unwrap();
        assert_eq!(got.title, "Read or write error on drive sda");
        assert!(linux::kernel_line(&line("usb 1-2: new device")).is_none());
        let got = linux::package_line("2026-12-20 10:00:00 upgrade linux-firmware:amd64 1.0 1.1").unwrap();
        assert_eq!((got.kind, got.detail.as_str()), (Kind::Driver, "1.0 to 1.1"));
        assert!(linux::package_line("2026-12-20 10:00:00 upgrade nano:amd64 1.0 1.1").is_none());
        assert!(linux::package_line("2026-12-20 10:00:00 status installed linux-firmware:all 1.1").is_none());
        let got = linux::package_line("[2026-12-20T10:00:00+0100] [ALPM] upgraded linux (6.1 -> 6.2)").unwrap();
        assert_eq!(got.time, 1_797_757_200_000);
        assert!(linux::rpm_line("1797757200 kernel-core 6.2-1").is_some());
    }

    #[test]
    fn explains_windows_restarts() {
        let event = |source: &str, id: u64, data: Value| json!({ "time": 5, "id": id, "source": source, "data": data, "text": "t" });
        let power = |code: &str, button: &str| {
            let e = event(
                "Microsoft-Windows-Kernel-Power",
                41,
                json!({ "BugcheckCode": code, "PowerButtonTimestamp": button }),
            );
            parse_windows(&e).remove(0).detail
        };
        assert!(power("292", "0").contains("0x124"));
        assert!(power("0", "133").contains("power button"));
        assert!(power("0", "0").contains("power cut"));
        let list = json!([event("Application Error", 1000, json!({ "0": "game.exe" })), event("Other", 1, json!({}))]);
        let got = parse_windows(&list);
        assert_eq!((got.len(), got[0].title.as_str()), (1, "game.exe crashed"));
    }

    #[test]
    fn sleep_drain_is_graded() {
        let slept = |hours: u64, before, after| {
            noticed(&Entry::Sleep { from: 0, to: hours * 3_600_000, before, after }).map(|i| (i.status, i.detail))
        };
        assert_eq!(slept(8, Some(80.0), Some(60.0)).unwrap().0, Status::Warning);
        assert_eq!(slept(8, Some(80.0), Some(76.0)).unwrap().0, Status::Info);
        assert_eq!(slept(8, Some(80.0), Some(79.0)).unwrap(), (Status::Ok, String::new()));
        assert_eq!(slept(8, Some(80.0), Some(100.0)).unwrap().0, Status::Ok, "it was charging");
    }

    #[test]
    fn repeats_are_joined() {
        let one = |time| incident(time, Kind::Hardware, Status::Warning, "x", "");
        let got = join(vec![one(1000), one(2000), one(9_000_000)]);
        assert_eq!(got.iter().map(|i| (i.time, i.count)).collect::<Vec<_>>(), [(9_000_000, 1), (2000, 2)]);
    }
}
